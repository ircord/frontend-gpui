//! The ISO BMFF byte stream format for Media Source Extensions:
//! fragmented MP4.
//!
//! An initialization segment is a `moov` (after an optional `ftyp`): its
//! tracks, their codec configuration from the sample description, their
//! timescales and the fragment defaults of `mvex`. A media segment is a
//! `moof` and the `mdat` after it (an optional `styp` before): every
//! `traf` gives its track's samples, timed from `tfdt` (or from where the
//! track's last fragment ended), sized and placed by `trun` with the
//! defaults of `tfhd` and `trex`. Other top-level boxes (`sidx`, `emsg`,
//! `prft`, `free`…) are skipped.
//!
//! An `mdat` is read when it has arrived whole; until then its bytes wait.
//! An edit list's first edit moves the track's times back by its
//! `media_time`, as browsers do for the encoder delay of audio.

use std::collections::HashMap;
use std::sync::Arc;

use super::codec::{aac_string, av1_string, avc_string, vp9_string};
use super::{ByteStream, Codec, CodedFrame, InitSegment, Kind, Parsed, TrackInfo};

/// No box this big is taken: a corrupt length would wait forever.
const MAX_BOX: u64 = 512 << 20;

#[derive(Clone, Copy, Default)]
struct Defaults {
    duration: u32,
    size: u32,
    flags: u32,
}

struct Track {
    kind: Kind,
    timescale: u32,
    defaults: Defaults,
    /// Where the track's last fragment ended, in its timescale.
    next_dts: Option<i64>,
    /// The first edit's `media_time`, taken off every time.
    edit: i64,
}

struct Sample {
    track: u32,
    offset: u64,
    size: u32,
    dts: i64,
    cto: i64,
    duration: u32,
    key: bool,
}

#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
    /// Where `buf[0]` is in the stream.
    pos: u64,
    tracks: HashMap<u32, Track>,
    /// A `moof` read, its `mdat` not yet.
    moof: Option<Vec<Sample>>,
    /// A media segment began (its `styp` or `moof`) and has not ended.
    in_segment: bool,
}

fn be(b: &[u8], at: usize, n: usize) -> Result<u64, String> {
    let s = b
        .get(at..at + n)
        .ok_or_else(|| "a box is shorter than its contents".to_string())?;
    Ok(s.iter().fold(0u64, |v, x| (v << 8) | u64::from(*x)))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    be(b, at, 4).map(|v| v as u32)
}

/// A box: its type and contents.
type Child<'a> = ([u8; 4], &'a [u8]);

/// The boxes in `data`.
fn children(data: &[u8]) -> Result<Vec<Child<'_>>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (size, header) = match be(data, at, 4)? {
            1 => (be(data, at + 8, 8)?, 16),
            0 => ((data.len() - at) as u64, 8),
            n => (n, 8),
        };
        let ty: [u8; 4] = data
            .get(at + 4..at + 8)
            .ok_or("a box header is cut off")?
            .try_into()
            .map_err(|_| "a box header is cut off")?;
        if size < header as u64 || at as u64 + size > data.len() as u64 {
            return Err(format!(
                "the box {} does not fit in its parent",
                String::from_utf8_lossy(&ty)
            ));
        }
        out.push((ty, &data[at + header..at + size as usize]));
        at += size as usize;
    }
    Ok(out)
}

fn child<'a>(boxes: &[([u8; 4], &'a [u8])], ty: &[u8; 4]) -> Option<&'a [u8]> {
    boxes.iter().find(|(t, _)| t == ty).map(|(_, d)| *d)
}

fn need<'a>(boxes: &[([u8; 4], &'a [u8])], ty: &[u8; 4]) -> Result<&'a [u8], String> {
    child(boxes, ty).ok_or_else(|| format!("no {} box", String::from_utf8_lossy(ty)))
}

/// A full box's version and the rest.
fn full(data: &[u8]) -> Result<(u8, u32, &[u8]), String> {
    if data.len() < 4 {
        return Err("a full box without its version".into());
    }
    Ok((data[0], u32_at(data, 0)? & 0xff_ffff, &data[4..]))
}

