//! Voice rooms and the call in one, without the media itself.
//!
//! The rooms are server-wide and listed by [`crate::api`] (`voice_rooms`);
//! `voice.updated` on the socket ([`crate::store::topic::VOICE`]) says the
//! list changed. Joining reserves a place over HTTP and answers a credential
//! for the server's media connection, which a [`Connector`] opens: LiveKit in
//! `ircord-call`, a fake in tests. The app holds one [`Voice`] per session and
//! drives it with what the HTTP calls and the media connection report; every
//! rule about what may happen when lives here, as the web client's voice
//! store (`app/stores/voice.ts`) has them:
//!
//! - A call starts with the microphone closed, so joining never puts anyone
//!   on air. Deafening closes the microphone too.
//! - One call at a time; a full or unavailable room cannot be joined.
//! - A room that leaves the list ends its call.
//! - An answer that arrives after the call it was for has ended gives its
//!   reservation back instead of connecting.
//! - The microphone test (four seconds through the media server, played
//!   back) and a call exclude each other.
//!
//! [`Volumes`] are how loud each person plays for you, and [`room_settings`]
//! checks what a server owner enters for a room.

use std::collections::HashMap;
use std::sync::Arc;

use ircord_contract::{Credential, Room, RoomSettings};
use serde::{Deserialize, Serialize};

/// The section of the device's state that holds [`AudioSettings`].
pub const SECTION: &str = "voice";

/// The section of the device's state that holds each account's [`Volumes`].
pub const VOLUMES_SECTION: &str = "voice-volumes";

/// The bitrates a room may have, in kbps (the server accepts only these).
pub const BITRATES: [i64; 8] = [24, 32, 48, 64, 96, 128, 160, 192];

/// A new room's bitrate, and the server's own default.
pub const DEFAULT_BITRATE: i64 = 48;

/// The longest room name.
pub const ROOM_NAME_MAX: usize = 60;

/// The loudest a level (gain, a person's volume) may be, in percent.
pub const MAX_LEVEL: u16 = 200;

/// How long the microphone test records.
pub const TEST_SECONDS: u64 = 4;

/// What a server owner entered for a room, as the server takes it: the
/// name trimmed and the bitrate one of [`BITRATES`]. `None` when it cannot
/// be saved (an empty or too long name).
pub fn room_settings(name: &str, bitrate_kbps: i64) -> Option<RoomSettings> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > ROOM_NAME_MAX {
        return None;
    }
    let bitrate_kbps = if BITRATES.contains(&bitrate_kbps) {
        bitrate_kbps
    } else {
        DEFAULT_BITRATE
    };
    Some(RoomSettings {
        name: name.to_string(),
        bitrate_kbps,
    })
}

/// A room's bitrate as the room editor shows it: its own when the server
/// allows it, else the default.
pub fn editor_bitrate(room: Option<&Room>) -> i64 {
    room.map(|r| r.bitrate_kbps)
        .filter(|b| BITRATES.contains(b))
        .unwrap_or(DEFAULT_BITRATE)
}

/// Whether this account may create, edit and delete rooms: a server owner,
/// on a server that offers voice.
pub fn can_manage(voice_enabled: bool, owner: bool) -> bool {
    voice_enabled && owner
}

/// A level in percent, within `0..=MAX_LEVEL`.
pub fn level(value: i64) -> u16 {
    value.clamp(0, MAX_LEVEL as i64) as u16
}

/// How the microphone filters background noise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoiseSuppression {
    Off,
    /// WebRTC's own noise suppression.
    #[default]
    Standard,
    /// RNNoise, a neural network that also removes typing and other sudden
    /// sounds, after WebRTC's processing.
    Enhanced,
}

/// The sound devices and processing a call uses, kept on this device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AudioSettings {
    /// A microphone's ID from [`Devices`]; `None` is the system's default.
    pub microphone: Option<String>,
    /// A speaker's ID from [`Devices`]; `None` is the system's default.
    pub speaker: Option<String>,
    /// Remove the room's own voices, coming out of the speakers, from the
    /// microphone.
    pub echo_cancellation: bool,
    pub noise_suppression: NoiseSuppression,
    /// Keep your voice at a steady level.
    pub auto_gain: bool,
    /// How loud you sound to others, in percent (`0..=MAX_LEVEL`).
    #[serde(deserialize_with = "read_level")]
    pub gain: u16,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            microphone: None,
            speaker: None,
            echo_cancellation: true,
            noise_suppression: NoiseSuppression::Standard,
            auto_gain: true,
            gain: 100,
        }
    }
}

