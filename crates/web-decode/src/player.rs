//! The player: decodes what a media source feeds it, plays the sound, shows
//! each picture when the sound reaches it, and seeks.
//!
//! - Each track decodes on its own thread. Video pictures are turned into
//!   BGRA at the size asked for and wait in a short queue; a picture that
//!   is already late is decoded (later pictures need it) but not converted,
//!   and counted as dropped, unless it is the newest there is and nothing
//!   waits to be shown: a decoder slower than the video then shows fewer
//!   pictures rather than none.
//! - The sound is the clock: the frames the sound card has taken, from the
//!   time of the first sample played ([`ircord_platform::audio::Stream`]).
//!   Without sound, or once it has ended, a wall clock that waits while no
//!   picture is ready.
//! - A third thread shows each picture once the clock reaches it.
//! - A seek empties everything, restarts the decoders and holds the clock at
//!   the target until the first picture there is ready.
//!
//! The media element is to drive it through `ircord_platform::video::Video`,
//! as it drives the system's player for a plain URL, and the source buffers
//! to feed it by asking [`Player::need`] and answering with [`Player::push`]
//! (see `track.rs` for what that assumes of them).

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ircord_platform::audio::{Output, Stream};
use ircord_platform::video::{Frame, State, Video};

use crate::codec::{AudioDecoder, VideoDecoder};
use crate::picture;
use crate::track::{Sample, Track};

/// The two kinds of track a player takes, one of each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}

/// Where the sound goes.
pub enum Sound {
    /// The system's default output device (a silent one if it has none).
    Device,
    /// No device: the samples are taken at the speed a card would take
    /// them, and dropped. For tests.
    Null,
}

/// What a track asks to be fed with next. It holds until the next seek: the
/// answer is pushed from the thread that seeks (see `track.rs`), so no push
/// meant for before a seek arrives after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Need {
    /// The time to feed from.
    pub from: f64,
    /// Start at the random access point at or before `from` (after a seek,
    /// or at the start), rather than at the first frame at or after it.
    pub key: bool,
}

/// How far ahead of the clock the input is kept, in seconds.
const AHEAD: f64 = 2.0;
/// Decoded sound kept ahead of the card, in seconds.
const SOUND_AHEAD: f64 = 0.5;
/// Decoded pictures kept waiting.
const PICTURES: usize = 6;
/// Pictures decoded ahead before the clock starts, at the start and after
/// a seek, so playback does not begin behind.
const PRIME: usize = 3;
/// How often the presenting thread looks at the clock.
const PRESENT_EVERY: Duration = Duration::from_millis(4);
/// A gap in the sound longer than this is filled with silence, an overlap
/// longer than this cut.
const GAP: f64 = 0.02;
/// The most silence a gap is filled with, in seconds; the clock jumps the
/// rest.
const MOST_SILENCE: f64 = 1.0;

/// A decoded picture, converted.
struct Picture {
    pts: f64,
    frame: Frame,
}

#[derive(Default)]
struct Lane {
    /// The track and a number bumped when it changes, so the thread makes
    /// a new decoder.
    track: Option<Track>,
    version: u64,
    input: VecDeque<Sample>,
    /// The end of what was pushed, and whether anything was since the last
    /// seek.
    fed_until: f64,
    fed: bool,
    /// The thread is working on a sample taken from `input`.
    busy: bool,
    /// The thread has given out everything the decoder held after the end
    /// of the stream.
    drained: bool,
}

struct Inner {
    video: Lane,
    audio: Lane,
    pictures: VecDeque<Picture>,
    current: Option<Frame>,
    /// The time of the picture shown.
    shown: Option<f64>,
    serial: u64,
    natural: Option<(u32, u32)>,
    picture_box: (u32, u32),

    playing: bool,
    /// The clock without sound: `base`, plus the time since `wall` while it
    /// runs.
    base: f64,
    wall: Option<Instant>,
    /// The sound's clock: the time of the first frame pushed since the last
    /// clear, and the time just after the last pushed.
    sound_base: Option<f64>,
    sound_next: f64,
    sound_rate: u32,
    sound_ended: bool,

    /// Bumped by every seek: work from before is dropped.
    generation: u64,
    seek_to: Option<f64>,
    seeks_asked: u64,
    seeks_done: u64,
    /// Show the next picture whatever the clock says (the first one, and
    /// the first after a seek).
    show_next: bool,
    /// Enough pictures are decoded ahead for the clock to start (see
    /// [`PRIME`]); until then sound and pictures wait.
    primed: bool,

    end_of_stream: bool,
    duration: Option<f64>,
    error: Option<String>,
    volume: f32,
    muted: bool,
    decoded: u64,
    dropped: u64,
    /// The most a picture was shown after its time, in seconds.
    #[cfg(test)]
    latest: f64,
    /// Added to every video decode, to play a slow processor.
    #[cfg(test)]
    slow: Duration,
    closing: bool,
}

struct Shared {
    inner: Mutex<Inner>,
    /// Wakes the decoding threads.
    work: Condvar,
    sound: Mutex<Option<Stream>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn with_sound<R>(&self, f: impl FnOnce(&Stream) -> R) -> Option<R> {
        self.sound.lock().unwrap().as_ref().map(f)
    }

