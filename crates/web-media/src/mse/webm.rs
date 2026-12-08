//! The WebM byte stream format for Media Source Extensions.
//!
//! An initialization segment is the EBML header, the start of a `Segment`
//! and what precedes the first `Cluster`: `Info` (timecode scale,
//! duration) and `Tracks` (codec, its private data, picture size, sample
//! rate). A media segment is one `Cluster`: its `Timecode` and its
//! `SimpleBlock`s and `BlockGroup`s, laced or not. `SeekHead`, `Cues`,
//! `Tags` and the like are skipped.
//!
//! The `Segment` and a `Cluster` may have an unknown size (live streams):
//! a cluster then ends at the first element that cannot be one of its
//! children ([`CLUSTER_CHILDREN`]), a top-level one of any kind. A block
//! says its duration only in a `BlockGroup`; otherwise it comes from the
//! track's `DefaultDuration`, from an Opus packet's own header, or from
//! the time of the track's next block, which the frame waits for (at the
//! end of a cluster, the longest duration the track has had).

use std::collections::HashMap;
use std::sync::Arc;

use super::codec::av1_string;
use super::{ByteStream, Codec, CodedFrame, InitSegment, Kind, Parsed, TrackInfo};

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const CLUSTER: u32 = 0x1F43_B675;
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const CUES: u32 = 0x1C53_BB6B;
const TAGS: u32 = 0x1254_C367;
const SEEK_HEAD: u32 = 0x114D_9B74;
/// Top-level elements: one ends any cluster.
const LEVEL_1: [u32; 8] = [EBML, SEGMENT, CLUSTER, INFO, TRACKS, CUES, TAGS, SEEK_HEAD];
/// What a cluster holds: Timecode, SilentTracks, Position, PrevSize,
/// SimpleBlock, BlockGroup, EncryptedBlock, and the elements allowed
/// anywhere (Void, CRC-32). Anything else ends a cluster of unknown size.
const CLUSTER_CHILDREN: [u32; 9] = [0xE7, 0x5854, 0xA7, 0xAB, 0xA3, 0xA0, 0xAF, 0xEC, 0xBF];

const MAX_ELEMENT: u64 = 256 << 20;

#[derive(Default, PartialEq, Eq, Clone, Copy, Debug)]
enum Level {
    /// Before the EBML header.
    #[default]
    Top,
    /// Inside a `Segment`.
    Segment,
    /// Inside a `Cluster`.
    Cluster,
}

struct Track {
    kind: Kind,
    codec: Codec,
    /// Seconds, when the track states it.
    default_duration: Option<f64>,
    /// The longest duration seen, for a last block that has none.
    longest: f64,
}

#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
    pos: u64,
    level: Level,
    /// Where the `Segment` ends, when its size is known.
    segment_end: Option<u64>,
    /// Where the current `Cluster` ends, when its size is known.
    cluster_end: Option<u64>,
    cluster_time: Option<i64>,
    /// Nanoseconds per timecode tick.
    scale: Option<u64>,
    duration: Option<f64>,
    tracks: HashMap<u64, Track>,
    /// Per track, a frame that waits for the next one's time to know its
    /// duration.
    held: Vec<CodedFrame>,
}

/// An EBML variable-length integer at `b[at]`: its value with the length
/// marker kept (for IDs) or taken off (for sizes), and its length. `None`
/// when cut off; `Err` when malformed.
fn vint(b: &[u8], at: usize, keep_marker: bool) -> Result<Option<(u64, usize)>, String> {
    let Some(&first) = b.get(at) else {
        return Ok(None);
    };
    if first == 0 {
        return Err("an EBML number longer than eight bytes".into());
    }
    let len = first.leading_zeros() as usize + 1;
    let Some(bytes) = b.get(at..at + len) else {
        return Ok(None);
    };
    let mut v = if keep_marker {
        u64::from(first)
    } else {
        u64::from(first) & ((1 << (8 - len)) - 1)
    };
    for x in &bytes[1..] {
        v = (v << 8) | u64::from(*x);
    }
    Ok(Some((v, len)))
}