impl Parser {
    fn init(&mut self, moov: &[u8]) -> Result<InitSegment, String> {
        let boxes = children(moov)?;
        let (v, _, mvhd) = full(need(&boxes, b"mvhd")?)?;
        let (timescale, duration) = if v == 1 {
            (u32_at(mvhd, 16)?, be(mvhd, 20, 8)?)
        } else {
            (u32_at(mvhd, 8)?, be(mvhd, 12, 4)?)
        };
        let unknown = |d: u64| d == 0 || d == u64::MAX || d == u64::from(u32::MAX);
        let mut duration =
            (!unknown(duration) && timescale > 0).then(|| duration as f64 / f64::from(timescale));
        let mut defaults = HashMap::new();
        if let Some(mvex) = child(&boxes, b"mvex") {
            let mvex = children(mvex)?;
            for (ty, d) in &mvex {
                match ty {
                    b"trex" => {
                        let (_, _, d) = full(d)?;
                        defaults.insert(
                            u32_at(d, 0)?,
                            Defaults {
                                duration: u32_at(d, 8)?,
                                size: u32_at(d, 12)?,
                                flags: u32_at(d, 16)?,
                            },
                        );
                    }
                    b"mehd" if duration.is_none() && timescale > 0 => {
                        let (v, _, d) = full(d)?;
                        let f = if v == 1 { be(d, 0, 8)? } else { be(d, 0, 4)? };
                        if !unknown(f) {
                            duration = Some(f as f64 / f64::from(timescale));
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut tracks = Vec::new();
        self.tracks.clear();
        for (ty, trak) in &boxes {
            if ty != b"trak" {
                continue;
            }
            let Some((info, track)) = self.trak(trak, &defaults)? else {
                continue;
            };
            self.tracks.insert(info.id as u32, track);
            tracks.push(info);
        }
        Ok(InitSegment { duration, tracks })
    }

    /// One track; `None` for a kind no source buffer plays (hint and
    /// metadata tracks).
    fn trak(
        &self,
        trak: &[u8],
        defaults: &HashMap<u32, Defaults>,
    ) -> Result<Option<(TrackInfo, Track)>, String> {
        let boxes = children(trak)?;
        let (v, _, tkhd) = full(need(&boxes, b"tkhd")?)?;
        let id = if v == 1 {
            u32_at(tkhd, 16)?
        } else {
            u32_at(tkhd, 8)?
        };
        let mdia = children(need(&boxes, b"mdia")?)?;
        let (v, _, mdhd) = full(need(&mdia, b"mdhd")?)?;
        let (timescale, lang_at) = if v == 1 {
            (u32_at(mdhd, 16)?, 28)
        } else {
            (u32_at(mdhd, 8)?, 16)
        };
        if timescale == 0 {
            return Err(format!("track {id} has no timescale"));
        }
        let lang = be(mdhd, lang_at, 2).unwrap_or(0) as u16;
        let language: String = if lang == 0 {
            String::new()
        } else {
            [10, 5, 0]
                .iter()
                .map(|s| char::from((((lang >> s) & 0x1f) as u8) + 0x60))
                .collect()
        };
        let (_, _, hdlr) = full(need(&mdia, b"hdlr")?)?;
        let kind = match hdlr.get(4..8) {
            Some(b"vide") => Kind::Video,
            Some(b"soun") => Kind::Audio,
            Some(b"text" | b"subt" | b"sbtl") => Kind::Text,
            _ => return Ok(None),
        };
        let minf = children(need(&mdia, b"minf")?)?;
        let stbl = children(need(&minf, b"stbl")?)?;
        let (_, _, stsd) = full(need(&stbl, b"stsd")?)?;
        let entries = children(stsd.get(4..).ok_or("stsd without entries")?)?;
        let (fourcc, entry) = entries
            .first()
            .ok_or_else(|| format!("track {id} has no sample description"))?;
        let mut info = TrackInfo::new(u64::from(id), kind, Codec::Other(String::new()), "");
        info.language = language;
        sample_entry(&mut info, *fourcc, entry)?;
        let mut edit = 0;
        if let Some(edts) = child(&boxes, b"edts")
            && let Some(elst) = child(&children(edts)?, b"elst")
        {
            let (v, _, d) = full(elst)?;
            let count = u32_at(d, 0)?;
            let (size, media) = if v == 1 { (20, 8) } else { (12, 4) };
            // The first edit that is not an empty one (media_time -1).
            for i in 0..count as usize {
                let at = 4 + i * size + media;
                let t = be(d, at, if v == 1 { 8 } else { 4 })?;
                let t = if v == 1 {
                    t as i64
                } else {
                    i64::from(t as u32 as i32)
                };
                if t >= 0 {
                    edit = t;
                    break;
                }
            }
        }
        let track = Track {
            kind,
            timescale,
            defaults: defaults.get(&id).copied().unwrap_or_default(),
            next_dts: None,
            edit,
        };
        Ok(Some((info, track)))
    }

    fn moof(&mut self, moof: &[u8], start: u64) -> Result<Vec<Sample>, String> {
        let mut samples = Vec::new();
        // Without a base offset, a track fragment's data follows the last
        // one's; the first's starts at the `moof`.
        let mut next_base = start;
        for (ty, traf) in children(moof)? {
            if &ty != b"traf" {
                continue;
            }
            let boxes = children(traf)?;
            let (_, flags, tfhd) = full(need(&boxes, b"tfhd")?)?;
            let id = u32_at(tfhd, 0)?;
            let track = self.tracks.get(&id).ok_or_else(|| {
                format!("a fragment of track {id}, which the initialization segment has not")
            })?;
            let mut at = 4;
            let mut take = |flag: u32, n: usize| -> Result<Option<u64>, String> {
                if flags & flag == 0 {
                    return Ok(None);
                }
                let v = be(tfhd, at, n)?;
                at += n;
                Ok(Some(v))
            };
            let base_offset = take(0x1, 8)?;
            take(0x2, 4)?;
            let d_duration = take(0x8, 4)?.map_or(track.defaults.duration, |v| v as u32);
            let d_size = take(0x10, 4)?.map_or(track.defaults.size, |v| v as u32);
            let d_flags = take(0x20, 4)?.map_or(track.defaults.flags, |v| v as u32);
            let base = match base_offset {
                Some(b) => b,
                None if flags & 0x2_0000 != 0 => start,
                None => next_base,
            };
            let mut dts = match child(&boxes, b"tfdt") {
                Some(t) => {
                    let (v, _, d) = full(t)?;
                    (if v == 1 { be(d, 0, 8)? } else { be(d, 0, 4)? }) as i64
                }
                None => track.next_dts.unwrap_or(0),
            };
            let mut data_at = base;
            for (ty, trun) in &boxes {
                if ty != b"trun" {
                    continue;
                }
                let (v, flags, d) = full(trun)?;
                let count = u32_at(d, 0)?;
                let mut at = 4;
                if flags & 0x1 != 0 {
                    let off = u32_at(d, at)? as i32;
                    at += 4;
                    data_at = base
                        .checked_add_signed(i64::from(off))
                        .ok_or("a run's data offset is before the stream")?;
                }
                let first_flags = if flags & 0x4 != 0 {
                    at += 4;
                    Some(u32_at(d, at - 4)?)
                } else {
                    None
                };
                let per = [0x100, 0x200, 0x400, 0x800]
                    .iter()
                    .filter(|f| flags & **f != 0)
                    .count()
                    * 4;
                if d.len() < at + per * count as usize {
                    return Err("a run is shorter than its samples".into());
                }
                for i in 0..count {
                    let mut field = |flag: u32| -> Option<u32> {
                        if flags & flag == 0 {
                            return None;
                        }
                        let v = u32_at(d, at).ok();
                        at += 4;
                        v
                    };
                    let duration = field(0x100).unwrap_or(d_duration);
                    let size = field(0x200).unwrap_or(d_size);
                    let sflags = field(0x400);
                    let cto = field(0x800).map_or(0, |c| {
                        if v == 0 {
                            i64::from(c)
                        } else {
                            i64::from(c as i32)
                        }
                    });
                    let sflags = match (i, first_flags) {
                        (0, Some(f)) => f,
                        _ => sflags.unwrap_or(d_flags),
                    };
                    let key = track.kind != Kind::Video || sflags & 0x1_0000 == 0;
                    samples.push(Sample {
                        track: id,
                        offset: data_at,
                        size,
                        dts,
                        cto,
                        duration,
                        key,
                    });
                    data_at += u64::from(size);
                    dts += i64::from(duration);
                }
            }
            next_base = data_at;
            if let Some(t) = self.tracks.get_mut(&id) {
                t.next_dts = Some(dts);
            }
        }
        Ok(samples)
    }

    /// The samples of the `moof` read, from the `mdat` at `payload`.
    fn frames(
        &self,
        samples: Vec<Sample>,
        payload: &[u8],
        at: u64,
    ) -> Result<Vec<CodedFrame>, String> {
        let end = at + payload.len() as u64;
        let mut out = Vec::with_capacity(samples.len());
        for s in samples {
            if s.offset < at || s.offset + u64::from(s.size) > end {
                return Err("a sample lies outside its mdat".into());
            }
            let t = &self.tracks[&s.track];
            let scale = f64::from(t.timescale);
            let from = (s.offset - at) as usize;
            out.push(CodedFrame {
                track: u64::from(s.track),
                pts: (s.dts + s.cto - t.edit) as f64 / scale,
                dts: (s.dts - t.edit) as f64 / scale,
                duration: f64::from(s.duration) / scale,
                key: s.key,
                data: Arc::from(&payload[from..from + s.size as usize]),
                info: None,
            });
        }
        Ok(out)
    }
}

/// Fill in `info` from its sample entry.
fn sample_entry(info: &mut TrackInfo, fourcc: [u8; 4], entry: &[u8]) -> Result<(), String> {
    let mut fourcc = fourcc;
    let (header, kind) = match info.kind {
        Kind::Video => (78, Kind::Video),
        Kind::Audio => {
            // QuickTime sound descriptions 1 and 2 are longer.
            let extra = match be(entry, 8, 2).unwrap_or(0) {
                1 => 16,
                2 => 36,
                _ => 0,
            };
            (28 + extra, Kind::Audio)
        }
        Kind::Text => (8, Kind::Text),
    };
    if kind == Kind::Video {
        info.width = be(entry, 24, 2)? as u32;
        info.height = be(entry, 26, 2)? as u32;
    } else if kind == Kind::Audio {
        info.channels = be(entry, 16, 2)? as u16;
        info.sample_rate = u32_at(entry, 24)? >> 16;
    }
    let boxes = children(entry.get(header..).unwrap_or(&[]))?;
    if &fourcc == b"encv" || &fourcc == b"enca" {
        info.encrypted = true;
        if let Some(sinf) = child(&boxes, b"sinf")
            && let Some(frma) = child(&children(sinf)?, b"frma")
            && let Some(f) = frma.get(..4)
        {
            fourcc.copy_from_slice(f);
        }
    }
    let name = String::from_utf8_lossy(&fourcc).into_owned();
    let (codec, string, config) = match &fourcc {
        b"avc1" | b"avc3" => {
            let c = need(&boxes, b"avcC")?;
            (Codec::H264, avc_string(&name, c), c.to_vec())
        }
        b"hvc1" | b"hev1" => (Codec::H265, name.clone(), need(&boxes, b"hvcC")?.to_vec()),
        b"vp09" => {
            let c = need(&boxes, b"vpcC")?;
            (Codec::Vp9, vp9_string(c), c.to_vec())
        }
        b"av01" => {
            let c = need(&boxes, b"av1C")?;
            (Codec::Av1, av1_string(c), c.to_vec())
        }
        b"mp4a" => {
            let (codec, asc) = esds(need(&boxes, b"esds")?)?;
            let string = match codec {
                Codec::Aac if !asc.is_empty() => aac_string(&asc),
                Codec::Aac => "mp4a.40.2".into(),
                Codec::Mp3 => "mp4a.69".into(),
                _ => "mp4a".into(),
            };
            (codec, string, asc)
        }
        b"Opus" => {
            let d = need(&boxes, b"dOps")?;
            let head = opus_head(d)?;
            info.codec_delay = f64::from(u16::from_le_bytes([head[10], head[11]])) / 48_000.0;
            (Codec::Opus, "opus".into(), head)
        }
        b"fLaC" => (Codec::Flac, "flac".into(), need(&boxes, b"dfLa")?.to_vec()),
        b"ac-3" => (Codec::Ac3, "ac-3".into(), Vec::new()),
        b"ec-3" => (Codec::Eac3, "ec-3".into(), Vec::new()),
        _ => (Codec::Other(name.clone()), name.clone(), Vec::new()),
    };
    info.codec = codec;
    info.codec_string = string;
    info.config = config;
    Ok(())
}

/// The codec and the `DecoderSpecificInfo` of an `esds` box.
fn esds(data: &[u8]) -> Result<(Codec, Vec<u8>), String> {
    let (_, _, d) = full(data)?;
    // Descriptors: a tag and a length of up to four 7-bit bytes.
    fn descriptor(d: &[u8], at: &mut usize) -> Option<(u8, usize)> {
        let tag = *d.get(*at)?;
        *at += 1;
        let mut len = 0usize;
        for _ in 0..4 {
            let b = *d.get(*at)?;
            *at += 1;
            len = (len << 7) | usize::from(b & 0x7f);
            if b & 0x80 == 0 {
                break;
            }
        }
        Some((tag, len))
    }
    let bad = || "an esds box this engine cannot read".to_string();
    let mut at = 0;
    let (tag, _) = descriptor(d, &mut at).ok_or_else(bad)?;
    if tag != 3 {
        return Err(bad());
    }
    let flags = *d.get(at + 2).ok_or_else(bad)?;
    at += 3;
    if flags & 0x80 != 0 {
        at += 2;
    }
    if flags & 0x40 != 0 {
        at += 1 + usize::from(*d.get(at).ok_or_else(bad)?);
    }
    if flags & 0x20 != 0 {
        at += 2;
    }
    let (tag, _) = descriptor(d, &mut at).ok_or_else(bad)?;
    if tag != 4 {
        return Err(bad());
    }
    let object = *d.get(at).ok_or_else(bad)?;
    at += 13;
    let codec = match object {
        0x40 | 0x66 | 0x67 | 0x68 => Codec::Aac,
        0x69 | 0x6b => Codec::Mp3,
        o => Codec::Other(format!("mp4a.{o:02x}")),
    };
    let mut asc = Vec::new();
    if let Some((5, len)) = descriptor(d, &mut at) {
        asc = d.get(at..at + len).ok_or_else(bad)?.to_vec();
    }
    Ok((codec, asc))
}

/// `OpusHead` (RFC 7845) from an MP4 `dOps` box.
fn opus_head(d: &[u8]) -> Result<Vec<u8>, String> {
    if d.len() < 11 {
        return Err("a dOps box too short".into());
    }
    let mut head = b"OpusHead".to_vec();
    head.push(1);
    head.push(d[1]);
    head.extend_from_slice(&[d[3], d[2]]);
    head.extend_from_slice(&[d[7], d[6], d[5], d[4]]);
    head.extend_from_slice(&[d[9], d[8]]);
    head.push(d[10]);
    head.extend_from_slice(&d[11..]);
    Ok(head)
}

impl ByteStream for Parser {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<Parsed>, String> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut used = 0usize;
        let result = loop {
            let rest = &self.buf[used..];
            if rest.len() < 8 {
                break Ok(());
            }
            let (size, header) = match u32_at(rest, 0)? {
                1 if rest.len() < 16 => break Ok(()),
                1 => (be(rest, 8, 8)?, 16),
                0 => break Err("a box that runs to the end of the stream".to_string()),
                n => (u64::from(n), 8),
            };
            let ty: [u8; 4] = rest[4..8].try_into().expect("four bytes");
            if size < header as u64 || size > MAX_BOX {
                break Err(format!(
                    "the box {} has a size of {size}",
                    String::from_utf8_lossy(&ty)
                ));
            }
            if (rest.len() as u64) < size {
                break Ok(());
            }
            let start = self.pos + used as u64;
            let body = rest[header..size as usize].to_vec();
            used += size as usize;
            match &ty {
                b"moov" => {
                    if self.moof.is_some() {
                        break Err("an initialization segment inside a media segment".into());
                    }
                    match self.init(&body) {
                        Ok(init) => out.push(Parsed::Init(init)),
                        Err(e) => break Err(e),
                    }
                }
                b"moof" => {
                    if self.tracks.is_empty() {
                        break Err("a media segment before any initialization segment".into());
                    }
                    if self.moof.is_some() {
                        break Err("a moof without its mdat".into());
                    }
                    match self.moof(&body, start) {
                        Ok(samples) => {
                            self.moof = Some(samples);
                            self.in_segment = true;
                        }
                        Err(e) => break Err(e),
                    }
                }
                b"styp" => self.in_segment = true,
                b"mdat" => {
                    self.in_segment = false;
                    if let Some(samples) = self.moof.take() {
                        match self.frames(samples, &body, start + header as u64) {
                            Ok(f) => out.push(Parsed::Frames(f)),
                            Err(e) => break Err(e),
                        }
                    }
                }
                // ftyp, styp, sidx, ssix, emsg, prft, free, skip, uuid…
                _ => {}
            }
        };
        self.buf.drain(..used);
        self.pos += used as u64;
        result.map(|()| out)
    }

    fn in_media_segment(&self) -> bool {
        self.in_segment || matches!(self.buf.get(4..8), Some(b"moof" | b"styp"))
    }

    fn reset(&mut self) -> Vec<CodedFrame> {
        self.pos += self.buf.len() as u64;
        self.buf.clear();
        self.moof = None;
        self.in_segment = false;
        Vec::new()
    }

    fn pending(&self) -> usize {
        self.buf.len()
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdata::mp4::*;
    use super::*;

    fn frames(parsed: &[Parsed]) -> Vec<&CodedFrame> {
        parsed
            .iter()
            .flat_map(|p| match p {
                Parsed::Frames(f) => f.iter().collect(),
                Parsed::Init(_) => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn an_initialization_segment_gives_tracks_and_codecs() {
        let mut p = Parser::default();
        let out = p
            .push(&init(&[video(1, 90_000), aac(2, 44_100)], Some(10.0)))
            .unwrap();
        let [Parsed::Init(i)] = out.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!(i.duration, Some(10.0));
        let v = &i.tracks[0];
        assert_eq!((v.id, v.kind, &v.codec), (1, Kind::Video, &Codec::H264));
        assert_eq!(v.codec_string, "avc1.4d401f");
        assert_eq!((v.width, v.height), (1280, 720));
        assert_eq!(v.language, "und");
        let a = &i.tracks[1];
        assert_eq!(
            (a.kind, &a.codec, a.codec_string.as_str()),
            (Kind::Audio, &Codec::Aac, "mp4a.40.2")
        );
        assert_eq!((a.sample_rate, a.channels), (44_100, 2));
        assert_eq!(a.config, [0x12, 0x10]);
        let o = Parser::default().push(&init(&[opus(3)], None)).unwrap();
        let [Parsed::Init(o)] = o.as_slice() else {
            panic!()
        };
        assert_eq!(o.duration, None);
        assert_eq!(o.tracks[0].codec, Codec::Opus);
        assert_eq!(&o.tracks[0].config[..8], b"OpusHead");
        assert!((o.tracks[0].codec_delay - 312.0 / 48_000.0).abs() < 1e-12);
    }

    #[test]
    fn media_segments_give_frames_in_any_split() {
        let samples = [
            S::key(3000, 100),
            S::delta(3000, 50).cto(6000),
            S::delta(3000, 60),
        ];
        let stream = [
            init(&[video(1, 90_000)], None),
            segment(1, 90_000, &samples),
            segment(1, 99_000, &samples),
        ]
        .concat();
        let whole = Parser::default().push(&stream).unwrap();
        for step in [1, 7, 100] {
            let mut p = Parser::default();
            let mut out = Vec::new();
            for chunk in stream.chunks(step) {
                out.extend(p.push(chunk).unwrap());
            }
            assert_eq!(out, whole, "in chunks of {step}");
            assert_eq!(p.pending(), 0);
        }
        let f = frames(&whole);
        assert_eq!(f.len(), 6);
        assert_eq!((f[0].dts, f[0].pts, f[0].key), (1.0, 1.0, true));
        assert_eq!(f[0].data.len(), 100);
        assert!((f[1].pts - (1.0 + 9000.0 / 90_000.0)).abs() < 1e-12);
        assert!(!f[1].key);
        assert!((f[2].duration - 1.0 / 30.0).abs() < 1e-12);
        assert!((f[3].dts - 1.1).abs() < 1e-12);
    }

    #[test]
    fn a_fragment_without_tfdt_follows_the_last() {
        let stream = [
            init(&[aac(2, 48_000)], None),
            segment(2, 0, &[S::key(1024, 10), S::key(1024, 10)]),
            segment_without_tfdt(2, &[S::key(1024, 10)]),
        ]
        .concat();
        let out = Parser::default().push(&stream).unwrap();
        let f = frames(&out);
        assert_eq!(f[2].dts, 2048.0 / 48_000.0);
    }

    #[test]
    fn the_first_edit_moves_times_back() {
        let mut t = aac(2, 48_000);
        t.edit = Some(1024);
        let out = Parser::default()
            .push(&[init(&[t], None), segment(2, 1024, &[S::key(1024, 4)])].concat())
            .unwrap();
        assert_eq!(frames(&out)[0].pts, 0.0);
    }

    #[test]
    fn what_does_not_follow_the_format_is_an_error() {
        // A media segment first.
        assert!(
            Parser::default()
                .push(&segment(1, 0, &[S::key(10, 4)]))
                .is_err()
        );
        // A fragment of a track the initialization segment has not.
        let mut p = Parser::default();
        p.push(&init(&[video(1, 90_000)], None)).unwrap();
        assert!(p.push(&segment(7, 0, &[S::key(10, 4)])).is_err());
        // A box shorter than its own header.
        assert!(
            Parser::default()
                .push(&[0, 0, 0, 4, b'm', b'o', b'o', b'f'])
                .is_err()
        );
        // A sample beyond its mdat.
        let mut p = Parser::default();
        p.push(&init(&[video(1, 90_000)], None)).unwrap();
        assert!(
            p.push(&segment_short_mdat(1, &[S::key(10, 40)], 20))
                .is_err()
        );
    }

    #[test]
    fn a_media_segment_in_progress_is_reported_and_reset() {
        let mut p = Parser::default();
        p.push(&init(&[video(1, 90_000)], None)).unwrap();
        let seg = segment(1, 0, &[S::key(3000, 100)]);
        assert!(!p.in_media_segment());
        p.push(&seg[..20]).unwrap();
        assert!(p.in_media_segment());
        assert!(p.reset().is_empty());
        assert!(!p.in_media_segment());
        assert_eq!(p.pending(), 0);
        assert_eq!(frames(&p.push(&seg).unwrap()).len(), 1);
        // A whole `styp` starts one too.
        p.push(&mp4_box(b"styp", b"msdh\0\0\0\0msdhmsix")).unwrap();
        assert_eq!(p.pending(), 0);
        assert!(p.in_media_segment());
    }

    #[test]
    fn encrypted_tracks_are_marked() {
        let mut t = video(1, 90_000);
        t.encrypted = true;
        let out = Parser::default().push(&init(&[t], None)).unwrap();
        let [Parsed::Init(i)] = out.as_slice() else {
            panic!()
        };
        assert!(i.tracks[0].encrypted);
        assert_eq!(i.tracks[0].codec, Codec::H264);
    }
}