    /// The media time now.
    fn clock(&self, inner: &Inner) -> f64 {
        if let Some(t) = inner.seek_to {
            return t;
        }
        if inner.audio.track.is_some() && !inner.sound_ended {
            return match inner.sound_base {
                Some(base) => {
                    let played = self.with_sound(|s| s.played()).unwrap_or(0);
                    base + played as f64 / inner.sound_rate.max(1) as f64
                }
                None => inner.base,
            };
        }
        match inner.wall {
            Some(since) => inner.base + since.elapsed().as_secs_f64(),
            None => inner.base,
        }
    }

    /// The card plays while the player does, once the first picture is up
    /// (at the start and after a seek): sound and picture start together.
    /// After an error it stays silent.
    fn gate_sound(&self, inner: &Inner) {
        let held = !inner.playing
            || inner.error.is_some()
            || (inner.video.track.is_some() && !ready(inner));
        self.with_sound(|s| s.set_paused(held));
    }

    /// Stop the wall clock where it is.
    fn hold_wall(&self, inner: &mut Inner) {
        if inner.wall.is_some() {
            inner.base = self.clock(inner);
            inner.wall = None;
        }
    }
}

/// A media source's player. Dropping it stops everything.
pub struct Player {
    shared: Arc<Shared>,
    sound: Sound,
    /// The device, kept open while the player is.
    output: Option<Output>,
    threads: Vec<JoinHandle<()>>,
}

impl Player {
    /// A player whose pictures are at most `picture_box` (width, height).
    pub fn new(sound: Sound, picture_box: (u32, u32)) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                video: Lane::default(),
                audio: Lane::default(),
                pictures: VecDeque::new(),
                current: None,
                shown: None,
                serial: 0,
                natural: None,
                picture_box: (picture_box.0.max(2), picture_box.1.max(2)),
                playing: false,
                base: 0.0,
                wall: None,
                sound_base: None,
                sound_next: 0.0,
                sound_rate: 0,
                sound_ended: false,
                generation: 0,
                seek_to: None,
                seeks_asked: 0,
                seeks_done: 0,
                show_next: true,
                primed: false,
                end_of_stream: false,
                duration: None,
                error: None,
                volume: 1.0,
                muted: false,
                decoded: 0,
                dropped: 0,
                #[cfg(test)]
                latest: 0.0,
                #[cfg(test)]
                slow: Duration::ZERO,
                closing: false,
            }),
            work: Condvar::new(),
            sound: Mutex::new(None),
        });
        let present = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("ircord-web-present".into())
                .spawn(move || present(&shared))
                .map_err(|e| e.to_string())?
        };
        Ok(Self {
            shared,
            sound,
            output: None,
            threads: vec![present],
        })
    }

    /// Add a track, or change the codec of the one of its kind (a new
    /// initialization segment, `changeType`). The first of each kind starts
    /// its decoding thread.
    pub fn add_track(&mut self, track: Track) -> Result<Kind, String> {
        // Fail now, not on the thread, for a setup the decoders refuse.
        let kind = if track.codec.is_video() {
            Kind::Video
        } else {
            let decoder = AudioDecoder::new(&track)?;
            self.open_sound(decoder.channels(), decoder.rate());
            Kind::Audio
        };
        let first = {
            let mut inner = self.shared.lock();
            let lane = match kind {
                Kind::Video => &mut inner.video,
                Kind::Audio => &mut inner.audio,
            };
            let first = lane.track.is_none();
            if lane.track.as_ref() != Some(&track) {
                lane.track = Some(track);
                lane.version += 1;
            }
            first
        };
        if first {
            let shared = self.shared.clone();
            let (name, run): (&str, fn(&Shared)) = match kind {
                Kind::Video => ("ircord-web-video", decode_video),
                Kind::Audio => ("ircord-web-audio", decode_audio),
            };
            self.threads.push(
                std::thread::Builder::new()
                    .name(name.into())
                    .spawn(move || run(&shared))
                    .map_err(|e| e.to_string())?,
            );
        }
        self.shared.work.notify_all();
        Ok(kind)
    }

    fn open_sound(&mut self, channels: u16, rate: u32) {
        if self
            .shared
            .with_sound(|s| (s.channels(), s.rate()) == (channels, rate))
            == Some(true)
        {
            return;
        }
        let output = self.output.get_or_insert_with(|| match self.sound {
            Sound::Device => Output::open().unwrap_or_else(|e| {
                log::warn!("no sound device ({e}): the video plays silently");
                Output::null()
            }),
            Sound::Null => Output::null(),
        });
        let stream = output.stream(channels, rate);
        *self.shared.sound.lock().unwrap() = Some(stream);
        let mut inner = self.shared.lock();
        inner.sound_rate = rate;
        inner.sound_base = None;
        let volume = if inner.muted { 0.0 } else { inner.volume };
        self.shared.with_sound(|s| s.set_volume(volume));
        self.shared.gate_sound(&inner);
    }

    /// What `kind`'s track wants next, if it wants anything: the source
    /// buffer answers with [`Player::push`]. Nothing after the end of the
    /// stream or an error.
    pub fn need(&self, kind: Kind) -> Option<Need> {
        let inner = self.shared.lock();
        if inner.error.is_some() || inner.end_of_stream {
            return None;
        }
        let lane = match kind {
            Kind::Video => &inner.video,
            Kind::Audio => &inner.audio,
        };
        lane.track.as_ref()?;
        let clock = self.shared.clock(&inner);
        if !lane.fed {
            return Some(Need {
                from: inner.seek_to.unwrap_or(clock),
                key: true,
            });
        }
        (lane.fed_until < clock + AHEAD).then_some(Need {
            from: lane.fed_until,
            key: false,
        })
    }

    /// One coded frame of `kind`'s track, in decode order. After the end
    /// of the stream it takes the end back (an append after
    /// `endOfStream()`): the clock waits at the end for what comes.
    pub fn push(&self, kind: Kind, sample: Sample) {
        let mut inner = self.shared.lock();
        if inner.end_of_stream {
            inner.end_of_stream = false;
            if inner.sound_ended {
                // The sound starts its clock again from the first sample
                // pushed; the card is empty, and counts from nothing.
                let at = self.shared.clock(&inner);
                inner.sound_ended = false;
                inner.sound_base = None;
                inner.base = at;
                inner.wall = None;
                self.shared.with_sound(|s| s.clear());
            }
        }
        let lane = match kind {
            Kind::Video => &mut inner.video,
            Kind::Audio => &mut inner.audio,
        };
        let end = sample.pts + sample.duration.max(0.0);
        lane.fed_until = if lane.fed {
            lane.fed_until.max(end)
        } else {
            end
        };
        lane.fed = true;
        lane.drained = false;
        lane.input.push_back(sample);
        drop(inner);
        self.shared.work.notify_all();
    }

    /// No more input will come (`MediaSource.endOfStream()`); a push or a
    /// seek takes it back.
    pub fn end_of_stream(&self) {
        self.shared.lock().end_of_stream = true;
        self.shared.work.notify_all();
    }

    /// The media source's `duration`.
    pub fn set_duration(&self, seconds: f64) {
        self.shared.lock().duration = seconds.is_finite().then_some(seconds.max(0.0));
    }

    /// Pictures decoded and pictures dropped for being late
    /// (`getVideoPlaybackQuality`).
    pub fn quality(&self) -> (u64, u64) {
        let inner = self.shared.lock();
        (inner.decoded, inner.dropped)
    }

    /// The time of the picture shown (`requestVideoFrameCallback`'s
    /// `mediaTime`).
    pub fn picture_time(&self) -> Option<f64> {
        self.shared.lock().shown
    }

    /// The error that stopped playback, if one did.
    pub fn error(&self) -> Option<String> {
        self.shared.lock().error.clone()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.lock().closing = true;
        self.shared.work.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        *self.shared.sound.lock().unwrap() = None;
    }
}

