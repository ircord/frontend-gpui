//! Media Source Extensions without a JavaScript engine: what a page's
//! `MediaSource` and `SourceBuffer` do with the bytes it appends, after the
//! W3C specification (Media Source Extensions™, the "byte stream formats"
//! for ISO BMFF and WebM included).
//!
//! - [`codec`] reads a MIME type and its codecs, and says which a
//!   [`Decoders`] takes: `isTypeSupported` and `addSourceBuffer` answer
//!   from it, so the page is only ever offered what really decodes here.
//! - [`mp4`] and [`webm`] are the two byte stream formats: fragmented MP4
//!   and WebM, parsed as they arrive into initialization segments
//!   ([`InitSegment`]) and coded frames ([`CodedFrame`]).
//! - [`SourceBuffer`] holds a source buffer's track buffers and runs the
//!   specification's algorithms on them: the segment parser loop, the
//!   initialization segment received algorithm, coded frame processing
//!   (timestamp offset, append window, `sequence` mode, overlapping frames
//!   and their dependants), removal, eviction and the reset of the parser.
//! - [`Feed`] is the other side: it hands the frames around the playback
//!   position to the decode path, from a random access point, and starts
//!   over at a seek.
//! - [`decode`] is that decode path's interface. The software decoders and
//!   the audio output are another stream of work (ircord/issues#246, stream
//!   C2); until it lands, [`decode::Measure`] decodes nothing and only keeps
//!   time, for tests and measurements. The engine the app starts offers a
//!   `MediaSource` only with real decoders.
//!
//! The V8 bindings in `ircord-web` (`bindings/media_source.rs`,
//! `bindings/source_buffer.rs`) are the thin layer over this: the checks
//! and exceptions of each method, the `updating` flag, and the events.

pub mod buffer;
pub mod codec;
pub mod decode;
pub mod feed;
pub mod mp4;
pub mod webm;

use std::sync::Arc;

pub use buffer::{AppendError, AppendOutcome, MidSegment, Mode, SourceBuffer, TrackBuffer};
pub use codec::{Codec, Container, Mime};
pub use decode::{CodecQuery, Decoder, Decoders, Measure};
pub use feed::Feed;

/// What a track carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Audio,
    Video,
    Text,
}

/// One track of an initialization segment.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackInfo {
    /// The track's number in the container (`track_ID`, `TrackNumber`).
    pub id: u64,
    pub kind: Kind,
    pub codec: Codec,
    /// The codec as RFC 6381 names it (`avc1.4d401f`, `vp09.00.40.08`,
    /// `opus`…), from the container's own configuration.
    pub codec_string: String,
    /// The codec's configuration as the container carries it: `avcC`,
    /// `hvcC`, `vpcC` or `av1C` contents, the AAC `AudioSpecificConfig`,
    /// the Opus `OpusHead` (from `dOps`, or WebM's `CodecPrivate`), or a
    /// WebM track's `CodecPrivate`.
    pub config: Vec<u8>,
    /// Picture size, for video.
    pub width: u32,
    pub height: u32,
    /// Sample rate and channels, for audio.
    pub sample_rate: u32,
    pub channels: u16,
    /// Seconds of decoder delay the stream starts with (Opus pre-skip,
    /// WebM's `CodecDelay`): decoded, not heard.
    pub codec_delay: f64,
    /// ISO 639 language, when the container names one.
    pub language: String,
    /// Protected by a scheme this engine cannot decrypt.
    pub encrypted: bool,
}

impl TrackInfo {
    pub fn new(id: u64, kind: Kind, codec: Codec, codec_string: impl Into<String>) -> Self {
        Self {
            id,
            kind,
            codec,
            codec_string: codec_string.into(),
            config: Vec::new(),
            width: 0,
            height: 0,
            sample_rate: 0,
            channels: 0,
            codec_delay: 0.0,
            language: String::new(),
            encrypted: false,
        }
    }
}

/// An initialization segment: the tracks that follow, and the duration
/// the container states.
#[derive(Clone, Debug, PartialEq)]
pub struct InitSegment {
    /// `None` when the container does not say (fragmented files mostly
    /// do not); the media source's duration is then +Infinity.
    pub duration: Option<f64>,
    pub tracks: Vec<TrackInfo>,
}

/// One coded frame, with its times in seconds as the container gives
/// them (before `timestampOffset`).
#[derive(Clone, Debug, PartialEq)]
pub struct CodedFrame {
    pub track: u64,
    pub pts: f64,
    pub dts: f64,
    pub duration: f64,
    /// A random access point: decoding can start here.
    pub key: bool,
    pub data: Arc<[u8]>,
    /// The configuration the frame decodes with, set by the source buffer
    /// when it takes the frame in (a later initialization segment may
    /// change it for the frames after).
    pub info: Option<Arc<TrackInfo>>,
}