/// An element header: ID, size (`None`: unknown), header length.
fn header(b: &[u8], at: usize) -> Result<Option<(u32, Option<u64>, usize)>, String> {
    let Some((id, a)) = vint(b, at, true)? else {
        return Ok(None);
    };
    if a > 4 {
        return Err("an EBML ID longer than four bytes".into());
    }
    let Some((size, s)) = vint(b, at + a, false)? else {
        return Ok(None);
    };
    let unknown = size == (1u64 << (7 * s)) - 1;
    Ok(Some((id as u32, (!unknown).then_some(size), a + s)))
}

/// The children of a master element: ID and contents.
fn children(data: &[u8]) -> Result<Vec<(u32, &[u8])>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (id, size, h) = header(data, at)?.ok_or("an element header is cut off")?;
        let size = size.ok_or("an element of unknown size inside another")? as usize;
        let body = data
            .get(at + h..at + h + size)
            .ok_or("an element does not fit in its parent")?;
        out.push((id, body));
        at += h + size;
    }
    Ok(out)
}

fn uint(d: &[u8]) -> u64 {
    d.iter().take(8).fold(0, |v, x| (v << 8) | u64::from(*x))
}

fn float(d: &[u8]) -> Option<f64> {
    match d.len() {
        4 => Some(f64::from(f32::from_be_bytes(d.try_into().ok()?))),
        8 => Some(f64::from_be_bytes(d.try_into().ok()?)),
        _ => None,
    }
}

fn get<'a>(els: &[(u32, &'a [u8])], id: u32) -> Option<&'a [u8]> {
    els.iter().find(|(i, _)| *i == id).map(|(_, d)| *d)
}

/// How long an Opus packet plays (RFC 6716, section 3.1).
pub fn opus_duration(packet: &[u8]) -> Option<f64> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame = match config {
        0..=11 => [0.010, 0.020, 0.040, 0.060][usize::from(config % 4)],
        12..=15 => [0.010, 0.020][usize::from(config % 2)],
        _ => [0.0025, 0.005, 0.010, 0.020][usize::from(config % 4)],
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => packet.get(1)? & 0x3f,
    };
    Some(frame * f64::from(count))
}

impl Parser {
    fn scale(&self) -> f64 {
        self.scale.unwrap_or(1_000_000) as f64 / 1e9
    }