impl Video for Player {
    fn play(&self) {
        let mut inner = self.shared.lock();
        inner.playing = true;
        self.shared.gate_sound(&inner);
        drop(inner);
        self.shared.work.notify_all();
    }

    fn pause(&self) {
        let mut inner = self.shared.lock();
        inner.playing = false;
        self.shared.hold_wall(&mut inner);
        self.shared.gate_sound(&inner);
    }

    fn seek(&self, to: Duration) {
        let to = to.as_secs_f64();
        let mut inner = self.shared.lock();
        inner.generation += 1;
        inner.seeks_asked += 1;
        inner.seek_to = Some(to);
        inner.base = to;
        inner.wall = None;
        inner.pictures.clear();
        inner.show_next = true;
        inner.primed = false;
        inner.end_of_stream = false;
        inner.sound_base = None;
        inner.sound_ended = false;
        let inner_ref = &mut *inner;
        for lane in [&mut inner_ref.video, &mut inner_ref.audio] {
            lane.input.clear();
            lane.fed = false;
            lane.drained = false;
        }
        self.shared.with_sound(|s| s.clear());
        if inner.video.track.is_none() && inner.audio.track.is_none() {
            inner.seek_to = None;
            inner.seeks_done = inner.seeks_asked;
        }
        self.shared.gate_sound(&inner);
        drop(inner);
        self.shared.work.notify_all();
    }

    fn set_volume(&self, volume: f32) {
        let mut inner = self.shared.lock();
        inner.volume = volume.clamp(0.0, 1.0);
        let v = if inner.muted { 0.0 } else { inner.volume };
        drop(inner);
        self.shared.with_sound(|s| s.set_volume(v));
    }

    fn set_muted(&self, muted: bool) {
        let mut inner = self.shared.lock();
        inner.muted = muted;
        let v = if muted { 0.0 } else { inner.volume };
        drop(inner);
        self.shared.with_sound(|s| s.set_volume(v));
    }

    fn state(&self) -> State {
        let inner = self.shared.lock();
        if inner.error.is_some() {
            return State::Failed;
        }
        if ended(&self.shared, &inner) {
            return State::Ended;
        }
        let waiting = inner.seek_to.is_some()
            || (inner.video.track.is_some() && !ready(&inner))
            || (inner.playing && starving(&self.shared, &inner));
        if waiting {
            State::Loading
        } else if inner.playing {
            State::Playing
        } else {
            State::Paused
        }
    }

    fn position(&self) -> Duration {
        let inner = self.shared.lock();
        let mut t = self.shared.clock(&inner).max(0.0);
        if ended(&self.shared, &inner) {
            t = end_time(&inner);
        }
        if let Some(d) = inner.duration {
            t = t.min(d);
        }
        Duration::from_secs_f64(t)
    }

    fn duration(&self) -> Option<Duration> {
        self.shared.lock().duration.map(Duration::from_secs_f64)
    }

    fn frame(&self, after: u64) -> Option<Frame> {
        let inner = self.shared.lock();
        inner.current.as_ref().filter(|f| f.serial > after).cloned()
    }

    fn natural_size(&self) -> Option<(u32, u32)> {
        self.shared.lock().natural
    }

    fn seeks_done(&self) -> Option<u64> {
        Some(self.shared.lock().seeks_done)
    }