impl CodedFrame {
    pub fn end(&self) -> f64 {
        self.pts + self.duration
    }
}

/// What a byte stream parser found in the bytes given to it.
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    Init(InitSegment),
    Frames(Vec<CodedFrame>),
}

/// A byte stream format's parser, fed bytes as they are appended.
pub trait ByteStream {
    /// Read `bytes` after those given before: what they complete, in
    /// order. An error is the specification's "append error": the bytes
    /// do not follow the format.
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<Parsed>, String>;
    /// Whether a media segment has begun and not ended (the append state
    /// `PARSING_MEDIA_SEGMENT`).
    fn in_media_segment(&self) -> bool;
    /// Forget the bytes not yet used and any media segment begun: the
    /// next bytes start a new segment (the "reset parser state"
    /// algorithm). What the parser learnt from an initialization segment
    /// (timescales, track numbers) is kept. Complete frames it still held
    /// come back, to be processed.
    fn reset(&mut self) -> Vec<CodedFrame>;
    /// Bytes held that are not used yet.
    fn pending(&self) -> usize;
}

/// The parser for `container`.
pub fn parser(container: Container) -> Box<dyn ByteStream> {
    match container {
        Container::Mp4 => Box::new(mp4::Parser::default()),
        Container::WebM => Box::new(webm::Parser::default()),
    }
}

// Time ranges, in seconds: sorted and disjoint.

/// Add `r` to sorted, disjoint `ranges`, joining what touches or lies
/// closer than `gap`.
pub fn add_range(ranges: &mut Vec<(f64, f64)>, r: (f64, f64), gap: f64) {
    if r.0.is_nan() || r.1.is_nan() || r.1 <= r.0 {
        return;
    }
    let at = ranges.partition_point(|x| x.0 < r.0);
    ranges.insert(at, r);
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(ranges.len());
    for &(s, e) in ranges.iter() {
        match out.last_mut() {
            Some(last) if s <= last.1 + gap => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    *ranges = out;
}

/// Where `a` and `b` both are.
pub fn intersect(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let s = a[i].0.max(b[j].0);
        let e = a[i].1.min(b[j].1);
        if e > s {
            out.push((s, e));
        }
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// The intersection of several tracks' ranges, as `SourceBuffer.buffered`
/// and `HTMLMediaElement.buffered` make it: when the media source has
/// `ended`, each list's last range reaches the highest end of all.
pub fn intersect_all(lists: &[Vec<(f64, f64)>], ended: bool) -> Vec<(f64, f64)> {
    let highest = lists
        .iter()
        .filter_map(|l| l.last().map(|r| r.1))
        .fold(f64::NEG_INFINITY, f64::max);
    if lists.is_empty() || !highest.is_finite() {
        return Vec::new();
    }
    let mut out = vec![(0.0, highest)];
    for l in lists {
        let mut l = l.clone();
        if ended && let Some(last) = l.last_mut() {
            last.1 = highest;
        }
        out = intersect(&out, &l);
    }
    out
}

#[cfg(any(test, feature = "test-support"))]
pub mod testdata;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_join_split_and_intersect() {
        let mut r = Vec::new();
        add_range(&mut r, (5.0, 10.0), 0.0);
        add_range(&mut r, (0.0, 4.0), 0.0);
        add_range(&mut r, (10.0, 12.0), 0.0);
        assert_eq!(r, [(0.0, 4.0), (5.0, 12.0)]);
        add_range(&mut r, (4.0005, 5.0), 0.001);
        assert_eq!(r, [(0.0, 12.0)]);
        assert_eq!(
            intersect(&[(0.0, 4.0), (5.0, 6.0), (7.0, 12.0)], &[(3.0, 8.0)]),
            [(3.0, 4.0), (5.0, 6.0), (7.0, 8.0)]
        );
        let a = vec![(0.0, 4.0)];
        let v = vec![(0.0, 3.0), (3.5, 5.0)];
        assert_eq!(
            intersect_all(&[a.clone(), v.clone()], false),
            [(0.0, 3.0), (3.5, 4.0)]
        );
        assert_eq!(intersect_all(&[a, v], true), [(0.0, 3.0), (3.5, 5.0)]);
        assert!(intersect_all(&[Vec::new()], false).is_empty());
    }
}