/// A stored level: any number, clamped; anything else is 100%.
fn read_level<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u16, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value.as_f64().map_or(100, |v| level(v.round() as i64)))
}

/// How loud each person plays for you, in percent, by account name (the
/// media server's identities change with every call). 100% is not stored;
/// the newest [`Volumes::KEPT`] are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volumes(Vec<(String, u16)>);

impl Volumes {
    pub const KEPT: usize = 200;

    /// `name`'s volume.
    pub fn get(&self, name: &str) -> u16 {
        self.0
            .iter()
            .find(|(n, _)| n == name)
            .map_or(100, |(_, v)| (*v).min(MAX_LEVEL))
    }

    /// Set `name`'s volume; the newest change is kept last.
    pub fn set(&mut self, name: &str, volume: i64) {
        let volume = level(volume);
        self.0.retain(|(n, _)| n != name);
        if volume != 100 {
            self.0.push((name.to_string(), volume));
        }
        if self.0.len() > Self::KEPT {
            let extra = self.0.len() - Self::KEPT;
            self.0.drain(..extra);
        }
    }

    /// Every volume other than 100%, by name.
    pub fn map(&self) -> HashMap<String, u16> {
        self.0
            .iter()
            .map(|(n, v)| (n.clone(), (*v).min(MAX_LEVEL)))
            .collect()
    }
}

/// Every account's [`Volumes`] on this device, by account ID.
pub type AccountVolumes = HashMap<String, Volumes>;

/// A microphone or speaker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// The sound devices the system offers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    pub microphones: Vec<Device>,
    pub speakers: Vec<Device>,
}

/// Someone in the call, as the media server reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Participant {
    /// The media server's ID for this connection.
    pub identity: String,
    /// The IRCord account name.
    pub name: String,
    /// Whether this is you.
    pub local: bool,
}

/// What the media connection reports.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaEvent {
    /// In the room, with these people (you included).
    Connected(Vec<Participant>),
    /// Someone came or went.
    Participants(Vec<Participant>),
    /// Who is speaking now, by identity.
    Speakers(Vec<String>),
    /// The microphone is now open (`true`) or closed.
    Microphone(bool),
    /// The microphone could not be opened or closed; it is closed.
    MicrophoneFailed,
    /// In the call, but no sound device could be opened: you neither hear
    /// nor are heard.
    AudioUnavailable,
    Reconnecting,
    Reconnected,
    /// How well your connection to the media server carries the call.
    Quality(Quality),
    /// Could not connect.
    Failed(String),
    /// The server or the network ended the call.
    Ended,
}

/// How well your connection carries the call, as the media server measures it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Excellent,
    Good,
    Poor,
    Lost,
}

/// Mono samples at `sample_rate`, the microphone test's recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub samples: Arc<Vec<i16>>,
    pub sample_rate: u32,
}

/// What the microphone test reports.
#[derive(Debug, Clone, PartialEq)]
pub enum TestEvent {
    /// Your voice reaches the media server: speak now.
    Recording,
    /// Done; [`Connector::play`] plays it back.
    Recorded(Recording),
    Failed,
}

/// Where [`TestEvent`]s go.
pub type TestEvents = tokio::sync::mpsc::UnboundedSender<TestEvent>;

/// What the microphone test needs: the credential of a private test
/// (`join?echo=true`), which carries a second token to listen with.
#[derive(Debug, Clone, PartialEq)]
pub struct TestRequest {
    pub url: String,
    pub token: String,
    pub playback_token: String,
    pub bitrate_kbps: i64,
    pub settings: AudioSettings,
}

/// A microphone test under way; dropping it cancels it.
pub trait Test: Send {
    fn cancel(&self);
}

/// Where [`MediaEvent`]s go.
pub type Events = tokio::sync::mpsc::UnboundedSender<MediaEvent>;

/// What opening the media connection needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Connect {
    /// The signalling address the server gave (`wss://host/voice`).
    pub url: String,
    pub token: String,
    /// The room's audio bitrate, for the microphone.
    pub bitrate_kbps: i64,
    pub settings: AudioSettings,
    /// How loud each person plays, by account name.
    pub volumes: HashMap<String, u16>,
}

/// The media layer.
pub trait Connector: Send + Sync {
    /// Start connecting. Events arrive on `events` until [`MediaEvent::Ended`]
    /// or [`MediaEvent::Failed`], or the call is left.
    fn connect(&self, request: Connect, events: Events) -> Box<dyn Call>;
    /// The microphones and speakers there are.
    fn devices(&self) -> Devices;
    /// Record [`TEST_SECONDS`] of the microphone through the media server.
    /// Events arrive on `events` until [`TestEvent::Recorded`] or
    /// [`TestEvent::Failed`].
    fn test(&self, request: TestRequest, events: TestEvents) -> Box<dyn Test>;
    /// Play `recording` on the speaker `settings` names.
    fn play(&self, recording: &Recording, settings: &AudioSettings);
}