    fn seeks_asked(&self) -> Option<u64> {
        Some(self.shared.lock().seeks_asked)
    }

    /// Only normal speed: changing the speed of the sound with its pitch
    /// kept is not done here.
    fn set_rate(&self, rate: f64) -> bool {
        rate == 1.0
    }
}

/// Whether the video is ready for the clock to run: its first picture is
/// up and enough are decoded ahead, or all there is.
fn ready(inner: &Inner) -> bool {
    inner.seek_to.is_none() && inner.current.is_some() && inner.primed
}

/// Latch [`Inner::primed`] once enough pictures wait, or the decoder has
/// given out everything after the end of the stream.
fn prime(inner: &mut Inner) {
    if !inner.primed
        && inner.current.is_some()
        && (inner.pictures.len() >= PRIME
            || (inner.end_of_stream && inner.video.input.is_empty() && inner.video.drained))
    {
        inner.primed = true;
    }
}

/// Whether everything has been played after the end of the stream.
fn ended(shared: &Shared, inner: &Inner) -> bool {
    if !inner.end_of_stream || inner.seek_to.is_some() {
        return false;
    }
    let video_done = inner.video.track.is_none()
        || (inner.video.input.is_empty()
            && !inner.video.busy
            && inner.video.drained
            && inner.pictures.is_empty());
    let audio_done = inner.audio.track.is_none()
        || (inner.audio.input.is_empty() && !inner.audio.busy && inner.sound_ended);
    video_done && audio_done && (inner.audio.track.is_some() || wall_past_end(shared, inner))
}

/// Without sound, the end comes when the clock passes the last picture's
/// time and length.
fn wall_past_end(shared: &Shared, inner: &Inner) -> bool {
    shared.clock(inner) >= inner.video.fed_until - 1e-3
}

/// The end of what was fed: the position once ended.
fn end_time(inner: &Inner) -> f64 {
    [&inner.video, &inner.audio]
        .into_iter()
        .filter(|lane| lane.track.is_some() && lane.fed)
        .map(|lane| lane.fed_until)
        .fold(0.0, f64::max)
}

/// Playing, but out of input to play.
fn starving(shared: &Shared, inner: &Inner) -> bool {
    if inner.end_of_stream {
        return false;
    }
    if inner.audio.track.is_some() && !inner.sound_ended {
        let dry = shared.with_sound(|s| s.starved() && s.queued() == 0);
        return dry.unwrap_or(false);
    }
    inner.video.track.is_some() && inner.pictures.is_empty() && inner.wall.is_none()
}

/// The video track's thread.
fn decode_video(shared: &Shared) {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);
    let mut decoder: Option<VideoDecoder> = None;
    let mut version = 0;
    let mut generation = 0;
    loop {
        let mut inner = shared.lock();
        loop {
            if inner.closing || inner.error.is_some() {
                return;
            }
            let room = inner.pictures.len() < PICTURES;
            let drain = inner.end_of_stream && inner.video.input.is_empty() && !inner.video.drained;
            if inner.generation != generation
                || inner.video.version != version
                || (room && (!inner.video.input.is_empty() || drain))
            {
                break;
            }
            inner = shared
                .work
                .wait_timeout(inner, Duration::from_millis(50))
                .unwrap()
                .0;
        }
        if inner.video.version != version {
            version = inner.video.version;
            let track = inner.video.track.clone().expect("a video track");
            drop(inner);
            match VideoDecoder::new(&track, threads) {
                Ok(d) => decoder = Some(d),
                Err(e) => return fail(shared, e),
            }
            continue;
        }
        let Some(d) = decoder.as_mut() else {
            drop(inner);
            return fail(shared, "a video sample came before its track".into());
        };
        if inner.generation != generation {
            generation = inner.generation;
            drop(inner);
            d.flush();
            continue;
        }
        #[cfg(test)]
        let slow = inner.slow;
        let sample = inner.video.input.pop_front();
        inner.video.busy = true;
        drop(inner);
        let result = match &sample {
            Some(s) => d.send(&s.data, (s.pts * 1e6).round() as i64),
            None => Ok(()),
        };
        #[cfg(test)]
        std::thread::sleep(slow);
        let frame_length = sample.as_ref().map(|s| s.duration).unwrap_or(0.0);
        let result = result.and_then(|()| take_pictures(shared, d, generation, frame_length));
        let mut inner = shared.lock();
        inner.video.busy = false;
        if sample.is_none() && inner.generation == generation {
            inner.video.drained = true;
        }
        drop(inner);
        if let Err(e) = result {
            return fail(shared, e);
        }
    }
}

/// Every picture the decoder has ready, converted and queued unless late.
/// Of late pictures only the newest is kept, and only when nothing waits
/// to be shown: a decoder slower than the video shows fewer pictures, not
/// none.
fn take_pictures(
    shared: &Shared,
    decoder: &mut VideoDecoder,
    generation: u64,
    frame_length: f64,
) -> Result<(), String> {
    let mut late: Option<crate::codec::Picture> = None;
    while let Some(p) = decoder.picture()? {
        let pts = p.pts() as f64 / 1e6;
        {
            let mut inner = shared.lock();
            if inner.generation != generation {
                return Ok(());
            }
            inner.decoded += 1;
            let clock = shared.clock(&inner);
            if inner.seek_to.is_some_and(|t| pts + frame_length / 2.0 < t) {
                // Before a seek's target: never shown.
                continue;
            }
            let running = inner.playing && ready(&inner);
            if late.take().is_some() {
                inner.dropped += 1;
            }
            if running && pts + frame_length.max(0.001) < clock {
                late = Some(p);
                continue;
            }
        }
        queue_picture(shared, generation, &p)?;
    }
    if let Some(p) = late {
        let mut inner = shared.lock();
        if inner.generation != generation {
            return Ok(());
        }
        if !inner.pictures.is_empty() {
            inner.dropped += 1;
            return Ok(());
        }
        drop(inner);
        queue_picture(shared, generation, &p)?;
    }
    Ok(())
}

