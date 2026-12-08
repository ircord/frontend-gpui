//! What a media source hands the decoder: the tracks of its source buffers
//! and their coded frames, as Media Source Extensions' coded frame
//! processing produces them.
//!
//! STUB(C1): the source buffers (`crates/web`, stream C1 of ircord/issues#246)
//! are being written at the same time as this crate. These two types are the
//! whole of what this crate assumes from them: a [`Track`] for each audio or
//! video track an initialization segment describes, and a [`Sample`] for each
//! coded frame of a media segment, given to [`crate::Player::push`] in decode
//! order. Times are seconds on the presentation timeline, after
//! `timestampOffset`, as the specification's track buffers hold them.
//!
//! The source buffers ask [`crate::Player::need`] and answer with
//! [`crate::Player::push`] on the thread that also seeks the player (the
//! media element's), so an answer never crosses a seek: a [`crate::Need`]
//! carries no generation. Feeding from another thread needs one added.

use std::sync::Arc;

/// The codecs this crate decodes (see [`crate::support`] for which forms of
/// them it says it takes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    /// AV1 in MP4 (`av01`) or WebM (`V_AV1`): one temporal unit per sample,
    /// with OBU sizes (the "low overhead" format both containers use).
    Av1,
    /// VP9 in WebM (`V_VP9`) or MP4 (`vp09`): one frame or superframe per
    /// sample.
    Vp9,
    /// Opus in WebM (`A_OPUS`) or MP4 (`Opus`): one packet per sample.
    Opus,
    /// AAC-LC in MP4 (`mp4a.40.2`): one raw access unit per sample, no ADTS
    /// header.
    Aac,
}

impl Codec {
    pub fn is_video(self) -> bool {
        matches!(self, Codec::Av1 | Codec::Vp9)
    }
}

/// One track of an initialization segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub codec: Codec,
    /// The codec's own setup, as the container carries it:
    /// - AV1: the `av1C` box's body or WebM `CodecPrivate` (optional: the
    ///   sequence header also comes with every key frame);
    /// - VP9: unused;
    /// - Opus: WebM's `CodecPrivate` (an `OpusHead`, starting with those
    ///   eight letters) or MP4's `dOps` box body;
    /// - AAC: the `AudioSpecificConfig` from the `esds` box.
    pub config: Vec<u8>,
    /// Video: the picture size the container gives, `(0, 0)` if it gives
    /// none. The decoded pictures' own size wins.
    pub size: (u32, u32),
    /// Audio: the sample rate and channel count the container gives, `0`
    /// for one it gives none. The codec's own setup wins.
    pub sample_rate: u32,
    pub channels: u16,
}

impl Track {
    pub fn new(codec: Codec, config: Vec<u8>) -> Self {
        Self {
            codec,
            config,
            size: (0, 0),
            sample_rate: 0,
            channels: 0,
        }
    }
}

/// One coded frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// Presentation time and duration, in seconds.
    pub pts: f64,
    pub duration: f64,
    /// A random access point: decoding may start here.
    pub key: bool,
    /// The coded bytes. Shared, so a source buffer can keep its copy for a
    /// later seek without copying.
    pub data: Arc<[u8]>,
}
