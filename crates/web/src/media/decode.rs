//! The decoders media sources play through in the engine the app starts:
//! `ircord_web_decode`'s [`Player`] (AV1, VP9, Opus and AAC on the
//! processor, sound out, picture and sound in step) behind
//! `ircord_web_media::mse`'s [`Decoders`] seam, which the source buffers
//! and [`mse::Feed`] drive.
//!
//! What a page is told it can play is what `ircord_web_decode::support`
//! promises: those codecs in the forms it names, up to 1080p at 30 frames,
//! in stereo.

use std::collections::HashMap;
use std::time::Duration;

use ircord_web_decode::support::{self, CHANNELS, FRAME_RATE, LONG_SIDE, SHORT_SIDE};
use ircord_web_decode::{Kind, Player, Sample, Sound, Track};
use ircord_web_media::mse::{self, CodecQuery, CodedFrame, Decoder, Decoders, TrackInfo};
use ircord_web_media::{Frame, Video};

/// The largest picture the player converts each decoded one to: the
/// in-message player's box at a pixel scale of two. A larger stream is
/// scaled down as it is converted, not after.
const PICTURE_BOX: (u32, u32) = (1280, 720);

/// `ircord_web_decode`'s decoders.
pub struct Engine {
    /// Sound to the system's output device; otherwise to none (tests).
    device: bool,
}

impl Engine {
    /// Sound to the system's output device.
    pub fn new() -> Self {
        Self { device: true }
    }