/// A picture converted to the size asked for and queued to be shown.
fn queue_picture(
    shared: &Shared,
    generation: u64,
    p: &crate::codec::Picture,
) -> Result<(), String> {
    let pts = p.pts() as f64 / 1e6;
    let size = p.size();
    let picture_box = shared.lock().picture_box;
    let Some(yuv) = p.yuv() else {
        return Err("the video's pictures are not 8-bit".into());
    };
    let (w, h) = picture::fit(size.0, size.1, picture_box.0, picture_box.1);
    let bgra = picture::to_bgra(&yuv, w, h);
    let mut inner = shared.lock();
    if inner.generation != generation {
        return Ok(());
    }
    inner.natural = Some(size);
    inner.pictures.push_back(Picture {
        pts,
        frame: Frame {
            width: w,
            height: h,
            bgra,
            serial: 0,
        },
    });
    Ok(())
}

/// The audio track's thread.
fn decode_audio(shared: &Shared) {
    let mut decoder: Option<AudioDecoder> = None;
    let mut version = 0;
    let mut generation = 0;
    loop {
        let mut inner = shared.lock();
        loop {
            if inner.closing || inner.error.is_some() {
                return;
            }
            let ahead = shared
                .with_sound(|s| s.queued() as f64 / s.rate() as f64)
                .unwrap_or(0.0);
            if inner.generation != generation
                || inner.audio.version != version
                || (!inner.audio.input.is_empty() && ahead < SOUND_AHEAD)
            {
                break;
            }
            // The end of the sound: the card has taken everything.
            if inner.end_of_stream
                && inner.audio.input.is_empty()
                && !inner.sound_ended
                && shared.with_sound(|s| s.queued() == 0 && s.starved()) == Some(true)
            {
                let at = shared.clock(&inner);
                inner.sound_ended = true;
                inner.base = at;
                inner.wall = inner.playing.then(Instant::now);
            }
            inner = shared
                .work
                .wait_timeout(inner, Duration::from_millis(10))
                .unwrap()
                .0;
        }
        if inner.audio.version != version {
            version = inner.audio.version;
            let track = inner.audio.track.clone().expect("an audio track");
            drop(inner);
            match AudioDecoder::new(&track) {
                Ok(d) => decoder = Some(d),
                Err(e) => return fail(shared, e),
            }
            continue;
        }
        let Some(d) = decoder.as_mut() else {
            drop(inner);
            return fail(shared, "an audio sample came before its track".into());
        };
        if inner.generation != generation {
            generation = inner.generation;
            drop(inner);
            d.flush();
            continue;
        }
        let Some(sample) = inner.audio.input.pop_front() else {
            continue;
        };
        inner.audio.busy = true;
        drop(inner);
        let (channels, rate) = (d.channels() as usize, d.rate());
        // Opus's pre-skip, at the very start of the stream.
        let skip = if sample.pts <= 1e-6 { d.pre_skip() } else { 0 };
        let result = d.decode(&sample.data).map(|pcm| {
            let pcm = &pcm[(skip * channels).min(pcm.len())..];
            queue_sound(shared, generation, sample.pts, rate, channels, pcm);
        });
        shared.lock().audio.busy = false;
        if let Err(e) = result {
            return fail(shared, e);
        }
    }
}

/// Decoded samples presented from `pts` to the card: the part before a
/// seek's target cut off, gaps filled with silence (up to
/// [`MOST_SILENCE`]; the clock jumps the rest when the samples are queued,
/// not when they are heard) and overlaps cut.
fn queue_sound(
    shared: &Shared,
    generation: u64,
    mut pts: f64,
    rate: u32,
    channels: usize,
    mut pcm: &[f32],
) {
    let mut inner = shared.lock();
    if inner.generation != generation {
        return;
    }
    let rate_f = rate as f64;
    let cut = |pcm: &mut &[f32], pts: &mut f64, seconds: f64| {
        let frames = ((seconds * rate_f).round() as usize).min(pcm.len() / channels);
        *pcm = &pcm[frames * channels..];
        *pts += frames as f64 / rate_f;
    };
    if let Some(t) = inner.seek_to.filter(|&t| t > pts) {
        let by = t - pts;
        cut(&mut pcm, &mut pts, by);
    }
    let mut silence = 0;
    match inner.sound_base {
        None => {
            if pcm.is_empty() {
                return;
            }
            inner.sound_base = Some(pts);
            inner.sound_next = pts;
        }
        Some(_) => {
            let next = inner.sound_next;
            if pts > next + GAP {
                let gap = pts - next;
                let fill = gap.min(MOST_SILENCE);
                silence = (fill * rate_f).round() as usize;
                if gap > fill {
                    let jump = gap - fill;
                    inner.sound_base = inner.sound_base.map(|b| b + jump);
                    inner.sound_next += jump;
                }
            } else if pts < next - GAP {
                let by = next - pts;
                cut(&mut pcm, &mut pts, by);
            }
        }
    }
    let frames = silence + pcm.len() / channels;
    inner.sound_next += frames as f64 / rate_f;
    // With no picture to wait for, a seek ends with its first sound.
    if inner.video.track.is_none() && inner.seek_to.is_some() {
        inner.seek_to = None;
        inner.seeks_done = inner.seeks_asked;
        shared.gate_sound(&inner);
    }
    // Pushed under the lock, so a seek cannot clear the card in between.
    shared.with_sound(|s| {
        if silence > 0 {
            s.push(&vec![0.0; silence * channels]);
        }
        s.push(pcm);
    });
}