/// A media connection, from [`Connector::connect`].
pub trait Call: Send {
    /// Open or close the microphone; answered with [`MediaEvent::Microphone`]
    /// or [`MediaEvent::MicrophoneFailed`].
    fn set_microphone(&self, on: bool);
    /// Stop or resume hearing the room.
    fn set_deafened(&self, deafened: bool);
    /// Use other devices or processing from now on.
    fn apply(&self, settings: &AudioSettings);
    /// Play each person at these volumes, by account name (100% for anyone
    /// not named).
    fn set_volumes(&self, volumes: &HashMap<String, u16>);
    /// Close the connection. Nothing more is reported.
    fn leave(&self);
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CallState {
    #[default]
    Idle,
    Joining,
    Connected,
    Reconnecting,
}

/// Why a room cannot be joined now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// The server cannot reach its media server for this room.
    Unavailable,
    Full,
    /// You are in another call.
    OtherCall,
    /// The microphone test is running.
    Testing,
}

/// Where the microphone test is.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum TestState {
    #[default]
    Idle,
    /// Asking the server and connecting.
    Connecting,
    /// Speak now.
    Recording,
}

/// Why the microphone test cannot start now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestBlock {
    /// You are in a call.
    InCall,
    /// No room the test could run in (it borrows an available room's media
    /// server, privately).
    NoRoom,
    /// A test is running.
    Running,
}

/// What went wrong with the microphone test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestError {
    /// The server refused, in its own words.
    Refused(String),
    Failed,
}

/// What went wrong, for the person to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceError {
    /// The server refused the join, in its own words.
    Join(String),
    ConnectFailed,
    /// The call ended without you leaving.
    ConnectionEnded,
    MicrophoneFailed,
    AudioUnavailable,
}

/// The call is over: close the media connection and give back the
/// reservation, if one was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hangup {
    pub credential: Option<String>,
}

/// What to do with the answer to a join.
#[derive(Debug, Clone, PartialEq)]
pub enum Joined {
    /// Open the media connection with this credential.
    Connect(Credential),
    /// The call this was for is over: give the reservation back.
    Release(String),
    /// The server refused; [`Voice::error`] says why.
    Refused,
}

/// Turning deafness on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deafen {
    pub deafened: bool,
    /// Close the microphone as well.
    pub close_microphone: bool,
}

/// The rooms and your call.
#[derive(Debug, Clone)]
pub struct Voice {
    pub rooms: Vec<Room>,
    pub state: CallState,
    /// The room you are joining or in.
    pub active: Option<Room>,
    pub muted: bool,
    pub deafened: bool,
    /// A microphone change is under way.
    pub changing_microphone: bool,
    /// The people in your call (you first), once connected.
    pub participants: Vec<Participant>,
    /// Who in your call is speaking, by identity.
    pub speakers: Vec<String>,
    /// Your connection's quality, once measured.
    pub quality: Option<Quality>,
    pub error: Option<VoiceError>,
    /// The microphone test.
    pub test: TestState,
    /// The last test's recording, to play again.
    pub recording: Option<Recording>,
    pub test_error: Option<TestError>,
    credential: Option<String>,
    /// Counts joins, so an answer for an earlier one is recognised.
    attempt: u64,
    /// The test's reservation, once the server answered.
    test_credential: Option<String>,
    /// A test reservation granted too late, to give back.
    late_test_credential: Option<String>,
    /// Counts tests, as `attempt` counts joins.
    test_attempt: u64,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            rooms: Vec::new(),
            state: CallState::Idle,
            active: None,
            muted: true,
            deafened: false,
            changing_microphone: false,
            participants: Vec::new(),
            speakers: Vec::new(),
            quality: None,
            error: None,
            test: TestState::Idle,
            recording: None,
            test_error: None,
            credential: None,
            attempt: 0,
            test_credential: None,
            late_test_credential: None,
            test_attempt: 0,
        }
    }
}

impl Voice {
    /// The current join, to hand back with its answers.
    pub fn attempt(&self) -> u64 {
        self.attempt
    }

    pub fn is_active(&self, room: &str) -> bool {
        self.active.as_ref().is_some_and(|r| r.id == room)
    }

    /// Why `room` cannot be joined now, if it cannot.
    pub fn block(&self, room: &Room) -> Option<Block> {
        if !room.available {
            Some(Block::Unavailable)
        } else if room.participants.len() as i64 >= room.capacity {
            Some(Block::Full)
        } else if self.state != CallState::Idle {
            Some(Block::OtherCall)
        } else if self.test != TestState::Idle {
            Some(Block::Testing)
        } else {
            None
        }
    }

