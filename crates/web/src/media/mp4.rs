//! Just enough of ISO BMFF (MP4) to keep time without decoding: a movie's
//! duration and picture size from `moov`, and the time a media fragment
//! (`moof`) covers. Bytes arrive in pieces; whatever is not needed
//! (`mdat`, the samples) is skipped as it goes by and never kept.

use std::collections::HashMap;

/// The most a box this reader keeps whole (`moov`, `moof`) may hold.
const MAX_BOX: u64 = 32 << 20;

#[derive(Default, Debug)]
pub struct Reader {
    buf: Vec<u8>,
    /// Bytes still to pass over of a box not kept.
    skip: u64,
    /// The rest of the stream belongs to a box without an end.
    skip_all: bool,
    /// Per track: its time scale and default sample duration (`trex`).
    tracks: HashMap<u32, Track>,
    movie_timescale: u32,
    /// The movie's duration, in seconds, once `moov` gave it.
    pub duration: Option<f64>,
    /// The largest picture of its tracks.
    pub size: Option<(u32, u32)>,
    /// A `moov` arrived (an initialization segment, or a whole file's).
    pub has_moov: bool,
    /// What the input held that this reader could not read.
    pub broken: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Track {
    timescale: u32,
    default_duration: u32,
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..at + 8).map(|s| {
        let mut a = [0; 8];
        a.copy_from_slice(s);
        u64::from_be_bytes(a)
    })
}

/// The boxes in `b`: (type, body).
fn boxes(b: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= b.len() {
        let size = u32_at(b, at).unwrap_or(0) as u64;
        let ty = [b[at + 4], b[at + 5], b[at + 6], b[at + 7]];
        let (head, size) = match size {
            1 => match u64_at(b, at + 8) {
                Some(s) => (16, s),
                None => break,
            },
            0 => (8, (b.len() - at) as u64),
            s => (8, s),
        };
        if size < head as u64 || at as u64 + size > b.len() as u64 {
            break;
        }
        out.push((ty, &b[at + head..at + size as usize]));
        at += size as usize;
    }
    out
}