/// Playback stops for good: the sound is held, nothing more is asked for,
/// and the other track's thread ends too.
fn fail(shared: &Shared, error: String) {
    log::warn!("web video: {error}");
    let mut inner = shared.lock();
    inner.error.get_or_insert(error);
    shared.gate_sound(&inner);
    drop(inner);
    shared.work.notify_all();
}

/// The presenting thread: shows each picture when the clock reaches it.
fn present(shared: &Shared) {
    loop {
        let mut inner = shared.lock();
        if inner.closing {
            return;
        }
        let was_ready = ready(&inner);
        let mut shown = false;
        if inner.show_next {
            if let Some(p) = inner.pictures.pop_front() {
                show(&mut inner, p);
                shown = true;
                inner.show_next = false;
                if inner.seek_to.take().is_some() {
                    inner.seeks_done = inner.seeks_asked;
                }
                shared.gate_sound(&inner);
            } else if inner.seek_to.is_some()
                && inner.end_of_stream
                && inner.video.input.is_empty()
                && inner.video.drained
                && !inner.video.busy
            {
                // Sought past the last picture.
                inner.seek_to = None;
                inner.seeks_done = inner.seeks_asked;
                inner.show_next = false;
                shared.gate_sound(&inner);
            }
        } else if ready(&inner) {
            let clock = shared.clock(&inner);
            let mut due = None;
            while inner
                .pictures
                .front()
                .is_some_and(|p| p.pts <= clock + 0.002)
            {
                if due.is_some() {
                    inner.dropped += 1;
                }
                due = inner.pictures.pop_front();
            }
            if let Some(p) = due {
                #[cfg(test)]
                {
                    inner.latest = inner.latest.max(clock - p.pts);
                }
                show(&mut inner, p);
                shown = true;
            }
        }
        prime(&mut inner);
        if ready(&inner) != was_ready {
            shared.gate_sound(&inner);
        }
        // The wall clock runs while playing without sound and a picture
        // is there to show next; it waits when none is, and stops at the
        // end.
        let wall_clock = inner.audio.track.is_none() || inner.sound_ended;
        if ended(shared, &inner) {
            shared.hold_wall(&mut inner);
            inner.base = end_time(&inner);
        } else if wall_clock {
            let waiting = inner.pictures.is_empty() && !inner.end_of_stream;
            if inner.playing && (ready(&inner) || inner.video.track.is_none()) && !waiting {
                if inner.wall.is_none() {
                    inner.wall = Some(Instant::now());
                }
            } else {
                shared.hold_wall(&mut inner);
            }
        }
        drop(inner);
        if shown {
            shared.work.notify_all();
        }
        std::thread::sleep(PRESENT_EVERY);
    }
}