    /// The room the microphone test runs in: the first available one.
    pub fn test_room(&self) -> Option<&Room> {
        self.rooms.iter().find(|r| r.available)
    }

    /// Why the microphone test cannot start now, if it cannot.
    pub fn test_block(&self) -> Option<TestBlock> {
        if self.test != TestState::Idle {
            Some(TestBlock::Running)
        } else if self.state != CallState::Idle {
            Some(TestBlock::InCall)
        } else if self.test_room().is_none() {
            Some(TestBlock::NoRoom)
        } else {
            None
        }
    }

    /// Start the microphone test: the attempt and the room to ask for, or
    /// `None` when it cannot start now. An earlier recording is dropped.
    pub fn start_test(&mut self) -> Option<(u64, Room)> {
        if self.test_block().is_some() {
            return None;
        }
        let room = self.test_room()?.clone();
        self.test_attempt += 1;
        self.test = TestState::Connecting;
        self.recording = None;
        self.test_error = None;
        self.test_credential = None;
        Some((self.test_attempt, room))
    }

    /// The server answered test `attempt`: `Some` credential to record
    /// with, or `None` (refused, or the test is over: give a late
    /// reservation back with [`Voice::test_release`]).
    pub fn test_joined(
        &mut self,
        attempt: u64,
        answer: Result<Credential, crate::api::ApiError>,
    ) -> Option<Credential> {
        let current = attempt == self.test_attempt && self.test == TestState::Connecting;
        match answer {
            Ok(credential) if current && credential.playback_token.is_some() => {
                self.test_credential = Some(credential.id.clone());
                Some(credential)
            }
            Ok(credential) => {
                if current {
                    // A server that answers no listening token cannot test.
                    self.end_test(Some(TestError::Failed));
                }
                self.late_test_credential = Some(credential.id);
                None
            }
            Err(e) if current => {
                self.end_test(Some(TestError::Refused(e.to_string())));
                None
            }
            Err(_) => None,
        }
    }

    /// The test of `attempt` reported `event`. `Some(credential)` when the
    /// test is over and its reservation should be given back.
    pub fn test_event(&mut self, attempt: u64, event: TestEvent) -> Option<Option<String>> {
        if attempt != self.test_attempt || self.test == TestState::Idle {
            return None;
        }
        match event {
            TestEvent::Recording => {
                self.test = TestState::Recording;
                None
            }
            TestEvent::Recorded(recording) => {
                let credential = self.end_test(None);
                self.recording = Some(recording);
                Some(credential)
            }
            TestEvent::Failed => Some(self.end_test(Some(TestError::Failed))),
        }
    }

    /// Stop the test. `Some(credential)` when one was running (its
    /// reservation, if any, to give back).
    pub fn cancel_test(&mut self) -> Option<Option<String>> {
        (self.test != TestState::Idle).then(|| self.end_test(None))
    }

    /// A reservation the server granted after its test was over, to give
    /// back. Taken once.
    pub fn test_release(&mut self) -> Option<String> {
        self.late_test_credential.take()
    }

    fn end_test(&mut self, error: Option<TestError>) -> Option<String> {
        self.test = TestState::Idle;
        self.test_error = error;
        self.test_credential.take()
    }

    /// A newer room list. Ends the call when its room is gone.
    pub fn set_rooms(&mut self, rooms: Vec<Room>) -> Option<Hangup> {
        self.rooms = rooms;
        let active = self.active.as_ref()?;
        match self.rooms.iter().find(|r| r.id == active.id) {
            Some(room) => {
                self.active = Some(room.clone());
                None
            }
            None => Some(self.end(Some(VoiceError::ConnectionEnded))),
        }
    }

    /// Start joining `room`: `Some(attempt)` to join with, or `None` when it
    /// cannot be joined now.
    pub fn join(&mut self, room: &Room) -> Option<u64> {
        if self.block(room).is_some() {
            return None;
        }
        self.reset();
        self.attempt += 1;
        self.state = CallState::Joining;
        self.active = Some(room.clone());
        Some(self.attempt)
    }

    /// The server answered join `attempt`.
    pub fn joined(
        &mut self,
        attempt: u64,
        answer: Result<Credential, crate::api::ApiError>,
    ) -> Joined {
        let current = attempt == self.attempt && self.state == CallState::Joining;
        match answer {
            Ok(credential) if current => {
                self.credential = Some(credential.id.clone());
                Joined::Connect(credential)
            }
            Ok(credential) => Joined::Release(credential.id),
            Err(_) if !current => Joined::Refused,
            Err(e) => {
                self.end(Some(VoiceError::Join(e.to_string())));
                Joined::Refused
            }
        }
    }

