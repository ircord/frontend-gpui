//! The decode path a media source plays through.
//!
//! STUB(C2): ircord/issues#246 builds the real one in a parallel stream
//! (C2: software decoding of AV1, VP9, H.264, Opus and AAC, sound output,
//! picture and sound in step, capped honestly at 1080p30). This is the
//! smallest interface the media source side needs from it, and what it
//! assumes:
//!
//! - [`Decoders::supports`] is the honest answer to "does this decode
//!   here?" for one codec and the picture or sound the page asks about.
//!   `MediaSource.isTypeSupported`, `addSourceBuffer`, `changeType` and
//!   each initialization segment are checked against it.
//! - A [`Decoder`] plays one media element. It is told each track's
//!   configuration before that track's frames, and again when an
//!   initialization segment changes it (a new size or codec mid-stream);
//!   it gets frames in decode order per track, each track starting at a
//!   random access point; it owns the clock ([`Decoder::position`]),
//!   which runs while playing and stops where the frames pushed end.
//! - [`Decoder::flush`] starts over at a position (a seek, or frames
//!   already pushed that the page replaced): what was pushed is dropped
//!   and the next frames come from a random access point at or before it.
//!
//! [`Measure`] implements it without decoding anything: it keeps the
//! clock against the frames pushed. Tests and the attestation measurement
//! (`crates/web/tests/player_boot.rs`) use it; the engine the app starts
//! never does, so a page there is never offered a codec nothing decodes.

use std::collections::HashMap;
use std::time::Instant;

use super::{Codec, CodedFrame, Kind, TrackInfo};
use crate::Frame;

/// What a page asks about one codec.
#[derive(Clone, Debug, PartialEq)]
pub struct CodecQuery {
    pub codec: Codec,
    /// As written (`vp09.02.10.10`, `avc1.64002a`…): profile and depth
    /// are in it.
    pub string: String,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub framerate: Option<f64>,
    pub bitrate: Option<f64>,
    pub channels: Option<f64>,
}

impl CodecQuery {
    pub fn new(codec: Codec, string: impl Into<String>) -> Self {
        Self {
            codec,
            string: string.into(),
            width: None,
            height: None,
            framerate: None,
            bitrate: None,
            channels: None,
        }
    }
}

/// The decoders this engine has.
pub trait Decoders {
    /// Whether `query` decodes here.
    fn supports(&self, query: &CodecQuery) -> bool;
    /// A decoder for one media element.
    fn open(&self) -> Result<Box<dyn Decoder>, String>;
}

/// One media element's decoding and output.
pub trait Decoder {
    /// Frames of `track.id` follow with this configuration.
    fn configure(&mut self, track: &TrackInfo) -> Result<(), String>;
    /// The next frame of its track, in decode order.
    fn push(&mut self, frame: &CodedFrame);
    /// Drop everything pushed; play on from `at`. Frames before `at` that
    /// are pushed after are decoded for what follows, not shown or heard.
    /// Each track keeps its configuration.
    fn flush(&mut self, at: f64);
    /// No frames follow those pushed: play them all out.
    fn end_of_stream(&mut self);
    fn set_playing(&mut self, playing: bool);
    fn set_rate(&mut self, rate: f64);
    fn set_volume(&mut self, volume: f64, muted: bool);
    /// The playback position in seconds.
    fn position(&mut self) -> f64;
    /// The newest picture, if newer than `after` (a [`Frame::serial`]).
    fn picture(&mut self, after: u64) -> Option<Frame>;
    /// Why decoding failed, once it has: the media element's decode
    /// error.
    fn error(&self) -> Option<String>;
}

/// Decoders that decode nothing: for tests and measurements, never for a
/// page someone watches. They say yes to the codecs given.
#[derive(Clone, Debug)]
pub struct Measure {
    pub codecs: Vec<Codec>,
    /// The largest picture and frame rate they say yes to.
    pub max: (f64, f64, f64),
}

impl Default for Measure {
    /// The codecs and limits of the software decode path planned in C2.
    fn default() -> Self {
        Self {
            codecs: vec![Codec::H264, Codec::Vp9, Codec::Av1, Codec::Aac, Codec::Opus],
            max: (1920.0, 1080.0, 30.0),
        }
    }
}

impl Decoders for Measure {
    fn supports(&self, q: &CodecQuery) -> bool {
        let (w, h, fps) = self.max;
        self.codecs.contains(&q.codec)
            && q.width.is_none_or(|v| v <= w)
            && q.height.is_none_or(|v| v <= h)
            && q.framerate.is_none_or(|v| v <= fps)
    }