fn show(inner: &mut Inner, p: Picture) {
    inner.serial += 1;
    inner.shown = Some(p.pts);
    let mut frame = p.frame;
    frame.serial = inner.serial;
    inner.current = Some(frame);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata;
    use crate::track::Codec;

    /// A source buffer's part: holds every coded frame and answers the
    /// player's [`Need`]s, as the specification's track buffers would.
    struct Feeder {
        video: Vec<Sample>,
        audio: Vec<Sample>,
        next: [usize; 2],
        ended: bool,
    }

    impl Feeder {
        fn feed(&mut self, p: &Player) {
            for (i, kind) in [Kind::Video, Kind::Audio].into_iter().enumerate() {
                let samples = if i == 0 { &self.video } else { &self.audio };
                while let Some(need) = p.need(kind) {
                    if need.key {
                        self.next[i] = samples
                            .iter()
                            .rposition(|s| s.key && s.pts <= need.from + 1e-9)
                            .unwrap_or(0);
                        self.ended = false;
                    }
                    let Some(s) = samples.get(self.next[i]) else {
                        break;
                    };
                    p.push(kind, s.clone());
                    self.next[i] += 1;
                }
            }
            let done = (self.video.is_empty() || self.next[0] >= self.video.len())
                && (self.audio.is_empty() || self.next[1] >= self.audio.len());
            if done && !self.ended {
                p.end_of_stream();
                self.ended = true;
            }
        }
    }

    /// The AV1 conformance stream with film grain (10 frames, 352 × 288,
    /// 30 a second) and half a second of Opus. Holds the AV1 lock
    /// ([`testdata::one_av1_decoder`]) as long as the player lives.
    fn av1_and_opus(
        picture_box: (u32, u32),
    ) -> (Player, Feeder, std::sync::MutexGuard<'static, ()>) {
        let one = testdata::one_av1_decoder();
        let video = testdata::ivf("av1-1-b8-23-film_grain-50.ivf");
        let audio: Vec<Sample> = crate::opus::tests::sine_packets(440.0, 25)
            .into_iter()
            .enumerate()
            .map(|(i, data)| Sample {
                pts: i as f64 * 0.02,
                duration: 0.02,
                key: true,
                data: data.into(),
            })
            .collect();
        let mut player = Player::new(Sound::Null, picture_box).unwrap();
        assert_eq!(
            player.add_track(Track::new(Codec::Av1, Vec::new())),
            Ok(Kind::Video)
        );
        let mut head = b"OpusHead".to_vec();
        head.extend([1, 2, 0, 0, 0x80, 0xbb, 0, 0, 0, 0, 0]);
        assert_eq!(
            player.add_track(Track::new(Codec::Opus, head)),
            Ok(Kind::Audio)
        );
        player.set_duration(0.5);
        let feeder = Feeder {
            video,
            audio,
            next: [0, 0],
            ended: false,
        };
        (player, feeder, one)
    }

    /// Runs `step` every 2 ms, feeding, until it says stop. The limit is
    /// only against a hang: no test here counts on a fast processor.
    fn run(p: &Player, f: &mut Feeder, mut step: impl FnMut(&Player) -> bool) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) {
            f.feed(p);
            if !step(p) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out in state {:?}", p.state());
    }

    /// Waits until the position stops moving (what the card already took
    /// counted), and returns it.
    fn settled_position(p: &Player) -> Duration {
        let started = Instant::now();
        let mut last = p.position();
        loop {
            std::thread::sleep(Duration::from_millis(40));
            let now = p.position();
            if now == last || started.elapsed() > Duration::from_secs(10) {
                return now;
            }
            last = now;
        }
    }

    fn latest(p: &Player) -> f64 {
        p.shared.lock().latest
    }

    #[test]
    fn plays_picture_and_sound_in_step_to_the_end() {
        let (p, mut f, _one) = av1_and_opus((64, 64));
        // The first picture comes before playing (the element's
        // HAVE_CURRENT_DATA); the player is ready once a few more are
        // decoded, and the clock waits for that.
        run(&p, &mut f, |p| p.frame(0).is_none());
        run(&p, &mut f, |p| p.state() == State::Loading);
        assert_eq!(p.state(), State::Paused);
        assert_eq!(p.position(), Duration::ZERO);
        assert_eq!(p.natural_size(), Some((352, 288)));
        let first = p.frame(0).unwrap();
        assert_eq!((first.width, first.height), (64, 52));
        assert_eq!(p.picture_time(), Some(0.0));
        p.play();
        let mut serial = first.serial;
        let mut shown = vec![0.0];
        let mut early: f64 = 0.0;
        run(&p, &mut f, |p| {
            if let Some(frame) = p.frame(serial) {
                serial = frame.serial;
                let at = p.picture_time().unwrap();
                // Read after the picture went up, so a slow test only makes
                // the clock look later, never earlier.
                let clock = p.position().as_secs_f64();
                early = early.max(at - clock);
                shown.push(at);
            }
            p.state() != State::Ended
        });
        // Every picture, in order, none before the sound reaches it and
        // none much after (as the presenting thread measured it).
        assert!(shown.windows(2).all(|w| w[1] > w[0]), "{shown:?}");
        let (decoded, dropped) = p.quality();
        assert_eq!(decoded, 10);
        assert_eq!(shown.len() as u64 + dropped, 10, "{shown:?}");
        assert!(dropped <= 2, "{dropped} dropped");
        assert!(early <= 0.003, "a picture came {early:.3} s early");
        let late = latest(&p);
        assert!(late < 0.1, "a picture came {late:.3} s late");
        // The end is the sound's end, half a second in.
        let end = p.position().as_secs_f64();
        assert!((0.45..=0.5).contains(&end), "ended at {end}");
        assert_eq!(p.error(), None);
    }

    #[test]
    fn a_seek_restarts_at_the_key_frame_and_shows_the_target() {
        let (p, mut f, _one) = av1_and_opus((64, 64));
        run(&p, &mut f, |p| p.frame(0).is_none());
        p.play();
        run(&p, &mut f, |p| p.position() < Duration::from_millis(60));
        // Paused, so the position after the seek is exact however long the
        // test takes to look.
        p.pause();
        p.seek(Duration::from_millis(200));
        assert_eq!((p.seeks_asked(), p.seeks_done()), (Some(1), Some(0)));
        assert_eq!(p.state(), State::Loading);
        assert_eq!(p.position(), Duration::from_millis(200));
        assert_eq!(
            p.need(Kind::Video),
            Some(Need {
                from: 0.2,
                key: true
            })
        );
        run(&p, &mut f, |p| p.seeks_done() != Some(1));
        // The first picture shown is the one at the target, not the key
        // frame the decoding started from.
        let at = p.picture_time().unwrap();
        assert!((0.2 - 1.0 / 60.0..0.25).contains(&at), "showed {at}");
        let pos = p.position().as_secs_f64();
        assert!((0.2..0.201).contains(&pos), "at {pos}");
        p.play();
        run(&p, &mut f, |p| p.state() != State::Ended);
        assert!(p.position() >= Duration::from_millis(450));
    }

    #[test]
    fn without_sound_a_wall_clock_paces_the_pictures() {
        let mut p = Player::new(Sound::Null, (32, 32)).unwrap();
        p.add_track(Track::new(Codec::Vp9, Vec::new())).unwrap();
        let mut f = Feeder {
            video: testdata::ivf("vp9-176x144.ivf"),
            audio: Vec::new(),
            next: [0, 0],
            ended: false,
        };
        run(&p, &mut f, |p| p.frame(0).is_none());
        let started = Instant::now();
        p.play();
        run(&p, &mut f, |p| p.state() != State::Ended);
        let took = started.elapsed().as_secs_f64();
        // Twelve pictures at 30 a second: not faster (the upper limit is
        // only against a clock that never stops waiting).
        assert!((0.35..10.0).contains(&took), "took {took}");
        // The clock stops at the end of the last picture, and stays.
        let end = p.position();
        assert!(
            (0.38..=0.4).contains(&end.as_secs_f64()),
            "ended at {end:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(p.position(), end);
        assert_eq!(p.need(Kind::Video), None, "nothing asked after the end");
    }

    #[test]
    fn a_pause_stops_the_clock() {
        let (p, mut f, _one) = av1_and_opus((32, 32));
        run(&p, &mut f, |p| p.frame(0).is_none());
        p.play();
        run(&p, &mut f, |p| p.position() < Duration::from_millis(100));
        p.pause();
        // What the card already took may still count; then it stands.
        let held = settled_position(&p);
        assert!(held < Duration::from_millis(400), "held at {held:?}");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(p.position(), held);
        assert_eq!(p.state(), State::Paused);
        p.set_muted(true);
        p.play();
        run(&p, &mut f, |p| {
            p.position() < held + Duration::from_millis(100)
        });
        assert!(!p.set_rate(2.0) && p.set_rate(1.0));
    }

    #[test]
    fn a_broken_stream_fails() {
        let mut p = Player::new(Sound::Null, (32, 32)).unwrap();
        p.add_track(Track::new(Codec::Vp9, Vec::new())).unwrap();
        p.push(
            Kind::Video,
            Sample {
                pts: 0.0,
                duration: 0.04,
                key: true,
                data: vec![0x82, 0x49, 0x83, 0x42, 0x00, 0xff, 0xff].into(),
            },
        );
        let started = Instant::now();
        while p.state() != State::Failed && started.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(p.state(), State::Failed);
        assert!(p.error().unwrap().starts_with("VP9"));
        // Nothing more is asked for.
        assert_eq!(p.need(Kind::Video), None);
        // A setup the decoders refuse is refused at once.
        assert!(
            p.add_track(Track::new(Codec::Aac, vec![0x2b, 0x92]))
                .is_err()
        );
    }

    /// A decoder slower than the video still moves the picture on, at a
    /// lower rate: the newest late picture is shown, the rest dropped.
    #[test]
    fn a_slow_decoder_shows_fewer_pictures_not_none() {
        let (p, mut f, _one) = av1_and_opus((32, 32));
        // 10 pictures a second against the video's 30: from the fifth on,
        // every picture is late when it comes out.
        p.shared.lock().slow = Duration::from_millis(100);
        run(&p, &mut f, |p| p.state() == State::Loading);
        p.play();
        let mut serial = 0;
        let mut shown = Vec::new();
        run(&p, &mut f, |p| {
            if let Some(frame) = p.frame(serial) {
                serial = frame.serial;
                shown.push(p.picture_time().unwrap());
            }
            p.state() != State::Ended
        });
        // The last picture (at 0.3 s) is reached, not a still image from
        // the first few.
        let last = *shown.last().unwrap();
        assert!(last >= 0.29, "the picture stopped at {last}: {shown:?}");
        assert_eq!(p.quality().0, 10);
    }

    /// Appending after the end of the stream plays on from the end.
    #[test]
    fn a_push_after_the_end_plays_on() {
        let (p, mut f, _one) = av1_and_opus((32, 32));
        p.play();
        run(&p, &mut f, |p| p.state() != State::Ended);
        // Another half second, from the end.
        p.set_duration(1.0);
        let later = |samples: &[Sample]| -> Vec<Sample> {
            samples
                .iter()
                .map(|s| Sample {
                    pts: s.pts + 0.5,
                    ..s.clone()
                })
                .collect()
        };
        let (video, audio) = (later(&f.video), later(&f.audio));
        for s in video {
            p.push(Kind::Video, s);
        }
        for s in audio {
            p.push(Kind::Audio, s);
        }
        p.end_of_stream();
        let started = Instant::now();
        while p.state() != State::Ended && started.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let end = p.position().as_secs_f64();
        assert!((0.95..=1.0).contains(&end), "ended at {end}");
        let at = p.picture_time().unwrap();
        assert!(at >= 0.75, "the last picture shown was at {at}");
    }

    /// A long gap in the sound is filled with a second of silence at most;
    /// the clock jumps the rest.
    #[test]
    fn a_long_gap_in_the_sound_is_not_filled_whole() {
        let mut p = Player::new(Sound::Null, (32, 32)).unwrap();
        let mut head = b"OpusHead".to_vec();
        head.extend([1, 2, 0, 0, 0x80, 0xbb, 0, 0, 0, 0, 0]);
        p.add_track(Track::new(Codec::Opus, head)).unwrap();
        let packets = crate::opus::tests::sine_packets(440.0, 2);
        for (pts, data) in [(0.0, &packets[0]), (3600.0, &packets[1])] {
            p.push(
                Kind::Audio,
                Sample {
                    pts,
                    duration: 0.02,
                    key: true,
                    data: data.clone().into(),
                },
            );
        }
        let started = Instant::now();
        while p.shared.lock().sound_next < 3600.0 && started.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let queued = p.shared.with_sound(|s| s.queued()).unwrap();
        assert!(queued <= 48_000 * 11 / 10, "{queued} frames queued");
        let inner = p.shared.lock();
        assert!(
            (inner.sound_next - 3600.02).abs() < 1e-6,
            "{}",
            inner.sound_next
        );
        assert!(inner.sound_base.unwrap() > 3598.0, "{:?}", inner.sound_base);
    }
}