    /// The media connection of join `attempt` reported `event`. `Some` when
    /// that ends the call.
    pub fn media(&mut self, attempt: u64, event: MediaEvent) -> Option<Hangup> {
        if attempt != self.attempt || self.state == CallState::Idle {
            return None;
        }
        match event {
            MediaEvent::Connected(people) => {
                self.state = CallState::Connected;
                self.participants = ordered(people);
            }
            MediaEvent::Participants(people) => self.participants = ordered(people),
            MediaEvent::Speakers(speakers) => self.speakers = speakers,
            MediaEvent::Microphone(on) => {
                self.muted = !on;
                self.changing_microphone = false;
                if self.error == Some(VoiceError::MicrophoneFailed) {
                    self.error = None;
                }
            }
            MediaEvent::MicrophoneFailed => {
                self.muted = true;
                self.changing_microphone = false;
                self.error = Some(VoiceError::MicrophoneFailed);
            }
            MediaEvent::AudioUnavailable => self.error = Some(VoiceError::AudioUnavailable),
            MediaEvent::Reconnecting => self.state = CallState::Reconnecting,
            MediaEvent::Reconnected => self.state = CallState::Connected,
            MediaEvent::Quality(quality) => self.quality = Some(quality),
            MediaEvent::Failed(_) => return Some(self.end(Some(VoiceError::ConnectFailed))),
            MediaEvent::Ended => {
                let error = if self.state == CallState::Joining {
                    VoiceError::ConnectFailed
                } else {
                    VoiceError::ConnectionEnded
                };
                return Some(self.end(Some(error)));
            }
        }
        None
    }

    /// Leave the call. `None` when there is none.
    pub fn leave(&mut self) -> Option<Hangup> {
        (self.state != CallState::Idle).then(|| self.end(None))
    }

    /// Open the microphone if it is closed, or close it: `Some(open)` to ask
    /// the call for, or `None` when it cannot change now.
    pub fn toggle_mute(&mut self) -> Option<bool> {
        if self.state != CallState::Connected || self.deafened || self.changing_microphone {
            return None;
        }
        self.changing_microphone = true;
        Some(self.muted)
    }

    /// Deafen or undeafen; deafening closes an open microphone.
    pub fn toggle_deafen(&mut self) -> Option<Deafen> {
        if self.state != CallState::Connected || self.changing_microphone {
            return None;
        }
        self.deafened = !self.deafened;
        let close_microphone = self.deafened && !self.muted;
        if close_microphone {
            self.changing_microphone = true;
        }
        Some(Deafen {
            deafened: self.deafened,
            close_microphone,
        })
    }

    /// Whether `identity` is speaking.
    pub fn speaking(&self, identity: &str) -> bool {
        self.speakers.iter().any(|s| s == identity)
    }

    fn end(&mut self, error: Option<VoiceError>) -> Hangup {
        let hangup = Hangup {
            credential: self.credential.take(),
        };
        self.reset();
        self.error = error;
        hangup
    }

    /// Forget the call; the rooms and the microphone test stay.
    fn reset(&mut self) {
        *self = Voice {
            rooms: std::mem::take(&mut self.rooms),
            attempt: self.attempt,
            test: std::mem::take(&mut self.test),
            recording: self.recording.take(),
            test_error: self.test_error.take(),
            test_credential: self.test_credential.take(),
            late_test_credential: self.late_test_credential.take(),
            test_attempt: self.test_attempt,
            ..Voice::default()
        };
    }
}

