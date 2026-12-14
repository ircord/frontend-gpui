//! Voice calls on the IRCord server's LiveKit: [`LiveKit`] is the
//! [`Connector`] the app uses outside tests.
//!
//! Sound is ours, not WebRTC's device module: the microphone is read with
//! cpal (`sound.rs`), runs through WebRTC's audio processing (echo
//! cancellation, automatic gain, noise suppression), RNNoise for "Enhanced"
//! and the gain set in Settings (`dsp.rs`), and is handed to LiveKit as a
//! native audio source. Each person in the room is read from their track,
//! played at the volume you set for them and mixed for the speaker; what the
//! speaker plays is what echo cancellation removes from the microphone. This
//! is what per-person volume, the gain and RNNoise need, which WebRTC's
//! device module does not offer.
//!
//! A call joins with the microphone closed. Opening it starts recording and
//! publishes a track at the room's bitrate; closing it unpublishes the track
//! and stops recording, so the system's microphone indicator goes off, as
//! the web client does (`stopMicTrackOnMute`).
//!
//! The microphone test is the web client's: a private test credential
//! (`join?echo=true`) publishes the microphone in the room's media server
//! while a second, listen-only connection records what arrives, for
//! [`TEST_SECONDS`]; the recording is then played back.
//!
//! The server gives a signalling address under its own host
//! (`wss://<host>/voice`). LiveKit's library sends the token as an
//! `Authorization: Bearer` header there, which the IRCord backend does not
//! read; it reads the `access_token` query parameter, as the web client
//! sends it. So the token goes into the address's query as well
//! ([`signal_url`]), and the library keeps that query when it adds its own
//! path and parameters. The query keeps the first token for the whole call:
//! a reconnect after that token has expired (30 seconds) is refused, and
//! the call ends, until the backend prefers the bearer header, which carries
//! the refreshed token.

mod dsp;
mod sound;

// Held at the versions livekit compiles with (see Cargo.toml).
use livekit_common as _;
use livekit_data_stream as _;
use livekit_datatrack as _;
use livekit_rpc as _;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use ircord_client::voice::{
    AudioSettings, Call, Connect, Connector, Devices, Events, MediaEvent, Participant, Quality,
    Recording, TEST_SECONDS, Test, TestEvent, TestEvents, TestRequest,
};
use livekit::options::{AudioEncoding, TrackPublishOptions};
use livekit::prelude::*;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::prelude::{AudioFrame, AudioSourceOptions, RtcAudioSource};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use dsp::{FRAME, Framer, Mixer, Processor, RATE};

/// How long the microphone test may take from asking to recording.
const TEST_TIMEOUT: Duration = Duration::from_secs(25);

/// The media layer on LiveKit. Its work runs on `runtime`.
pub struct LiveKit {
    runtime: tokio::runtime::Handle,
}

impl LiveKit {
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        Self { runtime }
    }
}

impl Connector for LiveKit {
    fn connect(&self, request: Connect, events: Events) -> Box<dyn Call> {
        let (commands, receiver) = mpsc::unbounded_channel();
        self.runtime.spawn(run(request, events, receiver));
        Box::new(LiveCall { commands })
    }

    fn devices(&self) -> Devices {
        sound::devices()
    }

    fn test(&self, request: TestRequest, events: TestEvents) -> Box<dyn Test> {
        let task = self.runtime.spawn(async move {
            let outcome = tokio::time::timeout(TEST_TIMEOUT, test(request, &events)).await;
            let event = match outcome {
                Ok(Ok(recording)) => TestEvent::Recorded(recording),
                Ok(Err(e)) => {
                    log::warn!("voice: microphone test: {e}");
                    TestEvent::Failed
                }
                Err(_) => {
                    log::warn!("voice: microphone test: timed out");
                    TestEvent::Failed
                }
            };
            let _ = events.send(event);
        });
        Box::new(LiveTest(task))
    }

    fn play(&self, recording: &Recording, settings: &AudioSettings) {
        sound::play(recording, settings.speaker.as_deref());
    }
}

struct LiveTest(JoinHandle<()>);

impl Test for LiveTest {
    fn cancel(&self) {
        self.0.abort();
    }
}

impl Drop for LiveTest {
    fn drop(&mut self) {
        self.0.abort();
    }
}

enum Command {
    Microphone(bool),
    Deafened(bool),
    Apply(AudioSettings),
    Volumes(HashMap<String, u16>),
    Leave,
}

struct LiveCall {
    commands: mpsc::UnboundedSender<Command>,
}

impl Call for LiveCall {
    fn set_microphone(&self, on: bool) {
        let _ = self.commands.send(Command::Microphone(on));
    }