impl Reader {
    /// Read more of the stream; returns the time ranges (seconds, before any
    /// offset) of the fragments completed by it.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<(f64, f64)> {
        let mut ranges = Vec::new();
        if self.skip_all {
            return ranges;
        }
        let mut input = bytes;
        if self.skip > 0 {
            let n = (self.skip.min(input.len() as u64)) as usize;
            self.skip -= n as u64;
            input = &input[n..];
        }
        self.buf.extend_from_slice(input);
        loop {
            if self.skip > 0 {
                let n = (self.skip.min(self.buf.len() as u64)) as usize;
                self.buf.drain(..n);
                self.skip -= n as u64;
                if self.skip > 0 {
                    break;
                }
            }
            if self.buf.len() < 8 {
                break;
            }
            let size = u32_at(&self.buf, 0).unwrap_or(0) as u64;
            let ty = [self.buf[4], self.buf[5], self.buf[6], self.buf[7]];
            let (head, size) = match size {
                1 => match u64_at(&self.buf, 8) {
                    Some(s) => (16u64, s),
                    None => break,
                },
                0 => {
                    // To the end of the stream: nothing after it to read.
                    self.skip_all = true;
                    self.buf.clear();
                    break;
                }
                s => (8, s),
            };
            if size < head {
                self.broken = true;
                self.skip_all = true;
                self.buf.clear();
                break;
            }
            let keep = matches!(&ty, b"moov" | b"moof");
            if keep && size <= MAX_BOX {
                if (self.buf.len() as u64) < size {
                    break;
                }
                let body: Vec<u8> = self.buf[head as usize..size as usize].to_vec();
                self.buf.drain(..size as usize);
                match &ty {
                    b"moov" => self.moov(&body),
                    _ => ranges.extend(self.moof(&body)),
                }
            } else {
                self.skip = size;
            }
        }
        ranges
    }

    fn moov(&mut self, body: &[u8]) {
        self.has_moov = true;
        for (ty, b) in boxes(body) {
            match &ty {
                b"mvhd" => {
                    let v1 = b.first() == Some(&1);
                    let (ts, dur) = if v1 {
                        (u32_at(b, 20), u64_at(b, 24))
                    } else {
                        (u32_at(b, 12), u32_at(b, 16).map(u64::from))
                    };
                    if let Some(ts) = ts.filter(|t| *t > 0) {
                        self.movie_timescale = ts;
                        // All ones: unknown, as fragmented files say.
                        let unknown = if v1 { u64::MAX } else { u32::MAX as u64 };
                        if let Some(d) = dur.filter(|d| *d > 0 && *d != unknown) {
                            self.duration = Some(d as f64 / ts as f64);
                        }
                    }
                }
                b"trak" => self.trak(b),
                b"mvex" => {
                    for (ty, b) in boxes(b) {
                        match &ty {
                            b"mehd" if self.movie_timescale > 0 => {
                                let d = if b.first() == Some(&1) {
                                    u64_at(b, 4)
                                } else {
                                    u32_at(b, 4).map(u64::from)
                                };
                                if let Some(d) = d.filter(|d| *d > 0) {
                                    self.duration = Some(d as f64 / self.movie_timescale as f64);
                                }
                            }
                            b"trex" => {
                                if let (Some(id), Some(dur)) = (u32_at(b, 4), u32_at(b, 12)) {
                                    self.tracks.entry(id).or_default().default_duration = dur;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn trak(&mut self, body: &[u8]) {
        let mut id = None;
        let mut timescale = None;
        for (ty, b) in boxes(body) {
            match &ty {
                b"tkhd" => {
                    let v1 = b.first() == Some(&1);
                    id = u32_at(b, if v1 { 20 } else { 12 });
                    // Width and height close the box, as 16.16 numbers.
                    if b.len() >= 8 {
                        let w = u32_at(b, b.len() - 8).unwrap_or(0) >> 16;
                        let h = u32_at(b, b.len() - 4).unwrap_or(0) >> 16;
                        if w > 0 && h > 0 && self.size.is_none_or(|(sw, sh)| w * h > sw * sh) {
                            self.size = Some((w, h));
                        }
                    }
                }
                b"mdia" => {
                    for (ty, b) in boxes(b) {
                        if &ty == b"mdhd" {
                            let v1 = b.first() == Some(&1);
                            timescale = u32_at(b, if v1 { 20 } else { 12 });
                        }
                    }
                }
                _ => {}
            }
        }
        if let (Some(id), Some(ts)) = (id, timescale.filter(|t| *t > 0)) {
            self.tracks.entry(id).or_default().timescale = ts;
        }
    }

    fn moof(&mut self, body: &[u8]) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        for (ty, traf) in boxes(body) {
            if &ty != b"traf" {
                continue;
            }
            let mut track = None;
            let mut default_duration = None;
            let mut base = None;
            let mut total: u64 = 0;
            let mut truns = Vec::new();
            for (ty, b) in boxes(traf) {
                match &ty {
                    b"tfhd" => {
                        let flags = u32_at(b, 0).unwrap_or(0) & 0xff_ffff;
                        track = u32_at(b, 4);
                        let mut at = 8;
                        if flags & 0x1 != 0 {
                            at += 8;
                        }
                        if flags & 0x2 != 0 {
                            at += 4;
                        }
                        if flags & 0x8 != 0 {
                            default_duration = u32_at(b, at);
                        }
                    }
                    b"tfdt" => {
                        base = if b.first() == Some(&1) {
                            u64_at(b, 4)
                        } else {
                            u32_at(b, 4).map(u64::from)
                        };
                    }
                    b"trun" => truns.push(b),
                    _ => {}
                }
            }
            let info = track.and_then(|t| self.tracks.get(&t).copied());
            let Some(info) = info.filter(|i| i.timescale > 0) else {
                self.broken = true;
                continue;
            };
            let default = default_duration.unwrap_or(info.default_duration);
            for b in truns {
                let flags = u32_at(b, 0).unwrap_or(0) & 0xff_ffff;
                let count = u32_at(b, 4).unwrap_or(0) as usize;
                let mut at = 8;
                if flags & 0x1 != 0 {
                    at += 4;
                }
                if flags & 0x4 != 0 {
                    at += 4;
                }
                let per = [0x100, 0x200, 0x400, 0x800]
                    .iter()
                    .filter(|f| flags & **f != 0)
                    .count()
                    * 4;
                for i in 0..count.min(1 << 20) {
                    let d = if flags & 0x100 != 0 {
                        u32_at(b, at + i * per).unwrap_or(default)
                    } else {
                        default
                    };
                    total += d as u64;
                }
            }
            let Some(base) = base else {
                self.broken = true;
                continue;
            };
            let ts = info.timescale as f64;
            out.push((base as f64 / ts, (base + total) as f64 / ts));
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn mp4_box(ty: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(ty);
        v.extend_from_slice(body);
        v
    }

    fn full(version: u8, flags: u32, rest: &[u8]) -> Vec<u8> {
        let mut v = vec![version];
        v.extend_from_slice(&flags.to_be_bytes()[1..]);
        v.extend_from_slice(rest);
        v
    }

    /// An initialization segment: one track (id 1) at `timescale`, a
    /// picture of `w`×`h`, and a movie `duration` in seconds (0: unknown).
    pub fn init_segment(timescale: u32, w: u32, h: u32, duration: u32) -> Vec<u8> {
        let mut mvhd = vec![0u8; 8];
        mvhd.extend_from_slice(&1000u32.to_be_bytes());
        mvhd.extend_from_slice(&(duration * 1000).to_be_bytes());
        mvhd.extend_from_slice(&[0; 80]);
        let mvhd = mp4_box(b"mvhd", &full(0, 0, &mvhd[..]));
        let mut tkhd = vec![0u8; 8];
        tkhd.extend_from_slice(&1u32.to_be_bytes());
        tkhd.extend_from_slice(&[0; 60]);
        tkhd.extend_from_slice(&(w << 16).to_be_bytes());
        tkhd.extend_from_slice(&(h << 16).to_be_bytes());
        let tkhd = mp4_box(b"tkhd", &full(0, 3, &tkhd));
        let mut mdhd = vec![0u8; 8];
        mdhd.extend_from_slice(&timescale.to_be_bytes());
        mdhd.extend_from_slice(&[0; 8]);
        let mdia = mp4_box(b"mdia", &mp4_box(b"mdhd", &full(0, 0, &mdhd)));
        let trak = mp4_box(b"trak", &[tkhd, mdia].concat());
        let mut ftyp = mp4_box(b"ftyp", b"isom\0\0\0\0isomavc1");
        ftyp.extend(mp4_box(b"moov", &[mvhd, trak].concat()));
        ftyp
    }

    /// A media segment of track 1: `samples` samples of `each` ticks from
    /// `start` ticks, then an `mdat` of `payload` bytes.
    pub fn media_segment(start: u64, samples: u32, each: u32, payload: usize) -> Vec<u8> {
        let tfhd = mp4_box(
            b"tfhd",
            &full(0, 0x8, &[1u32.to_be_bytes(), each.to_be_bytes()].concat()),
        );
        let tfdt = mp4_box(b"tfdt", &full(1, 0, &start.to_be_bytes()));
        let mut trun = samples.to_be_bytes().to_vec();
        for _ in 0..samples {
            trun.extend_from_slice(&100u32.to_be_bytes());
        }
        let trun = mp4_box(b"trun", &full(0, 0x200, &trun));
        let traf = mp4_box(b"traf", &[tfhd, tfdt, trun].concat());
        let mut v = mp4_box(b"moof", &traf);
        v.extend(mp4_box(b"mdat", &vec![0u8; payload]));
        v
    }

    #[test]
    fn a_movie_header_gives_duration_and_size() {
        let mut r = Reader::default();
        assert!(r.push(&init_segment(90000, 640, 360, 212)).is_empty());
        assert!(r.has_moov);
        assert_eq!(r.duration, Some(212.0));
        assert_eq!(r.size, Some((640, 360)));
    }

    #[test]
    fn fragments_give_the_time_they_cover_in_any_pieces() {
        let mut stream = init_segment(1000, 1280, 720, 0);
        stream.extend(media_segment(5000, 50, 100, 70_000));
        stream.extend(media_segment(10000, 25, 200, 10));
        let mut r = Reader::default();
        let mut ranges = Vec::new();
        for piece in stream.chunks(777) {
            ranges.extend(r.push(piece));
        }
        assert_eq!(ranges, [(5.0, 10.0), (10.0, 15.0)]);
        assert_eq!(r.duration, None);
        assert!(!r.broken);
        // The samples went by without being kept.
        assert!(r.buf.len() < 8);
    }

    #[test]
    fn a_fragment_of_an_unknown_track_is_noted() {
        let mut r = Reader::default();
        r.push(&media_segment(0, 1, 1, 1));
        assert!(r.broken);
    }
}