    fn info(&mut self, d: &[u8]) -> Result<(), String> {
        let els = children(d)?;
        if let Some(s) = get(&els, 0x2A_D7B1) {
            let s = uint(s);
            if s == 0 {
                return Err("a timecode scale of 0".into());
            }
            self.scale = Some(s);
        }
        self.duration = get(&els, 0x4489)
            .and_then(float)
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d * self.scale());
        Ok(())
    }

    fn tracks(&mut self, d: &[u8]) -> Result<InitSegment, String> {
        let mut tracks = Vec::new();
        self.tracks.clear();
        for (id, entry) in children(d)? {
            if id != 0xAE {
                continue;
            }
            let els = children(entry)?;
            let number = get(&els, 0xD7)
                .map(uint)
                .ok_or("a track without a number")?;
            let kind = match get(&els, 0x83).map(uint) {
                Some(1) => Kind::Video,
                Some(2) => Kind::Audio,
                Some(0x11) => Kind::Text,
                _ => continue,
            };
            let codec_id = get(&els, 0x86)
                .map(|c| {
                    String::from_utf8_lossy(c)
                        .trim_end_matches('\0')
                        .to_string()
                })
                .unwrap_or_default();
            let private = get(&els, 0x63A2).unwrap_or(&[]).to_vec();
            let (codec, string) = match codec_id.as_str() {
                "V_VP8" => (Codec::Vp8, "vp8".to_string()),
                "V_VP9" => (Codec::Vp9, vp9_string(&private)),
                "V_AV1" => (Codec::Av1, av1_string(&private)),
                "A_OPUS" => (Codec::Opus, "opus".into()),
                "A_VORBIS" => (Codec::Vorbis, "vorbis".into()),
                "V_MPEG4/ISO/AVC" => (Codec::H264, "avc1".into()),
                "A_AAC" => (Codec::Aac, "mp4a.40.2".into()),
                other => (Codec::Other(other.into()), other.to_string()),
            };
            let mut info = TrackInfo::new(number, kind, codec.clone(), string);
            info.config = private;
            info.language = get(&els, 0x22_B59D)
                .or_else(|| get(&els, 0x22_B59C))
                .map(|l| {
                    String::from_utf8_lossy(l)
                        .trim_end_matches('\0')
                        .to_string()
                })
                .unwrap_or_else(|| "eng".into());
            info.encrypted = get(&els, 0x6D80).is_some();
            if let Some(v) = get(&els, 0xE0) {
                let v = children(v)?;
                info.width = get(&v, 0xB0).map_or(0, uint) as u32;
                info.height = get(&v, 0xBA).map_or(0, uint) as u32;
            }
            if let Some(a) = get(&els, 0xE1) {
                let a = children(a)?;
                info.sample_rate = get(&a, 0xB5).and_then(float).unwrap_or(8000.0) as u32;
                info.channels = get(&a, 0x9F).map_or(1, uint) as u16;
            }
            if let Some(delay) = get(&els, 0x56AA) {
                info.codec_delay = uint(delay) as f64 / 1e9;
            } else if codec == Codec::Opus && info.config.len() >= 12 {
                let pre = u16::from_le_bytes([info.config[10], info.config[11]]);
                info.codec_delay = f64::from(pre) / 48_000.0;
            }
            let default_duration = get(&els, 0x23_E383)
                .map(uint)
                .filter(|d| *d > 0)
                .map(|d| d as f64 / 1e9);
            self.tracks.insert(
                number,
                Track {
                    kind,
                    codec,
                    default_duration,
                    longest: 0.0,
                },
            );
            tracks.push(info);
        }
        Ok(InitSegment {
            duration: self.duration,
            tracks,
        })
    }

    /// The frames of one block. `duration` is the `BlockDuration` of a
    /// `BlockGroup`; `simple` says which kind of block it is.
    fn block(
        &mut self,
        b: &[u8],
        simple: bool,
        duration: Option<u64>,
        referenced: bool,
        out: &mut Vec<CodedFrame>,
    ) -> Result<(), String> {
        let (number, n) = vint(b, 0, false)?.ok_or("a block is cut off")?;
        if b.len() < n + 3 {
            return Err("a block is cut off".into());
        }
        let Some(track) = self.tracks.get(&number) else {
            return Err(format!(
                "a block of track {number}, which the initialization segment has not"
            ));
        };
        let (kind, opus, default_duration) = (
            track.kind,
            track.codec == Codec::Opus,
            track.default_duration,
        );
        let cluster = self
            .cluster_time
            .ok_or("a block before its cluster's timecode")?;
        let relative = i64::from(i16::from_be_bytes([b[n], b[n + 1]]));
        let flags = b[n + 2];
        let scale = self.scale();
        let time = (cluster + relative) as f64 * scale;
        let key = match kind {
            Kind::Video if simple => flags & 0x80 != 0,
            Kind::Video => !referenced,
            _ => true,
        };
        let frames = lace(&b[n + 3..], (flags >> 1) & 3)?;
        let count = frames.len();
        let block_duration = duration.map(|d| d as f64 * scale);
        let mut at = time;
        for f in frames {
            let own = if opus { opus_duration(f) } else { None };
            let d = own
                .or(default_duration)
                .or(block_duration.map(|d| d / count as f64));
            let frame = CodedFrame {
                track: number,
                pts: at,
                dts: at,
                duration: d.unwrap_or(f64::NAN),
                key,
                data: Arc::from(f),
                info: None,
            };
            at += d.unwrap_or(0.0);
            self.take(frame, out);
        }
        Ok(())
    }

    /// Let `frame` out once its duration is known; a held frame of its
    /// track goes first, timed up to this one.
    fn take(&mut self, frame: CodedFrame, out: &mut Vec<CodedFrame>) {
        if let Some(i) = self.held.iter().position(|h| h.track == frame.track) {
            let mut h = self.held.remove(i);
            let gap = frame.pts - h.pts;
            h.duration = if gap > 0.0 {
                gap
            } else {
                self.estimate(h.track)
            };
            self.release(h, out);
        }
        if frame.duration.is_nan() {
            self.held.push(frame);
        } else {
            self.release(frame, out);
        }
    }

    fn release(&mut self, frame: CodedFrame, out: &mut Vec<CodedFrame>) {
        if let Some(t) = self.tracks.get_mut(&frame.track) {
            t.longest = t.longest.max(frame.duration);
        }
        out.push(frame);
    }

    fn estimate(&self, track: u64) -> f64 {
        match self.tracks.get(&track) {
            Some(t) if t.longest > 0.0 => t.longest,
            Some(t) if t.kind == Kind::Video => 1.0 / 30.0,
            _ => 0.02,
        }
    }

    /// The end of a cluster: held frames go out with an estimate.
    fn end_cluster(&mut self, out: &mut Vec<CodedFrame>) {
        for mut h in std::mem::take(&mut self.held) {
            h.duration = self.estimate(h.track);
            self.release(h, out);
        }
        self.level = Level::Segment;
        self.cluster_end = None;
        self.cluster_time = None;
    }

    fn group(&mut self, d: &[u8], out: &mut Vec<CodedFrame>) -> Result<(), String> {
        let els = children(d)?;
        let block = get(&els, 0xA1).ok_or("a block group without a block")?;
        let duration = get(&els, 0x9B).map(uint);
        let referenced = get(&els, 0xFB).is_some();
        self.block(block, false, duration, referenced, out)
    }
}