/// You first, then everyone else by name.
fn ordered(mut people: Vec<Participant>) -> Vec<Participant> {
    people.sort_by(|a, b| {
        b.local
            .cmp(&a.local)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.identity.cmp(&b.identity))
    });
    people
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ApiError;

    fn room(id: &str, people: &[&str]) -> Room {
        Room {
            id: id.into(),
            name: format!("Room {id}"),
            bitrate_kbps: 48,
            participants: people.iter().map(|p| p.to_string()).collect(),
            capacity: 2,
            available: true,
        }
    }

    fn credential(id: &str) -> Credential {
        Credential {
            id: id.into(),
            url: "wss://chat.example/voice".into(),
            token: "jwt".into(),
            ..Default::default()
        }
    }

    fn person(identity: &str, name: &str, local: bool) -> Participant {
        Participant {
            identity: identity.into(),
            name: name.into(),
            local,
        }
    }

    /// In room `r1`, connected, with Bob.
    fn connected() -> (Voice, u64) {
        let mut v = Voice::default();
        v.set_rooms(vec![room("r1", &[]), room("r2", &[])]);
        let attempt = v.join(&room("r1", &[])).unwrap();
        assert_eq!(
            v.joined(attempt, Ok(credential("c1"))),
            Joined::Connect(credential("c1"))
        );
        v.media(
            attempt,
            MediaEvent::Connected(vec![person("b", "bob", false), person("m", "me", true)]),
        );
        (v, attempt)
    }

    #[test]
    fn a_call_starts_silent_and_lists_you_first() {
        let (v, _) = connected();
        assert_eq!(v.state, CallState::Connected);
        assert!(v.muted, "joining never opens the microphone");
        assert_eq!(v.participants[0].name, "me");
        assert_eq!(v.participants[1].name, "bob");
    }

    #[test]
    fn full_unavailable_and_second_rooms_cannot_be_joined() {
        let v = Voice::default();
        assert_eq!(v.block(&room("r1", &["a", "b"])), Some(Block::Full));
        let mut down = room("r1", &[]);
        down.available = false;
        assert_eq!(v.block(&down), Some(Block::Unavailable));
        let (mut v, _) = connected();
        assert_eq!(v.block(&room("r2", &[])), Some(Block::OtherCall));
        assert_eq!(v.join(&room("r2", &[])), None);
        assert!(v.is_active("r1"));
    }

    #[test]
    fn a_refused_join_says_why_and_returns_to_idle() {
        let mut v = Voice::default();
        let attempt = v.join(&room("r1", &[])).unwrap();
        let refused = v.joined(
            attempt,
            Err(ApiError::Http {
                status: 409,
                detail: "This voice channel is full.".into(),
            }),
        );
        assert_eq!(refused, Joined::Refused);
        assert_eq!(v.state, CallState::Idle);
        assert!(v.active.is_none());
        assert_eq!(
            v.error,
            Some(VoiceError::Join("This voice channel is full.".into()))
        );
    }

    #[test]
    fn an_answer_after_leaving_gives_the_reservation_back() {
        let mut v = Voice::default();
        let attempt = v.join(&room("r1", &[])).unwrap();
        assert_eq!(v.leave(), Some(Hangup { credential: None }));
        assert_eq!(
            v.joined(attempt, Ok(credential("late"))),
            Joined::Release("late".into())
        );
        assert_eq!(v.state, CallState::Idle);
        // Media events of the old attempt are ignored too.
        assert_eq!(v.media(attempt, MediaEvent::Ended), None);
        assert_eq!(v.error, None);
    }

    #[test]
    fn leaving_hands_back_the_credential() {
        let (mut v, _) = connected();
        assert_eq!(
            v.leave(),
            Some(Hangup {
                credential: Some("c1".into())
            })
        );
        assert_eq!(v.state, CallState::Idle);
        assert!(v.participants.is_empty());
        assert_eq!(v.rooms.len(), 2, "the room list stays");
        assert_eq!(v.leave(), None);
    }

    #[test]
    fn mute_waits_for_the_microphone() {
        let (mut v, attempt) = connected();
        assert_eq!(v.toggle_mute(), Some(true));
        assert_eq!(v.toggle_mute(), None, "one change at a time");
        v.media(attempt, MediaEvent::Microphone(true));
        assert!(!v.muted);
        assert_eq!(v.toggle_mute(), Some(false));
        v.media(attempt, MediaEvent::MicrophoneFailed);
        assert!(v.muted);
        assert_eq!(v.error, Some(VoiceError::MicrophoneFailed));
        assert_eq!(v.toggle_mute(), Some(true));
        v.media(attempt, MediaEvent::Microphone(true));
        assert_eq!(v.error, None);
    }

    #[test]
    fn deafening_closes_the_microphone_and_blocks_unmuting() {
        let (mut v, attempt) = connected();
        v.toggle_mute();
        v.media(attempt, MediaEvent::Microphone(true));
        assert_eq!(
            v.toggle_deafen(),
            Some(Deafen {
                deafened: true,
                close_microphone: true
            })
        );
        v.media(attempt, MediaEvent::Microphone(false));
        assert!(v.muted);
        assert_eq!(v.toggle_mute(), None, "a deafened call stays muted");
        assert_eq!(
            v.toggle_deafen(),
            Some(Deafen {
                deafened: false,
                close_microphone: false
            })
        );
        assert_eq!(v.toggle_mute(), Some(true));
    }

    #[test]
    fn the_connection_ending_ends_the_call() {
        let (mut v, attempt) = connected();
        v.media(attempt, MediaEvent::Reconnecting);
        assert_eq!(v.state, CallState::Reconnecting);
        assert_eq!(v.toggle_mute(), None);
        v.media(attempt, MediaEvent::Reconnected);
        assert_eq!(v.state, CallState::Connected);
        assert_eq!(v.quality, None, "not measured yet");
        v.media(attempt, MediaEvent::Quality(Quality::Poor));
        assert_eq!(v.quality, Some(Quality::Poor));
        assert_eq!(
            v.media(attempt, MediaEvent::Ended),
            Some(Hangup {
                credential: Some("c1".into())
            })
        );
        assert_eq!(v.error, Some(VoiceError::ConnectionEnded));
        assert_eq!(v.state, CallState::Idle);
    }

    #[test]
    fn failing_to_connect_says_so() {
        let mut v = Voice::default();
        let attempt = v.join(&room("r1", &[])).unwrap();
        v.joined(attempt, Ok(credential("c1")));
        let hangup = v.media(attempt, MediaEvent::Failed("refused".into()));
        assert_eq!(hangup.unwrap().credential.as_deref(), Some("c1"));
        assert_eq!(v.error, Some(VoiceError::ConnectFailed));
    }

    #[test]
    fn a_deleted_room_ends_its_call_and_a_renamed_one_follows() {
        let (mut v, _) = connected();
        let mut renamed = room("r1", &["me"]);
        renamed.name = "Lounge".into();
        assert_eq!(v.set_rooms(vec![renamed]), None);
        assert_eq!(v.active.as_ref().unwrap().name, "Lounge");
        let hangup = v.set_rooms(vec![room("r2", &[])]);
        assert_eq!(hangup.unwrap().credential.as_deref(), Some("c1"));
        assert_eq!(v.error, Some(VoiceError::ConnectionEnded));
    }

    #[test]
    fn audio_settings_default_to_processing_on_and_read_partial_files() {
        let s = AudioSettings::default();
        assert!(s.echo_cancellation && s.auto_gain);
        assert_eq!(s.noise_suppression, NoiseSuppression::Standard);
        assert_eq!(s.gain, 100);
        let read: AudioSettings =
            serde_json::from_value(serde_json::json!({"microphone": "usb-1"})).unwrap();
        assert_eq!(read.microphone.as_deref(), Some("usb-1"));
        assert!(read.echo_cancellation);
        let read: AudioSettings = serde_json::from_value(
            serde_json::json!({"noiseSuppression": "enhanced", "gain": 250.4}),
        )
        .unwrap();
        assert_eq!(read.noise_suppression, NoiseSuppression::Enhanced);
        assert_eq!(read.gain, MAX_LEVEL, "a stored level is clamped");
        let read: AudioSettings =
            serde_json::from_value(serde_json::json!({"gain": "loud"})).unwrap();
        assert_eq!(read.gain, 100);
    }

    #[test]
    fn volumes_keep_only_changes_and_the_newest() {
        let mut v = Volumes::default();
        assert_eq!(v.get("ann"), 100);
        v.set("ann", 150);
        v.set("bob", 999);
        v.set("cid", -4);
        assert_eq!((v.get("ann"), v.get("bob"), v.get("cid")), (150, 200, 0));
        v.set("ann", 100);
        assert_eq!(v.get("ann"), 100);
        assert!(!v.map().contains_key("ann"), "100% is not stored");
        for i in 0..Volumes::KEPT + 5 {
            v.set(&format!("p{i}"), 50);
        }
        assert_eq!(v.map().len(), Volumes::KEPT);
        assert_eq!(v.get("bob"), 100, "the oldest are dropped");
        assert_eq!(v.get(&format!("p{}", Volumes::KEPT + 4)), 50);
        let stored = serde_json::to_value(&v).unwrap();
        assert_eq!(serde_json::from_value::<Volumes>(stored).unwrap(), v);
    }

    #[test]
    fn room_settings_are_checked_as_the_server_takes_them() {
        assert_eq!(
            room_settings("  Lounge ", 96),
            Some(RoomSettings {
                name: "Lounge".into(),
                bitrate_kbps: 96
            })
        );
        assert_eq!(room_settings("   ", 48), None);
        assert_eq!(room_settings(&"x".repeat(ROOM_NAME_MAX + 1), 48), None);
        assert!(room_settings(&"é".repeat(ROOM_NAME_MAX), 48).is_some());
        assert_eq!(room_settings("Lounge", 100).unwrap().bitrate_kbps, 48);
        assert_eq!(*BITRATES.last().unwrap(), 192);
        let mut odd = room("r1", &[]);
        odd.bitrate_kbps = 50;
        assert_eq!(editor_bitrate(Some(&odd)), DEFAULT_BITRATE);
        odd.bitrate_kbps = 192;
        assert_eq!(editor_bitrate(Some(&odd)), 192);
        assert_eq!(editor_bitrate(None), DEFAULT_BITRATE);
    }

    #[test]
    fn only_owners_on_a_voice_server_manage_rooms() {
        assert!(can_manage(true, true));
        assert!(!can_manage(true, false));
        assert!(!can_manage(false, true));
    }

    fn test_credential(id: &str) -> Credential {
        Credential {
            playback_token: Some("listen".into()),
            ..credential(id)
        }
    }

    fn recording() -> Recording {
        Recording {
            samples: Arc::new(vec![1, 2, 3]),
            sample_rate: 48_000,
        }
    }

    #[test]
    fn the_microphone_test_records_in_the_first_available_room() {
        let mut v = Voice::default();
        assert_eq!(v.test_block(), Some(TestBlock::NoRoom));
        let mut down = room("r0", &[]);
        down.available = false;
        v.set_rooms(vec![down, room("r1", &["a", "b"])]);
        let (attempt, room) = v.start_test().unwrap();
        assert_eq!(room.id, "r1", "a full room still hosts the private test");
        assert_eq!(v.test, TestState::Connecting);
        assert_eq!(v.start_test(), None, "one test at a time");
        assert_eq!(v.block(&self::room("r1", &[])), Some(Block::Testing));
        assert!(v.test_joined(attempt, Ok(test_credential("t1"))).is_some());
        assert_eq!(v.test_event(attempt, TestEvent::Recording), None);
        assert_eq!(v.test, TestState::Recording);
        assert_eq!(
            v.test_event(attempt, TestEvent::Recorded(recording())),
            Some(Some("t1".into()))
        );
        assert_eq!(v.test, TestState::Idle);
        assert_eq!(v.recording, Some(recording()));
        // A new test drops the old recording.
        v.start_test().unwrap();
        assert_eq!(v.recording, None);
    }

    #[test]
    fn a_call_and_the_test_exclude_each_other() {
        let (mut v, _) = connected();
        assert_eq!(v.test_block(), Some(TestBlock::InCall));
        assert_eq!(v.start_test(), None);
        v.leave();
        assert_eq!(v.test_block(), None);
    }

    #[test]
    fn a_refused_or_cancelled_test_gives_its_place_back() {
        let mut v = Voice::default();
        v.set_rooms(vec![room("r1", &[])]);
        let (attempt, _) = v.start_test().unwrap();
        assert_eq!(
            v.test_joined(
                attempt,
                Err(ApiError::Http {
                    status: 409,
                    detail: "Too many microphone tests are running. Try again.".into(),
                })
            ),
            None
        );
        assert_eq!(
            v.test_error,
            Some(TestError::Refused(
                "Too many microphone tests are running. Try again.".into()
            ))
        );
        assert_eq!(v.test, TestState::Idle);

        // Cancelled while asking: the late answer's place goes back.
        let (attempt, _) = v.start_test().unwrap();
        assert_eq!(v.test_error, None);
        assert_eq!(v.cancel_test(), Some(None));
        assert_eq!(v.test_joined(attempt, Ok(test_credential("late"))), None);
        assert_eq!(v.test_release(), Some("late".into()));
        assert_eq!(v.test_release(), None);
        assert_eq!(v.test_event(attempt, TestEvent::Failed), None);

        // Cancelled while recording: its own place goes back.
        let (attempt, _) = v.start_test().unwrap();
        v.test_joined(attempt, Ok(test_credential("t2")));
        assert_eq!(v.cancel_test(), Some(Some("t2".into())));
        assert_eq!(v.cancel_test(), None);

        // A test that fails says so and gives its place back.
        let (attempt, _) = v.start_test().unwrap();
        v.test_joined(attempt, Ok(test_credential("t3")));
        assert_eq!(
            v.test_event(attempt, TestEvent::Failed),
            Some(Some("t3".into()))
        );
        assert_eq!(v.test_error, Some(TestError::Failed));

        // A server that gives no listening token cannot test.
        let (attempt, _) = v.start_test().unwrap();
        assert_eq!(v.test_joined(attempt, Ok(credential("t4"))), None);
        assert_eq!(v.test_error, Some(TestError::Failed));
        assert_eq!(v.test_release(), Some("t4".into()));
    }

    #[test]
    fn levels_are_clamped() {
        assert_eq!(level(-1), 0);
        assert_eq!(level(150), 150);
        assert_eq!(level(10_000), MAX_LEVEL);
    }
}