    fn set_deafened(&self, deafened: bool) {
        let _ = self.commands.send(Command::Deafened(deafened));
    }

    fn apply(&self, settings: &AudioSettings) {
        let _ = self.commands.send(Command::Apply(settings.clone()));
    }

    fn set_volumes(&self, volumes: &HashMap<String, u16>) {
        let _ = self.commands.send(Command::Volumes(volumes.clone()));
    }

    fn leave(&self) {
        let _ = self.commands.send(Command::Leave);
    }
}

impl Drop for LiveCall {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Leave);
    }
}

/// The microphone, from the device to a native audio source: recording
/// while it lives.
struct Microphone {
    _input: sound::Stream,
    feeder: JoinHandle<()>,
}

impl Drop for Microphone {
    fn drop(&mut self) {
        self.feeder.abort();
    }
}

impl Microphone {
    /// Record from the microphone `settings` name into `source`, through
    /// `processor`.
    fn open(
        settings: &AudioSettings,
        processor: Arc<Mutex<Processor>>,
        source: NativeAudioSource,
    ) -> Result<Self, String> {
        let (samples, mut received) = mpsc::unbounded_channel::<Vec<f32>>();
        let input = sound::open_input(settings.microphone.as_deref(), move |data| {
            let _ = samples.send(data.to_vec());
        })?;
        let feeder = tokio::spawn(async move {
            let mut framer = Framer::default();
            let mut frames: Vec<Vec<i16>> = Vec::new();
            while let Some(data) = received.recv().await {
                framer.push(&data, |frame| {
                    let mut frame: Vec<i16> = frame.iter().map(|s| dsp::to_i16(*s)).collect();
                    if let Ok(mut p) = processor.lock() {
                        p.capture(&mut frame);
                    }
                    frames.push(frame);
                });
                for frame in frames.drain(..) {
                    let frame = AudioFrame {
                        data: frame.into(),
                        sample_rate: RATE,
                        num_channels: 1,
                        samples_per_channel: FRAME as u32,
                    };
                    if let Err(e) = source.capture_frame(&frame).await {
                        log::debug!("voice: microphone frame: {}", e.message);
                    }
                }
            }
        });
        Ok(Self {
            _input: input,
            feeder,
        })
    }
}

/// A source the microphone feeds, taking 10 ms frames as they come.
fn native_source() -> NativeAudioSource {
    // The processing is ours; WebRTC's own on the source stays off.
    NativeAudioSource::new(
        AudioSourceOptions {
            echo_cancellation: false,
            noise_suppression: false,
            auto_gain_control: false,
        },
        RATE,
        1,
        0,
    )
}

/// Publish the microphone in `room`: the source to feed and its publication.
async fn publish(
    room: &Room,
    bitrate_kbps: i64,
    dtx: bool,
) -> Result<(NativeAudioSource, LocalTrackPublication), String> {
    let source = native_source();
    let track =
        LocalAudioTrack::create_audio_track("microphone", RtcAudioSource::Native(source.clone()));
    let options = TrackPublishOptions {
        source: TrackSource::Microphone,
        dtx,
        audio_encoding: Some(AudioEncoding {
            max_bitrate: bitrate_kbps.clamp(8, 512) as u64 * 1000,
        }),
        ..TrackPublishOptions::default()
    };
    let publication = room
        .local_participant()
        .publish_track(LocalTrack::Audio(track), options)
        .await
        .map_err(|e| e.to_string())?;
    Ok((source, publication))
}