/// `vp09.PP.LL.DD` from a VP9 track's `CodecPrivate` features, or `vp9`.
fn vp9_string(private: &[u8]) -> String {
    let (mut profile, mut level, mut depth) = (None, None, None);
    let mut at = 0;
    while at + 2 <= private.len() {
        let (id, len) = (private[at], usize::from(private[at + 1]));
        let Some(v) = private.get(at + 2..at + 2 + len) else {
            break;
        };
        let v = v.first().copied();
        match id {
            1 => profile = v,
            2 => level = v,
            3 => depth = v,
            _ => {}
        }
        at += 2 + len;
    }
    match (profile, level, depth) {
        (Some(p), Some(l), Some(d)) => format!("vp09.{p:02}.{l:02}.{d:02}"),
        _ => "vp9".into(),
    }
}

/// The frames of a block's payload under its lacing (none, Xiph, fixed
/// size, EBML).
fn lace(d: &[u8], lacing: u8) -> Result<Vec<&[u8]>, String> {
    if lacing == 0 {
        return Ok(vec![d]);
    }
    let bad = || "a laced block this engine cannot read".to_string();
    let count = usize::from(*d.first().ok_or_else(bad)?) + 1;
    let mut at = 1;
    let mut sizes = Vec::with_capacity(count);
    match lacing {
        1 => {
            for _ in 0..count - 1 {
                let mut size = 0usize;
                loop {
                    let b = *d.get(at).ok_or_else(bad)?;
                    at += 1;
                    size += usize::from(b);
                    if b != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        3 => {
            let (first, n) = vint(d, at, false)?.ok_or_else(bad)?;
            at += n;
            sizes.push(first as usize);
            for _ in 1..count - 1 {
                let (raw, n) = vint(d, at, false)?.ok_or_else(bad)?;
                at += n;
                // A signed difference from the size before.
                let bias = (1i64 << (7 * n - 1)) - 1;
                let size = *sizes.last().expect("one size") as i64 + raw as i64 - bias;
                sizes.push(usize::try_from(size).map_err(|_| bad())?);
            }
        }
        _ => {
            let total = d.len() - at;
            if !total.is_multiple_of(count) {
                return Err(bad());
            }
            sizes = vec![total / count; count - 1];
        }
    }
    let used: usize = sizes.iter().sum();
    let last = (d.len() - at).checked_sub(used).ok_or_else(bad)?;
    sizes.push(last);
    let mut out = Vec::with_capacity(count);
    for s in sizes {
        out.push(d.get(at..at + s).ok_or_else(bad)?);
        at += s;
    }
    Ok(out)
}

impl ByteStream for Parser {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<Parsed>, String> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut frames = Vec::new();
        let mut used = 0usize;
        let result = loop {
            let here = self.pos + used as u64;
            if self.level == Level::Cluster && self.cluster_end.is_some_and(|e| here >= e) {
                self.end_cluster(&mut frames);
                continue;
            }
            if self.level != Level::Top && self.segment_end.is_some_and(|e| here >= e) {
                self.end_cluster(&mut frames);
                self.level = Level::Top;
                self.segment_end = None;
                continue;
            }
            let rest = &self.buf[used..];
            let (id, size, h) = match header(rest, 0) {
                Ok(Some(x)) => x,
                Ok(None) => break Ok(()),
                Err(e) => break Err(e),
            };
            if size.is_some_and(|s| s > MAX_ELEMENT) {
                break Err(format!("an element of {} bytes", size.unwrap_or(0)));
            }
            // A cluster of unknown size ends at the first element that is
            // not its child.
            let ends = LEVEL_1.contains(&id)
                || (self.cluster_end.is_none() && !CLUSTER_CHILDREN.contains(&id));
            if self.level == Level::Cluster && ends {
                self.end_cluster(&mut frames);
                continue;
            }
            // Containers that are entered, not read whole.
            let enter = matches!(
                (self.level, id),
                (Level::Top | Level::Segment, SEGMENT) | (Level::Segment, CLUSTER)
            );
            if enter {
                if id == CLUSTER && self.tracks.is_empty() {
                    break Err("a cluster before any initialization segment".into());
                }
                used += h;
                let end = size.map(|s| here + h as u64 + s);
                if id == SEGMENT {
                    self.level = Level::Segment;
                    self.segment_end = end;
                } else {
                    if !frames.is_empty() {
                        out.push(Parsed::Frames(std::mem::take(&mut frames)));
                    }
                    self.level = Level::Cluster;
                    self.cluster_end = end;
                    self.cluster_time = None;
                }
                continue;
            }
            let Some(size) = size else {
                break Err(format!("the element {id:x} has an unknown size"));
            };
            let total = h + size as usize;
            if rest.len() < total {
                break Ok(());
            }
            let body = rest[h..total].to_vec();
            used += total;
            let step = match (self.level, id) {
                (_, EBML) => children(&body).and_then(|els| {
                    let doc = get(&els, 0x4282).map(|d| {
                        String::from_utf8_lossy(d)
                            .trim_end_matches('\0')
                            .to_string()
                    });
                    match doc.as_deref() {
                        Some("webm" | "matroska") | None => {
                            self.level = Level::Top;
                            Ok(())
                        }
                        Some(other) => Err(format!("a document of type {other}, not WebM")),
                    }
                }),
                (Level::Top, _) => Err(format!("the element {id:x} before the EBML header")),
                (Level::Segment, INFO) => self.info(&body),
                (Level::Segment, TRACKS) => match self.tracks(&body) {
                    Ok(init) => {
                        if !frames.is_empty() {
                            out.push(Parsed::Frames(std::mem::take(&mut frames)));
                        }
                        out.push(Parsed::Init(init));
                        Ok(())
                    }
                    Err(e) => Err(e),
                },
                (Level::Cluster, 0xE7) => {
                    self.cluster_time = Some(uint(&body) as i64);
                    Ok(())
                }
                (Level::Cluster, 0xA3) => self.block(&body, true, None, false, &mut frames),
                (Level::Cluster, 0xA0) => self.group(&body, &mut frames),
                // SeekHead, Cues, Tags, Chapters, Attachments, Void,
                // CRC-32, Position, PrevSize…
                _ => Ok(()),
            };
            if let Err(e) = step {
                break Err(e);
            }
        };
        self.buf.drain(..used);
        self.pos += used as u64;
        if !frames.is_empty() {
            out.push(Parsed::Frames(frames));
        }
        result.map(|()| out)
    }

    fn in_media_segment(&self) -> bool {
        self.level == Level::Cluster
    }

    fn reset(&mut self) -> Vec<CodedFrame> {
        let mut out = Vec::new();
        if self.level == Level::Cluster {
            self.end_cluster(&mut out);
        }
        self.pos += self.buf.len() as u64;
        self.buf.clear();
        out
    }

    fn pending(&self) -> usize {
        self.buf.len()
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdata::webm::{self as w, B};
    use super::*;

    fn frames(parsed: &[Parsed]) -> Vec<CodedFrame> {
        parsed
            .iter()
            .flat_map(|p| match p {
                Parsed::Frames(f) => f.clone(),
                Parsed::Init(_) => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn the_header_gives_tracks_and_duration() {
        let out = Parser::default()
            .push(&w::header(&[w::vp9(1), w::opus(2)], Some(12.5), true))
            .unwrap();
        let [Parsed::Init(init)] = out.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!(init.duration, Some(12.5));
        let v = &init.tracks[0];
        assert_eq!((v.id, v.kind, &v.codec), (1, Kind::Video, &Codec::Vp9));
        assert_eq!(v.codec_string, "vp09.00.40.08");
        assert_eq!((v.width, v.height), (1920, 1080));
        let a = &init.tracks[1];
        assert_eq!(
            (a.kind, &a.codec, a.sample_rate, a.channels),
            (Kind::Audio, &Codec::Opus, 48_000, 2)
        );
        assert!((a.codec_delay - 0.0065).abs() < 1e-12);
    }

    #[test]
    fn a_cluster_of_unknown_size_ends_at_any_element_not_its_own() {
        // Chapters, Attachments, and a level-1 ID this parser has no name
        // for: each ends the cluster before it.
        for next in [0x1043_A770u32, 0x1941_A469, 0x1A2B_3C4D] {
            let stream = [
                w::header(&[w::vp9(1)], None, false),
                w::cluster(
                    0,
                    &[B::simple(1, 0, true, 30), B::simple(1, 33, false, 30)],
                    false,
                ),
                // Void and CRC-32 may sit inside a cluster.
                w::el(0xEC, &[0; 4]),
                w::el(0xBF, &[0; 4]),
                w::el(next, &[0; 4]),
            ]
            .concat();
            let mut p = Parser::default();
            let f = frames(&p.push(&stream).unwrap());
            assert!(!p.in_media_segment(), "{next:x} did not end the cluster");
            // Its last frame is out, with the longest duration so far.
            assert_eq!(f.len(), 2, "{next:x}");
            assert!((f[1].duration - 0.033).abs() < 1e-9);
        }
    }

    #[test]
    fn a_block_shown_before_the_last_gets_the_longest_duration() {
        // Shown out of decode order (0, 50, 20, 70 ms): the block at 50
        // cannot take its duration from the next one.
        let stream = [
            w::header(&[w::vp9(1)], None, false),
            w::cluster(
                0,
                &[
                    B::simple(1, 0, true, 30),
                    B::simple(1, 50, false, 30),
                    B::simple(1, 20, false, 30),
                    B::simple(1, 70, false, 30),
                ],
                true,
            ),
        ]
        .concat();
        let mut p = Parser::default();
        let f = frames(&p.push(&stream).unwrap());
        assert_eq!(f.len(), 4);
        assert!((f[1].duration - 0.05).abs() < 1e-9, "{}", f[1].duration);
        assert!((f[2].duration - 0.05).abs() < 1e-9);
    }

    #[test]
    fn clusters_give_timed_frames_in_any_split() {
        let stream = [
            w::header(&[w::vp9(1), w::opus(2)], None, false),
            w::cluster(
                1000,
                &[
                    B::simple(1, 0, true, 300),
                    B::simple(2, 0, true, 40),
                    B::simple(1, 33, false, 90),
                    B::simple(1, 67, false, 80),
                ],
                true,
            ),
            w::cluster(1100, &[B::simple(1, 0, true, 300)], false),
        ]
        .concat();
        let run = |step: usize| {
            let mut p = Parser::default();
            let mut out = Vec::new();
            for c in stream.chunks(step) {
                out.extend(frames(&p.push(c).unwrap()));
            }
            // The last cluster's last frame waits for what follows.
            out.extend(p.reset());
            out
        };
        let f = run(stream.len());
        for step in [1, 5, 64] {
            assert_eq!(run(step), f, "in chunks of {step}");
        }
        let video: Vec<_> = f.iter().filter(|f| f.track == 1).collect();
        assert_eq!(video.len(), 4);
        assert_eq!((video[0].pts, video[0].key), (1.0, true));
        // From the next block's time.
        assert!((video[0].duration - 0.033).abs() < 1e-9);
        assert!((video[1].duration - 0.034).abs() < 1e-9);
        // The last block of a cluster: the longest so far.
        assert!((video[2].duration - 0.034).abs() < 1e-9);
        assert!(!video[1].key);
        assert!((video[3].pts - 1.1).abs() < 1e-9);
        let audio: Vec<_> = f.iter().filter(|f| f.track == 2).collect();
        // A 20 ms Opus packet.
        assert!((audio[0].duration - 0.020).abs() < 1e-12);
    }

    #[test]
    fn block_groups_and_lacing() {
        let stream = [
            w::header(&[w::opus(2), w::vp9(1)], None, true),
            w::cluster(
                0,
                &[
                    B::group(1, 0, Some(40), false, 100),
                    B::group(1, 40, Some(40), true, 10),
                    B::xiph(2, 0, &[30, 300, 2]),
                ],
                true,
            ),
        ]
        .concat();
        let f = frames(&Parser::default().push(&stream).unwrap());
        let video: Vec<_> = f.iter().filter(|f| f.track == 1).collect();
        assert_eq!((video[0].duration, video[0].key), (0.04, true));
        assert!(!video[1].key);
        let audio: Vec<_> = f.iter().filter(|f| f.track == 2).collect();
        assert_eq!(
            audio.iter().map(|f| f.data.len()).collect::<Vec<_>>(),
            [30, 300, 2]
        );
        assert!((audio[2].pts - 0.04).abs() < 1e-12);
    }

    #[test]
    fn lacing_kinds() {
        let d = [2u8, 3, 255, 1, 1, 2, 3, 4];
        assert!(lace(&d, 1).is_err());
        let xiph = [1u8, 2, 9, 9, 8];
        assert_eq!(lace(&xiph, 1).unwrap(), [&[9u8, 9][..], &[8][..]]);
        let fixed = [1u8, 1, 2, 3, 4];
        assert_eq!(lace(&fixed, 2).unwrap(), [&[1u8, 2][..], &[3, 4][..]]);
        // EBML: first size 2, then +1 (biased by 63 in one byte: 0x80|64).
        let ebml = [2u8, 0x82, 0x80 | 64, 1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(
            lace(&ebml, 3).unwrap(),
            [&[1u8, 2][..], &[3, 4, 5][..], &[6, 7, 8][..]]
        );
    }

    #[test]
    fn opus_packets_say_how_long_they_are() {
        assert_eq!(opus_duration(&[0xFC]), Some(0.020));
        assert_eq!(opus_duration(&[0x08 | 1]), Some(0.040));
        assert_eq!(opus_duration(&[0x03, 3]), Some(0.030));
    }

    #[test]
    fn a_cluster_in_progress_and_errors() {
        let mut p = Parser::default();
        p.push(&w::header(&[w::vp9(1)], None, true)).unwrap();
        let c = w::cluster(0, &[B::simple(1, 0, true, 100)], true);
        p.push(&c[..12]).unwrap();
        assert!(p.in_media_segment());
        assert!(p.reset().is_empty());
        assert!(!p.in_media_segment());
        assert_eq!(frames(&p.push(&c).unwrap()).len(), 1);
        // A block of an unknown track.
        assert!(
            p.push(&w::cluster(0, &[B::simple(9, 0, true, 1)], true))
                .is_err()
        );
        // A cluster first.
        assert!(Parser::default().push(&w::cluster(0, &[], true)).is_err());
    }
}