    fn open(&self) -> Result<Box<dyn Decoder>, String> {
        Ok(Box::new(Clock::default()))
    }
}

/// [`Measure`]'s decoder: a clock that runs while playing, as far as
/// every configured track has frames.
pub struct Clock {
    tracks: HashMap<u64, Kind>,
    /// Where each track's pushed frames end, in presentation time.
    pushed: HashMap<u64, f64>,
    ended: bool,
    playing: bool,
    rate: f64,
    at: f64,
    since: Option<Instant>,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            tracks: HashMap::new(),
            pushed: HashMap::new(),
            ended: false,
            playing: false,
            rate: 1.0,
            at: 0.0,
            since: None,
        }
    }
}

impl Clock {
    fn limit(&self) -> f64 {
        if self.ended {
            return f64::INFINITY;
        }
        self.tracks
            .keys()
            .map(|t| self.pushed.get(t).copied().unwrap_or(self.at))
            .fold(f64::INFINITY, f64::min)
    }

    fn advance(&mut self) {
        let now = Instant::now();
        if let Some(since) = self.since.replace(now)
            && self.playing
        {
            let to = self.at + now.duration_since(since).as_secs_f64() * self.rate;
            self.at = to.min(self.limit()).max(self.at);
        }
    }
}

impl Decoder for Clock {
    fn configure(&mut self, track: &TrackInfo) -> Result<(), String> {
        self.tracks.insert(track.id, track.kind);
        Ok(())
    }

    fn push(&mut self, frame: &CodedFrame) {
        let end = self.pushed.entry(frame.track).or_insert(f64::NEG_INFINITY);
        *end = end.max(frame.end());
        self.ended = false;
    }

    fn flush(&mut self, at: f64) {
        self.advance();
        self.pushed.clear();
        self.ended = false;
        self.at = at;
    }

    fn end_of_stream(&mut self) {
        self.advance();
        self.ended = true;
    }

    fn set_playing(&mut self, playing: bool) {
        self.advance();
        self.playing = playing;
    }

    fn set_rate(&mut self, rate: f64) {
        self.advance();
        self.rate = rate;
    }

    fn set_volume(&mut self, _volume: f64, _muted: bool) {}

    fn position(&mut self) -> f64 {
        self.advance();
        self.at
    }

    fn picture(&mut self, _after: u64) -> Option<Frame> {
        None
    }

    fn error(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn measure_answers_for_its_codecs_and_limits() {
        let m = Measure::default();
        let mut q = CodecQuery::new(Codec::Vp9, "vp09.00.40.08");
        assert!(m.supports(&q));
        q.width = Some(3840.0);
        assert!(!m.supports(&q));
        assert!(!m.supports(&CodecQuery::new(Codec::Vorbis, "vorbis")));
    }

    #[test]
    fn the_clock_stops_where_the_frames_end() {
        let mut c = Clock::default();
        c.configure(&TrackInfo::new(1, Kind::Video, Codec::Vp9, "vp9"))
            .unwrap();
        let frame = |pts: f64| CodedFrame {
            track: 1,
            pts,
            dts: pts,
            duration: 0.01,
            key: true,
            data: Arc::from(&[][..]),
            info: None,
        };
        c.push(&frame(0.0));
        c.set_playing(true);
        std::thread::sleep(std::time::Duration::from_millis(40));
        assert!((c.position() - 0.01).abs() < 1e-9);
        c.end_of_stream();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(c.position() > 0.02);
        c.flush(5.0);
        assert_eq!(c.position(), 5.0);
    }

    #[test]
    fn the_clock_runs_at_the_rate() {
        let mut c = Clock::default();
        c.configure(&TrackInfo::new(1, Kind::Video, Codec::Vp9, "vp9"))
            .unwrap();
        c.push(&CodedFrame {
            track: 1,
            pts: 0.0,
            dts: 0.0,
            duration: 60.0,
            key: true,
            data: Arc::from(&[][..]),
            info: None,
        });
        c.set_rate(2.0);
        let start = Instant::now();
        c.set_playing(true);
        std::thread::sleep(std::time::Duration::from_millis(30));
        let elapsed = start.elapsed().as_secs_f64();
        let at = c.position();
        assert!(at >= 1.9 * elapsed, "{at} after {elapsed} s at rate 2");
    }
}