/// One call, from connecting to leaving.
async fn run(request: Connect, events: Events, mut commands: mpsc::UnboundedReceiver<Command>) {
    let mut settings = request.settings.clone();
    let mut volumes = request.volumes.clone();
    let url = match signal_url(&request.url, &request.token) {
        Ok(url) => url,
        Err(e) => {
            log::warn!("voice: the server's signalling address is not usable: {e}");
            let _ = events.send(MediaEvent::Failed(t_connect_failed()));
            return;
        }
    };
    let mut options = RoomOptions::default();
    options.auto_subscribe = true;
    let connecting = Room::connect(&url, &request.token, options);
    let (room, mut room_events) = tokio::select! {
        connected = connecting => match connected {
            Ok(connected) => connected,
            Err(e) => {
                // The library's errors can carry the address and its token.
                log::warn!("voice: could not connect: {}", redact(&e.to_string(), &request.token));
                let _ = events.send(MediaEvent::Failed(t_connect_failed()));
                return;
            }
        },
        // Left while connecting.
        _ = until_leave(&mut commands, &mut settings, &mut volumes) => return,
    };
    let _ = events.send(MediaEvent::Connected(participants(&room)));
    let mixer = Arc::new(Mutex::new(Mixer::default()));
    let processor = Arc::new(Mutex::new(Processor::new(&settings)));
    let mut call = Live {
        room,
        speaker: None,
        mixer,
        processor,
        settings,
        volumes,
        bitrate_kbps: request.bitrate_kbps,
        microphone: None,
        deafened: false,
        voices: HashMap::new(),
    };
    if let Err(e) = call.open_speaker() {
        log::warn!("voice: no speaker: {e}");
        let _ = events.send(MediaEvent::AudioUnavailable);
    }
    // Tracks already there when we arrived.
    for participant in call.room.remote_participants().values() {
        for publication in participant.track_publications().values() {
            if let Some(RemoteTrack::Audio(track)) = publication.track() {
                call.listen(track, participant);
            }
        }
    }
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                None | Some(Command::Leave) => break,
                Some(Command::Microphone(on)) => {
                    let event = match call.set_microphone(on).await {
                        Ok(()) => MediaEvent::Microphone(on),
                        Err(e) => {
                            log::warn!("voice: microphone: {e}");
                            call.close_microphone().await;
                            MediaEvent::MicrophoneFailed
                        }
                    };
                    let _ = events.send(event);
                }
                Some(Command::Deafened(deafened)) => call.set_deafened(deafened),
                Some(Command::Apply(settings)) => {
                    if let Err(e) = call.apply(settings) {
                        log::warn!("voice: {e}");
                        let _ = events.send(MediaEvent::MicrophoneFailed);
                        call.close_microphone().await;
                    }
                }
                Some(Command::Volumes(volumes)) => call.set_volumes(volumes),
            },
            event = room_events.recv() => {
                let Some(event) = event else {
                    let _ = events.send(MediaEvent::Ended);
                    break;
                };
                match event {
                    RoomEvent::ParticipantConnected(_) | RoomEvent::ParticipantDisconnected(_) => {
                        let _ = events.send(MediaEvent::Participants(participants(&call.room)));
                    }
                    RoomEvent::ActiveSpeakersChanged { speakers } => {
                        let speakers = speakers.iter().map(|p| p.identity().to_string()).collect();
                        let _ = events.send(MediaEvent::Speakers(speakers));
                    }
                    RoomEvent::TrackSubscribed { track: RemoteTrack::Audio(track), publication, participant } => {
                        if call.deafened {
                            publication.set_enabled(false);
                        }
                        call.listen(track, &participant);
                    }
                    RoomEvent::TrackUnsubscribed { publication, .. } => {
                        call.stop_listening(&publication.sid().to_string());
                    }
                    RoomEvent::ConnectionQualityChanged { quality, participant: livekit::prelude::Participant::Local(_) } => {
                        let quality = match quality {
                            ConnectionQuality::Excellent => Quality::Excellent,
                            ConnectionQuality::Good => Quality::Good,
                            ConnectionQuality::Poor => Quality::Poor,
                            ConnectionQuality::Lost => Quality::Lost,
                        };
                        let _ = events.send(MediaEvent::Quality(quality));
                    }
                    RoomEvent::Reconnecting => {
                        let _ = events.send(MediaEvent::Reconnecting);
                    }
                    RoomEvent::Reconnected => {
                        let _ = events.send(MediaEvent::Reconnected);
                        let _ = events.send(MediaEvent::Participants(participants(&call.room)));
                    }
                    RoomEvent::Disconnected { reason } => {
                        log::info!("voice: disconnected: {reason:?}");
                        let _ = events.send(MediaEvent::Ended);
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    call.close_microphone().await;
    for (_, (task, _)) in call.voices.drain() {
        task.abort();
    }
    call.speaker = None;
    let _ = call.room.close().await;
}

/// Wait for the call to be left (or dropped) while it connects. Settings
/// and volumes changed meanwhile are kept; the microphone and deafness wait
/// for the connection (the call starts muted and hearing).
async fn until_leave(
    commands: &mut mpsc::UnboundedReceiver<Command>,
    settings: &mut AudioSettings,
    volumes: &mut HashMap<String, u16>,
) {
    while let Some(command) = commands.recv().await {
        match command {
            Command::Leave => return,
            Command::Apply(next) => *settings = next,
            Command::Volumes(next) => *volumes = next,
            Command::Microphone(_) | Command::Deafened(_) => {}
        }
    }
}

/// The open microphone: its recording, the source it feeds and the track.
struct Published {
    /// `None` only while switching devices.
    input: Option<Microphone>,
    source: NativeAudioSource,
    publication: LocalTrackPublication,
}

struct Live {
    room: Room,
    speaker: Option<sound::Stream>,
    mixer: Arc<Mutex<Mixer>>,
    processor: Arc<Mutex<Processor>>,
    settings: AudioSettings,
    /// By account name.
    volumes: HashMap<String, u16>,
    bitrate_kbps: i64,
    microphone: Option<Published>,
    deafened: bool,
    /// Each voice heard, by track: its reader and whose it is.
    voices: HashMap<String, (JoinHandle<()>, String)>,
}

impl Live {
    fn open_speaker(&mut self) -> Result<(), String> {
        self.speaker = None;
        let (mixer, processor) = (self.mixer.clone(), self.processor.clone());
        self.speaker = Some(sound::open_output(
            self.settings.speaker.as_deref(),
            move |frame| {
                if let Ok(mut m) = mixer.lock() {
                    m.mix(frame);
                }
                if let Ok(mut p) = processor.lock() {
                    p.playing(frame);
                }
            },
        )?);
        Ok(())
    }

    fn volume(&self, name: &str) -> u16 {
        self.volumes.get(name).copied().unwrap_or(100)
    }

    /// Play `track` of `participant` from now on.
    fn listen(&mut self, track: RemoteAudioTrack, participant: &RemoteParticipant) {
        let sid = track.sid().to_string();
        let name = participant.name();
        if let Ok(mut m) = self.mixer.lock() {
            m.set_volume(&sid, self.volume(&name));
        }
        let mixer = self.mixer.clone();
        let key = sid.clone();
        let task = tokio::spawn(async move {
            let mut stream = NativeAudioStream::new(track.rtc_track(), RATE as i32, 1);
            while let Some(frame) = stream.next().await {
                if let Ok(mut m) = mixer.lock() {
                    m.push(&key, &frame.data);
                }
            }
        });
        if let Some((old, _)) = self.voices.insert(sid, (task, name)) {
            old.abort();
        }
    }

    fn stop_listening(&mut self, sid: &str) {
        if let Some((task, _)) = self.voices.remove(sid) {
            task.abort();
        }
        if let Ok(mut m) = self.mixer.lock() {
            m.remove(sid);
        }
    }

    fn set_volumes(&mut self, volumes: HashMap<String, u16>) {
        self.volumes = volumes;
        if let Ok(mut m) = self.mixer.lock() {
            for (sid, (_, name)) in &self.voices {
                m.set_volume(sid, self.volumes.get(name).copied().unwrap_or(100));
            }
        }
    }

    async fn set_microphone(&mut self, on: bool) -> Result<(), String> {
        if !on {
            self.close_microphone().await;
            return Ok(());
        }
        if self.microphone.is_some() {
            return Ok(());
        }
        let (source, publication) = publish(&self.room, self.bitrate_kbps, true).await?;
        let microphone =
            match Microphone::open(&self.settings, self.processor.clone(), source.clone()) {
                Ok(microphone) => microphone,
                Err(e) => {
                    let _ = self
                        .room
                        .local_participant()
                        .unpublish_track(&publication.sid())
                        .await;
                    return Err(e);
                }
            };
        self.microphone = Some(Published {
            input: Some(microphone),
            source,
            publication,
        });
        Ok(())
    }

    async fn close_microphone(&mut self) {
        if let Some(published) = self.microphone.take() {
            drop(published.input);
            let _ = self
                .room
                .local_participant()
                .unpublish_track(&published.publication.sid())
                .await;
        }
    }

    fn set_deafened(&mut self, deafened: bool) {
        self.deafened = deafened;
        if let Ok(mut m) = self.mixer.lock() {
            m.set_deafened(deafened);
        }
        // Nothing to receive while deafened, as the web client.
        for participant in self.room.remote_participants().values() {
            for publication in participant.track_publications().values() {
                if publication.kind() == TrackKind::Audio {
                    publication.set_enabled(!deafened);
                }
            }
        }
    }

    /// Use `settings` from now on: new processing at once, and the other
    /// devices reopened.
    fn apply(&mut self, settings: AudioSettings) -> Result<(), String> {
        let before = std::mem::replace(&mut self.settings, settings);
        if let Ok(mut p) = self.processor.lock() {
            *p = Processor::new(&self.settings);
        }
        if self.settings.speaker != before.speaker
            && let Err(e) = self.open_speaker()
        {
            log::warn!("voice: speaker: {e}");
        }
        if self.settings.microphone != before.microphone
            && let Some(published) = &mut self.microphone
        {
            // Close the old device before opening the new one.
            published.input = None;
            published.input = Some(
                Microphone::open(
                    &self.settings,
                    self.processor.clone(),
                    published.source.clone(),
                )
                .map_err(|e| format!("microphone: {e}"))?,
            );
        }
        Ok(())
    }
}

/// The microphone test: publish the microphone privately and record what
/// the listening connection hears.
async fn test(request: TestRequest, events: &TestEvents) -> Result<Recording, String> {
    let secrets = [request.token.as_str(), request.playback_token.as_str()];
    let ((listener, mut heard), (sender, _sent)) = tokio::try_join!(
        join(&request.url, &request.playback_token, secrets),
        join(&request.url, &request.token, secrets),
    )?;
    let processor = Arc::new(Mutex::new(Processor::new(&request.settings)));
    // No silence suppression, so the recording is whole.
    let result = async {
        let (source, _publication) = publish(&sender, request.bitrate_kbps, false).await?;
        let _microphone = Microphone::open(&request.settings, processor, source)?;
        let track = loop {
            match heard.recv().await {
                Some(RoomEvent::TrackSubscribed {
                    track: RemoteTrack::Audio(track),
                    ..
                }) => break track,
                Some(RoomEvent::Disconnected { .. }) | None => {
                    return Err("the test connection ended".to_string());
                }
                Some(_) => {}
            }
        };
        let _ = events.send(TestEvent::Recording);
        let wanted = RATE as usize * TEST_SECONDS as usize;
        let mut samples = Vec::with_capacity(wanted);
        let mut stream = NativeAudioStream::new(track.rtc_track(), RATE as i32, 1);
        let deadline = tokio::time::sleep(Duration::from_secs(TEST_SECONDS + 2));
        tokio::pin!(deadline);
        while samples.len() < wanted {
            tokio::select! {
                frame = stream.next() => match frame {
                    Some(frame) => samples.extend_from_slice(&frame.data),
                    None => break,
                },
                _ = &mut deadline => break,
            }
        }
        samples.truncate(wanted);
        if samples.is_empty() {
            return Err("nothing arrived".to_string());
        }
        Ok(Recording {
            samples: Arc::new(samples),
            sample_rate: RATE,
        })
    }
    .await;
    let _ = tokio::join!(sender.close(), listener.close());
    result
}

/// Connect to the room `token` opens; errors leave out every one of `secrets`.
async fn join(
    url: &str,
    token: &str,
    secrets: [&str; 2],
) -> Result<(Room, mpsc::UnboundedReceiver<RoomEvent>), String> {
    let url = signal_url(url, token).map_err(|e| e.to_string())?;
    let mut options = RoomOptions::default();
    options.auto_subscribe = true;
    Room::connect(&url, token, options).await.map_err(|e| {
        secrets
            .iter()
            .fold(e.to_string(), |text, secret| redact(&text, secret))
    })
}

/// Everyone in the room, you included; the server names each by account.
fn participants(room: &Room) -> Vec<Participant> {
    let local = room.local_participant();
    let mut seen = HashSet::new();
    let mut people = vec![Participant {
        identity: local.identity().to_string(),
        name: local.name(),
        local: true,
    }];
    seen.insert(local.identity().to_string());
    for (identity, participant) in room.remote_participants() {
        if seen.insert(identity.to_string()) {
            people.push(Participant {
                identity: identity.to_string(),
                name: participant.name(),
                local: false,
            });
        }
    }
    people
}

/// The reason given when the media connection cannot be made; the app shows
/// its own words, so this is for the log.
fn t_connect_failed() -> String {
    "could not connect to the media server".into()
}

/// The signalling address `url` with `token` as its `access_token`, the
/// form the IRCord backend reads.
fn signal_url(url: &str, token: &str) -> Result<String, url::ParseError> {
    let mut url = url::Url::parse(url)?;
    url.query_pairs_mut().append_pair("access_token", token);
    Ok(url.into())
}

/// `text` without `token`, for the log.
fn redact(text: &str, token: &str) -> String {
    if token.is_empty() {
        text.to_string()
    } else {
        text.replace(token, "…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_rides_in_the_signalling_query() {
        assert_eq!(
            signal_url("wss://chat.example/voice", "a.b+c").unwrap(),
            "wss://chat.example/voice?access_token=a.b%2Bc"
        );
        assert!(signal_url("not an address", "t").is_err());
    }

    #[test]
    fn tokens_stay_out_of_the_log() {
        assert_eq!(
            redact("wss://h/voice/rtc?access_token=abc.def failed", "abc.def"),
            "wss://h/voice/rtc?access_token=… failed"
        );
        assert_eq!(redact("plain", ""), "plain");
    }
}