    /// Sound to no device: it is taken at a card's pace and dropped.
    pub fn silent() -> Self {
        Self { device: false }
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

fn codec(c: &mse::Codec) -> Option<ircord_web_decode::Codec> {
    use ircord_web_decode::Codec as D;
    match c {
        mse::Codec::Av1 => Some(D::Av1),
        mse::Codec::Vp9 => Some(D::Vp9),
        mse::Codec::Opus => Some(D::Opus),
        mse::Codec::Aac => Some(D::Aac),
        _ => None,
    }
}

impl Decoders for Engine {
    fn supports(&self, q: &CodecQuery) -> bool {
        let Some(c) = codec(&q.codec) else {
            return false;
        };
        // The form written (profile, level, depth, colours) as the decoders
        // take it; a bare name (`vp9`, `opus`, a container's `av01` with no
        // configuration) stands for the codec.
        let named = q.string.is_empty() || !q.string.contains('.');
        let form = named
            || support::codec(&q.string, true).or_else(|| support::codec(&q.string, false))
                == Some(c);
        let (w, h) = (q.width.unwrap_or(0.0), q.height.unwrap_or(0.0));
        let short = if q.width.is_some() && q.height.is_some() {
            w.min(h)
        } else {
            0.0
        };
        form && w.max(h) <= f64::from(LONG_SIDE)
            && short <= f64::from(SHORT_SIDE)
            && q.framerate.is_none_or(|f| f <= FRAME_RATE)
            && q.channels.is_none_or(|n| n <= f64::from(CHANNELS))
    }

    fn open(&self) -> Result<Box<dyn Decoder>, String> {
        let sound = if self.device {
            Sound::Device
        } else {
            Sound::Null
        };
        Ok(Box::new(Playing {
            player: Player::new(sound, PICTURE_BOX)?,
            kinds: HashMap::new(),
            playing: false,
        }))
    }
}

/// One media element's [`Player`].
struct Playing {
    player: Player,
    /// The kind of each track the feed numbered.
    kinds: HashMap<u64, Kind>,
    playing: bool,
}

impl Decoder for Playing {
    fn configure(&mut self, t: &TrackInfo) -> Result<(), String> {
        let Some(c) = codec(&t.codec) else {
            return Err(format!("{} is not decoded here", t.codec_string));
        };
        if t.encrypted {
            return Err("the track is encrypted".into());
        }
        let mut track = Track::new(c, t.config.clone());
        track.size = (t.width, t.height);
        track.sample_rate = t.sample_rate;
        track.channels = t.channels;
        let kind = self.player.add_track(track)?;
        self.kinds.insert(t.id, kind);
        Ok(())
    }

    fn push(&mut self, f: &CodedFrame) {
        if let Some(kind) = self.kinds.get(&f.track) {
            self.player.push(
                *kind,
                Sample {
                    pts: f.pts,
                    duration: f.duration,
                    key: f.key,
                    data: f.data.clone(),
                },
            );
        }
    }

    fn flush(&mut self, at: f64) {
        self.player.seek(Duration::from_secs_f64(at.max(0.0)));
    }

    fn end_of_stream(&mut self) {
        self.player.end_of_stream();
    }

    fn set_playing(&mut self, playing: bool) {
        if std::mem::replace(&mut self.playing, playing) == playing {
            return;
        }
        if playing {
            self.player.play();
        } else {
            self.player.pause();
        }
    }

    fn set_rate(&mut self, rate: f64) {
        // Only normal speed: the player keeps it otherwise.
        let _ = self.player.set_rate(rate);
    }

    fn set_volume(&mut self, volume: f64, muted: bool) {
        self.player.set_volume(volume as f32);
        self.player.set_muted(muted);
    }

    fn position(&mut self) -> f64 {
        self.player.position().as_secs_f64()
    }

    fn picture(&mut self, after: u64) -> Option<Frame> {
        self.player.frame(after)
    }

    fn error(&self) -> Option<String> {
        self.player.error()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(c: mse::Codec, s: &str) -> CodecQuery {
        CodecQuery::new(c, s)
    }

    #[test]
    fn it_promises_what_the_decoders_decode_in_time() {
        let e = Engine::silent();
        assert!(e.supports(&q(mse::Codec::Av1, "av01.0.08M.08")));
        assert!(e.supports(&q(mse::Codec::Vp9, "vp09.00.40.08")));
        assert!(e.supports(&q(mse::Codec::Vp9, "vp9")));
        assert!(e.supports(&q(mse::Codec::Opus, "opus")));
        assert!(e.supports(&q(mse::Codec::Aac, "mp4a.40.2")));
        // 10 bits, VP9 profile 2, past level 4, HE-AAC, H.264, Vorbis.
        assert!(!e.supports(&q(mse::Codec::Av1, "av01.0.08M.10")));
        assert!(!e.supports(&q(mse::Codec::Vp9, "vp09.02.40.10")));
        assert!(!e.supports(&q(mse::Codec::Av1, "av01.0.12M.08")));
        assert!(!e.supports(&q(mse::Codec::Aac, "mp4a.40.5")));
        assert!(!e.supports(&q(mse::Codec::H264, "avc1.4d401f")));
        assert!(!e.supports(&q(mse::Codec::Vorbis, "vorbis")));
        let mut big = q(mse::Codec::Vp9, "vp09.00.40.08");
        big.width = Some(2560.0);
        big.height = Some(1440.0);
        assert!(!e.supports(&big));
        let mut portrait = q(mse::Codec::Vp9, "vp09.00.40.08");
        portrait.width = Some(1080.0);
        portrait.height = Some(1920.0);
        assert!(e.supports(&portrait));
        let mut fast = q(mse::Codec::Av1, "av01.0.08M.08");
        fast.framerate = Some(60.0);
        assert!(!e.supports(&fast));
        let mut surround = q(mse::Codec::Opus, "opus");
        surround.channels = Some(6.0);
        assert!(!e.supports(&surround));
    }

    #[test]
    fn a_codec_it_does_not_decode_is_refused_at_its_configuration() {
        let mut d = Engine::silent().open().unwrap();
        let h264 = TrackInfo::new(1, mse::Kind::Video, mse::Codec::H264, "avc1.4d401f");
        assert!(d.configure(&h264).is_err());
        let vp9 = TrackInfo::new(2, mse::Kind::Video, mse::Codec::Vp9, "vp09.00.40.08");
        assert!(d.configure(&vp9).is_ok());
    }
}
