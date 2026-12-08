//! A source buffer's state and the algorithms of the specification that
//! run on it, with no JavaScript in sight: the binding in `ircord-web`
//! adds the checks, the `updating` flag, the events and the media source.
//!
//! Track buffers keep their coded frames in decode order. Times are
//! seconds, as the specification's doubles are.

use std::sync::Arc;

use super::decode::{CodecQuery, Decoders};
use super::{ByteStream, Codec, CodedFrame, InitSegment, Kind, Mime, Parsed, TrackInfo};

/// How much a source buffer holds before it evicts, as Chromium sizes
/// them: for video, and for audio alone.
pub const VIDEO_LIMIT: usize = 150 << 20;
pub const AUDIO_LIMIT: usize = 12 << 20;
/// How far before its decode time a frame's presentation may lie, for the
/// overlap search: reordering never spans more.
const REORDER: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Segments,
    Sequence,
}

/// One track's coded frames.
pub struct TrackBuffer {
    pub info: Arc<TrackInfo>,
    /// In decode order.
    pub frames: Vec<CodedFrame>,
    last_dts: Option<f64>,
    last_duration: Option<f64>,
    highest_end: Option<f64>,
    need_random_access: bool,
    ranges: Vec<(f64, f64)>,
    dirty: bool,
    bytes: usize,
    longest: f64,
    /// The decode times between which frames were taken out, or put in
    /// before others, since [`TrackBuffer::take_changed`]: frames handed
    /// to a decoder there may no longer be the buffer's.
    changed: Option<(f64, f64)>,
}

impl TrackBuffer {
    fn new(info: TrackInfo) -> Self {
        Self {
            info: Arc::new(info),
            frames: Vec::new(),
            last_dts: None,
            last_duration: None,
            highest_end: None,
            need_random_access: true,
            ranges: Vec::new(),
            dirty: false,
            bytes: 0,
            longest: 0.0,
            changed: None,
        }
    }

    /// The presentation time ranges its frames cover. Gaps shorter than
    /// its longest frame are not reported: they hold no whole frame.
    pub fn ranges(&self) -> &[(f64, f64)] {
        &self.ranges
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn take_changed(&mut self) -> Option<(f64, f64)> {
        self.changed.take()
    }

    fn gap(&self) -> f64 {
        self.longest.min(0.1)
    }

    fn refresh(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let mut spans: Vec<(f64, f64)> = self.frames.iter().map(|f| (f.pts, f.end())).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let gap = self.gap();
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (s, e) in spans {
            if e <= s {
                continue;
            }
            match out.last_mut() {
                Some(last) if s <= last.1 + gap => last.1 = last.1.max(e),
                _ => out.push((s, e)),
            }
        }
        self.ranges = out;
    }

    fn mark_changed(&mut self, from: f64, to: f64) {
        self.changed = Some(
            self.changed
                .map_or((from, to), |(a, b)| (a.min(from), b.max(to))),
        );
    }

    /// Take out the frames `remove` picks, and every frame that depends
    /// on them: those after in decode order up to the next random access
    /// point. `from` is a decode time no picked frame lies before.
    fn remove_with_dependants(&mut self, from: f64, remove: impl Fn(&CodedFrame) -> bool) {
        let start = self.frames.partition_point(|f| f.dts < from);
        // Most appends follow what is there and take nothing out.
        if !self.frames[start..].iter().any(&remove) {
            return;
        }
        let mut removing = false;
        let mut keep = Vec::with_capacity(self.frames.len());
        let mut removed: Option<(f64, f64)> = None;
        for (i, f) in std::mem::take(&mut self.frames).into_iter().enumerate() {
            let gone = i >= start && (remove(&f) || (removing && !f.key));
            if gone {
                removing = true;
                removed =
                    Some(removed.map_or((f.dts, f.dts), |(a, b)| (a.min(f.dts), b.max(f.dts))));
                self.bytes -= f.data.len();
            } else {
                if f.key {
                    removing = false;
                }
                keep.push(f);
            }
        }
        self.frames = keep;
        if let Some((from, to)) = removed {
            self.dirty = true;
            self.mark_changed(from, to);
        }
    }

    fn add(&mut self, frame: CodedFrame) {
        self.bytes += frame.data.len();
        self.longest = self.longest.max(frame.duration);
        let at = self.frames.partition_point(|f| f.dts <= frame.dts);
        if at < self.frames.len() {
            self.mark_changed(frame.dts, frame.dts);
        }
        if !self.dirty {
            let gap = self.gap();
            super::add_range(&mut self.ranges, (frame.pts, frame.end()), gap);
        }
        self.frames.insert(at, frame);
    }

    fn unset(&mut self) {
        self.last_dts = None;
        self.last_duration = None;
        self.highest_end = None;
        self.need_random_access = true;
    }
}

/// What one append brought, for the media source.
#[derive(Debug, Default, PartialEq)]
pub struct AppendOutcome {
    /// Each initialization segment's duration (`None`: not stated, so
    /// +Infinity). A media source whose duration is NaN takes the first.
    pub init_durations: Vec<Option<f64>>,
    /// The first initialization segment arrived: the buffer's tracks are
    /// known, and it becomes active.
    pub first_init: bool,
    /// Frames were added: the group end timestamp after them. The media
    /// source grows its duration to it.
    pub group_end: Option<f64>,
}

/// Why an append failed: the specification's "append error".
pub type AppendError = String;

pub struct SourceBuffer {
    pub mime: Mime,
    parser: Box<dyn ByteStream>,
    pub mode: Mode,
    timestamp_offset: f64,
    pub append_window: (f64, f64),
    group_start: Option<f64>,
    group_end: f64,
    first_init: bool,
    pending_change_type: bool,
    pub tracks: Vec<TrackBuffer>,
    buffer_full: bool,
    limit: usize,
}

impl SourceBuffer {
    pub fn new(mime: Mime) -> Self {
        let limit = if mime.audio_only {
            AUDIO_LIMIT
        } else {
            VIDEO_LIMIT
        };
        Self {
            parser: super::parser(mime.container),
            mime,
            mode: Mode::Segments,
            timestamp_offset: 0.0,
            append_window: (0.0, f64::INFINITY),
            group_start: None,
            group_end: 0.0,
            first_init: false,
            pending_change_type: false,
            tracks: Vec::new(),
            buffer_full: false,
            limit,
        }
    }

    /// Hold at most `limit` bytes of frames.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    pub fn timestamp_offset(&self) -> f64 {
        self.timestamp_offset
    }

    pub fn has_init(&self) -> bool {
        self.first_init
    }

    /// A media segment is being parsed (`PARSING_MEDIA_SEGMENT`).
    pub fn in_media_segment(&self) -> bool {
        self.parser.in_media_segment()
    }

    pub fn kinds(&self) -> impl Iterator<Item = Kind> + '_ {
        self.tracks.iter().map(|t| t.info.kind)
    }
}

/// A media segment is being parsed: `mode` and `timestampOffset` cannot
/// change until it ends or `abort()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidSegment;

impl SourceBuffer {
    /// The `mode` setter, after the binding's checks: `Err` is an
    /// `InvalidStateError`.
    pub fn set_mode(&mut self, mode: Mode) -> Result<(), MidSegment> {
        if self.in_media_segment() {
            return Err(MidSegment);
        }
        if mode == Mode::Sequence {
            self.group_start = Some(self.group_end);
        }
        self.mode = mode;
        Ok(())
    }

    /// The `timestampOffset` setter, likewise.
    pub fn set_timestamp_offset(&mut self, offset: f64) -> Result<(), MidSegment> {
        if self.in_media_segment() {
            return Err(MidSegment);
        }
        self.timestamp_offset = offset;
        if self.mode == Mode::Sequence {
            self.group_start = Some(offset);
        }
        Ok(())
    }

    /// The bytes of frames held.
    pub fn bytes(&self) -> usize {
        self.tracks.iter().map(TrackBuffer::bytes).sum()
    }

    /// The coded frame eviction algorithm, before an append of `incoming`
    /// bytes: frames well behind `position` go first, then those far ahead
    /// of it, a group of pictures at a time. `false`: still full, and the
    /// append is refused with a `QuotaExceededError`.
    pub fn evict(&mut self, incoming: usize, position: f64) -> bool {
        let over = |b: &Self| b.bytes() + incoming > b.limit;
        if !over(self) {
            self.buffer_full = false;
            return true;
        }
        // Behind: up to the last random access point a second before the
        // position, group by group from the start.
        let behind = position - 1.0;
        while over(self) {
            let Some(cut) = self.next_cut(behind) else {
                break;
            };
            self.remove_range(f64::NEG_INFINITY, cut);
        }
        // Ahead: the last group, while it starts ten seconds past the
        // position.
        while over(self) {
            let start = self
                .tracks
                .iter()
                .filter_map(|t| t.frames.iter().rev().find(|f| f.key).map(|f| f.pts))
                .fold(f64::NEG_INFINITY, f64::max);
            // (Also when nothing is held: the start is then -inf.)
            if start <= position + 10.0 {
                break;
            }
            self.remove_range(start, f64::INFINITY);
        }
        self.buffer_full = over(self);
        !self.buffer_full
    }

    /// The end of the earliest group of pictures that ends before `limit`,
    /// across tracks: the presentation time of the random access point
    /// after it.
    fn next_cut(&self, limit: f64) -> Option<f64> {
        self.tracks
            .iter()
            .filter_map(|t| {
                let first = t.frames.first()?;
                t.frames
                    .iter()
                    .filter(|f| f.key && f.pts > first.pts)
                    .map(|f| f.pts)
                    .find(|p| *p <= limit)
            })
            .reduce(f64::min)
    }

    /// The segment parser loop over `bytes`, with the initialization
    /// segment received algorithm and coded frame processing for what it
    /// finds. `decoders` decides which codecs the buffer takes.
    pub fn append(
        &mut self,
        bytes: &[u8],
        decoders: &dyn Decoders,
    ) -> Result<AppendOutcome, AppendError> {
        let parsed = self.parser.push(bytes)?;
        let mut out = AppendOutcome::default();
        for p in parsed {
            match p {
                Parsed::Init(init) => {
                    out.init_durations.push(init.duration);
                    let first = !self.first_init;
                    self.init_segment(init, decoders)?;
                    out.first_init |= first;
                }
                Parsed::Frames(frames) => {
                    if self.process(frames) {
                        out.group_end = Some(self.group_end);
                    }
                }
            }
        }
        for t in &mut self.tracks {
            t.refresh();
        }
        if self.bytes() > self.limit {
            self.buffer_full = true;
        }
        Ok(out)
    }

    /// The initialization segment received algorithm.
    fn init_segment(&mut self, init: InitSegment, decoders: &dyn Decoders) -> Result<(), String> {
        let tracks: Vec<TrackInfo> = init
            .tracks
            .into_iter()
            .filter(|t| t.kind != Kind::Text)
            .collect();
        if tracks.is_empty() {
            return Err("an initialization segment with no audio or video track".into());
        }
        for t in &tracks {
            self.check_track(t, decoders)?;
        }
        if !self.first_init {
            self.tracks = tracks.into_iter().map(TrackBuffer::new).collect();
            self.first_init = true;
        } else {
            let count =
                |k: Kind, ts: &mut dyn Iterator<Item = Kind>| ts.filter(|x| *x == k).count();
            for k in [Kind::Audio, Kind::Video] {
                let had = count(k, &mut self.kinds());
                let has = count(k, &mut tracks.iter().map(|t| t.kind));
                if had != has {
                    return Err(
                        "an initialization segment whose tracks differ from the first's".into(),
                    );
                }
            }
            for t in tracks {
                let several = self.tracks.iter().filter(|b| b.info.kind == t.kind).count() > 1;
                let buffer = self
                    .tracks
                    .iter_mut()
                    .find(|b| b.info.kind == t.kind && (!several || b.info.id == t.id))
                    .ok_or(
                        "an initialization segment whose track numbers differ from the first's",
                    )?;
                if buffer.info.codec != t.codec && !self.pending_change_type {
                    return Err(format!(
                        "the codec changed from {} to {} without changeType()",
                        buffer.info.codec_string, t.codec_string
                    ));
                }
                if *buffer.info != t {
                    buffer.info = Arc::new(t);
                }
            }
        }
        self.pending_change_type = false;
        Ok(())
    }

    fn check_track(&self, t: &TrackInfo, decoders: &dyn Decoders) -> Result<(), String> {
        if t.encrypted {
            return Err("protected media, which this engine cannot decrypt".into());
        }
        if t.codec.kind() != Some(t.kind) || !t.codec.in_container(self.mime.container) {
            return Err(format!("a {:?} track of codec {}", t.kind, t.codec_string));
        }
        // The codecs the type named, when it named any (as Chromium).
        let declared: Vec<&Codec> = self
            .mime
            .codecs
            .iter()
            .filter_map(|(_, c)| c.as_ref())
            .collect();
        if !declared.is_empty() && !declared.contains(&&t.codec) {
            return Err(format!(
                "a track of codec {} in a buffer for {}",
                t.codec_string,
                self.mime
                    .codecs
                    .iter()
                    .map(|(s, _)| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let mut q = CodecQuery::new(t.codec.clone(), t.codec_string.clone());
        if t.kind == Kind::Video {
            q.width = Some(f64::from(t.width));
            q.height = Some(f64::from(t.height));
        } else {
            q.channels = Some(f64::from(t.channels));
        }
        if !decoders.supports(&q) {
            return Err(format!("{} does not decode here", t.codec_string));
        }
        Ok(())
    }

    /// Coded frame processing. Whether any frame was added.
    fn process(&mut self, frames: Vec<CodedFrame>) -> bool {
        let mut added = false;
        for frame in frames {
            added |= self.process_one(frame);
        }
        added
    }

    fn process_one(&mut self, mut frame: CodedFrame) -> bool {
        let Some(index) = self.tracks.iter().position(|t| t.info.id == frame.track) else {
            // A text track, which no buffer keeps.
            return false;
        };
        let (pts0, dts0, duration) = (frame.pts, frame.dts, frame.duration);
        loop {
            let (mut pts, mut dts) = (pts0, dts0);
            if self.mode == Mode::Sequence
                && let Some(start) = self.group_start.take()
            {
                self.timestamp_offset = start - pts;
                self.group_end = start;
                for t in &mut self.tracks {
                    t.need_random_access = true;
                }
            }
            if self.timestamp_offset != 0.0 {
                pts += self.timestamp_offset;
                dts += self.timestamp_offset;
            }
            let t = &self.tracks[index];
            let discontinuous = match (t.last_dts, t.last_duration) {
                (Some(last), Some(d)) => dts < last || dts - last > 2.0 * d,
                _ => false,
            };
            if discontinuous {
                match self.mode {
                    Mode::Segments => self.group_end = pts,
                    Mode::Sequence => self.group_start = Some(self.group_end),
                }
                for t in &mut self.tracks {
                    t.unset();
                }
                continue;
            }
            let end = pts + duration;
            let t = &mut self.tracks[index];
            if pts < self.append_window.0 || end > self.append_window.1 {
                t.need_random_access = true;
                return false;
            }
            if t.need_random_access {
                if !frame.key {
                    return false;
                }
                t.need_random_access = false;
            }
            // Frames this one overlaps, and their dependants.
            let video = t.info.kind == Kind::Video;
            let overlapped = if t.last_dts.is_none() {
                t.frames
                    .iter()
                    .rev()
                    .take_while(|f| f.dts >= pts - REORDER)
                    .find(|f| f.pts <= pts && pts < f.end())
                    .map(|f| f.pts)
            } else {
                None
            };
            // An audio frame overlapped is spliced by taking it out
            // (whole frames only: no partial splice here).
            let overlap_pts = overlapped.filter(|o| !video || pts < o + 1e-6);
            let from = match t.highest_end {
                None => pts,
                Some(h) if h <= pts => h,
                Some(_) => f64::INFINITY,
            };
            if overlap_pts.is_some() || from < end {
                let o = overlap_pts;
                t.remove_with_dependants(pts.min(from) - REORDER, |f| {
                    Some(f.pts) == o || (f.pts >= from && f.pts < end)
                });
            }
            frame.pts = pts;
            frame.dts = dts;
            frame.info = Some(t.info.clone());
            t.add(frame);
            t.last_dts = Some(dts);
            t.last_duration = Some(duration);
            if t.highest_end.is_none_or(|h| end > h) {
                t.highest_end = Some(end);
            }
            if end > self.group_end {
                self.group_end = end;
            }
            return true;
        }
    }

    /// The reset parser state algorithm.
    pub fn reset_parser_state(&mut self) {
        let held = self.parser.reset();
        self.process(held);
        for t in &mut self.tracks {
            t.unset();
            t.refresh();
        }
        if self.mode == Mode::Sequence {
            self.group_start = Some(self.group_end);
        }
    }

    /// `abort()`, after the binding's checks.
    pub fn abort(&mut self) {
        self.reset_parser_state();
        self.append_window = (0.0, f64::INFINITY);
    }

    /// `changeType()`, after the binding's checks: frames that follow are
    /// of `mime`, and their initialization segment may change codecs.
    pub fn change_type(&mut self, mime: Mime) {
        self.reset_parser_state();
        if mime.container != self.mime.container {
            self.parser = super::parser(mime.container);
        }
        self.mime = mime;
        self.pending_change_type = true;
    }

    /// The coded frame removal algorithm: frames presented from `start` to
    /// `end`, the end moved on to the next random access point, and what
    /// depends on them.
    pub fn remove_range(&mut self, start: f64, end: f64) {
        for t in &mut self.tracks {
            let remove_end = t
                .frames
                .iter()
                .filter(|f| f.key && f.pts >= end)
                .map(|f| f.pts)
                .reduce(f64::min)
                .unwrap_or(end);
            t.remove_with_dependants(start - REORDER, |f| f.pts >= start && f.pts < remove_end);
            t.refresh();
        }
    }

    /// `SourceBuffer.buffered`: where all its tracks have frames.
    pub fn buffered(&self, ended: bool) -> Vec<(f64, f64)> {
        let lists: Vec<Vec<(f64, f64)>> = self.tracks.iter().map(|t| t.ranges().to_vec()).collect();
        super::intersect_all(&lists, ended)
    }

    /// The largest end of its tracks' ranges.
    pub fn highest_end(&self) -> f64 {
        self.tracks
            .iter()
            .filter_map(|t| t.ranges().last().map(|r| r.1))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// The highest presentation time of any frame held.
    pub fn highest_pts(&self) -> f64 {
        self.tracks
            .iter()
            .flat_map(|t| t.frames.iter().rev().take(64).map(|f| f.pts))
            .fold(f64::NEG_INFINITY, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::super::decode::Measure;
    use super::super::testdata::mp4::{self, S};
    use super::super::testdata::webm::{self, B};
    use super::*;

    fn mp4_buffer() -> SourceBuffer {
        SourceBuffer::new(Mime::parse("video/mp4; codecs=\"avc1.4d401f\"").unwrap())
    }

    /// 30 frames a second at 90 kHz, a key frame every `gop`.
    fn gop(n: usize, gop: usize) -> Vec<S> {
        (0..n)
            .map(|i| {
                if i % gop == 0 {
                    S::key(3000, 100)
                } else {
                    S::delta(3000, 100)
                }
            })
            .collect()
    }

    fn append(b: &mut SourceBuffer, bytes: &[u8]) -> AppendOutcome {
        b.append(bytes, &Measure::default()).expect("an append")
    }

    fn close(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(x, y)| (x.0 - y.0).abs() < 1e-9 && (x.1 - y.1).abs() < 1e-9)
    }

    #[test]
    fn appends_fill_the_track_buffers() {
        let mut b = mp4_buffer();
        let out = append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        assert_eq!(out.init_durations, [None]);
        assert!(out.first_init && b.has_init());
        let out = append(&mut b, &mp4::segment(1, 0, &gop(30, 10)));
        assert!((out.group_end.unwrap() - 1.0).abs() < 1e-9);
        assert!(close(&b.buffered(false), &[(0.0, 1.0)]));
        append(&mut b, &mp4::segment(1, 180_000, &gop(30, 10)));
        assert!(close(&b.buffered(false), &[(0.0, 1.0), (2.0, 3.0)]));
        assert_eq!(b.bytes(), 6000);
        let f = &b.tracks[0].frames[0];
        assert_eq!(f.info.as_ref().unwrap().codec_string, "avc1.4d401f");
    }

    #[test]
    fn a_codec_that_does_not_decode_or_does_not_fit_is_an_error() {
        let none = Measure {
            codecs: vec![Codec::Aac],
            ..Default::default()
        };
        let mut b = mp4_buffer();
        assert!(
            b.append(&mp4::init(&[mp4::video(1, 90_000)], None), &none)
                .is_err()
        );
        let mut b = mp4_buffer();
        let e = b.append(
            &mp4::init(&[mp4::vp9(1, 90_000)], None),
            &Measure::default(),
        );
        assert!(e.unwrap_err().contains("vp09"));
        let mut t = mp4::video(1, 90_000);
        t.encrypted = true;
        assert!(
            mp4_buffer()
                .append(&mp4::init(&[t], None), &Measure::default())
                .is_err()
        );
    }

    #[test]
    fn frames_before_a_random_access_point_are_dropped() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        let mut s = gop(10, 5);
        s.rotate_left(1);
        append(&mut b, &mp4::segment(1, 0, &s));
        // The first four follow no key frame.
        assert_eq!(b.tracks[0].frames.len(), 6);
        assert!(b.tracks[0].frames[0].key);
    }

    #[test]
    fn appending_again_over_media_replaces_it_and_its_dependants() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        append(&mut b, &mp4::segment(1, 0, &gop(60, 30)));
        b.tracks[0].take_changed();
        // A new group over the first half second: it replaces frames from
        // 0 to 0.5, and the rest of their group, which depended on them.
        b.reset_parser_state();
        append(&mut b, &mp4::segment(1, 0, &gop(15, 15)));
        let t = &b.tracks[0];
        assert_eq!(t.frames.len(), 15 + 30);
        assert!(close(&b.buffered(false), &[(0.0, 0.5), (1.0, 2.0)]));
        assert_eq!(t.frames.iter().filter(|f| f.pts < 0.5).count(), 15);
        assert!(b.tracks[0].take_changed().is_some());
    }

    #[test]
    fn timestamp_offset_and_append_window() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        b.set_timestamp_offset(10.0).unwrap();
        append(&mut b, &mp4::segment(1, 0, &gop(30, 10)));
        assert!(close(&b.buffered(false), &[(10.0, 11.0)]));
        // Frames outside the window go, and so do those after them up to
        // the next key frame.
        b.append_window = (20.2, 20.8);
        b.set_timestamp_offset(20.0).unwrap();
        b.reset_parser_state();
        append(&mut b, &mp4::segment(1, 0, &gop(30, 10)));
        let late: Vec<f64> = b.tracks[0]
            .frames
            .iter()
            .filter(|f| f.pts >= 20.0)
            .map(|f| f.pts)
            .collect();
        assert!((late[0] - 20.0 - 10.0 / 30.0).abs() < 1e-9, "{late:?}");
        assert!(late.iter().all(|p| *p < 20.8));
    }

    #[test]
    fn sequence_mode_puts_segments_one_after_another() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        b.set_mode(Mode::Sequence).unwrap();
        // Three times the same second, from 5 s on in the file.
        for _ in 0..3 {
            append(&mut b, &mp4::segment(1, 450_000, &gop(30, 10)));
        }
        assert!(close(&b.buffered(false), &[(0.0, 3.0)]));
        assert!((b.timestamp_offset() + 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_media_segment_in_progress_blocks_mode_and_offset() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        let seg = mp4::segment(1, 0, &gop(10, 10));
        append(&mut b, &seg[..seg.len() - 10]);
        assert!(b.set_mode(Mode::Sequence).is_err());
        assert!(b.set_timestamp_offset(1.0).is_err());
        b.abort();
        assert!(b.set_timestamp_offset(1.0).is_ok());
    }

    #[test]
    fn remove_takes_out_up_to_the_next_random_access_point() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        append(&mut b, &mp4::segment(1, 0, &gop(90, 30)));
        b.remove_range(0.5, 1.2);
        // The end moves to the key frame at 2 s; from 0.5 s, the rest of
        // the first group goes as well.
        assert!(close(&b.buffered(false), &[(0.0, 0.5), (2.0, 3.0)]));
        b.remove_range(0.0, f64::INFINITY);
        assert!(b.buffered(false).is_empty());
        assert_eq!(b.bytes(), 0);
    }

    #[test]
    fn eviction_keeps_the_last_second_and_the_next_ten() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        append(&mut b, &mp4::segment(1, 0, &gop(90, 30)));
        append(&mut b, &mp4::segment(1, 20 * 90_000, &gop(30, 30)));
        b.set_limit(12_000);
        // At 1.5 s the group before is within the second kept behind; the
        // group at 20 s is more than ten seconds ahead, and goes.
        assert!(b.evict(1000, 1.5));
        assert!(close(&b.buffered(false), &[(0.0, 3.0)]));
        // What is left is all within reach: nothing more goes.
        assert!(!b.evict(4000, 1.5));
        assert!(close(&b.buffered(false), &[(0.0, 3.0)]));
    }

    #[test]
    fn frames_put_before_others_are_a_change() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        append(&mut b, &mp4::segment(1, 90_000, &gop(30, 30)));
        // Added after the others: nothing handed over changes.
        assert_eq!(b.tracks[0].take_changed(), None);
        append(&mut b, &mp4::segment(1, 0, &gop(30, 30)));
        let changed = b.tracks[0].take_changed();
        assert!(
            changed.is_some_and(|(from, to)| from == 0.0 && to < 1.0),
            "{changed:?}"
        );
    }

    #[test]
    fn eviction_takes_what_lies_behind_first() {
        let mut b = mp4_buffer();
        b.set_limit(9000);
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        append(&mut b, &mp4::segment(1, 0, &gop(90, 30)));
        assert!(b.evict(0, 0.0));
        // 1000 more bytes at position 2.5: the first group goes.
        assert!(b.evict(1000, 2.5));
        assert!(close(&b.buffered(false), &[(1.0, 3.0)]));
        // Nothing behind or far ahead left to take.
        assert!(!b.evict(9000, 1.0));
    }

    #[test]
    fn a_new_initialization_segment_changes_the_frames_after_it() {
        let mut b = mp4_buffer();
        append(&mut b, &mp4::init(&[mp4::video(1, 90_000)], None));
        append(&mut b, &mp4::segment(1, 0, &gop(10, 10)));
        let mut t = mp4::video(1, 90_000);
        t.entry[25] = 0x40; // a new width
        append(&mut b, &mp4::init(&[t], None));
        append(&mut b, &mp4::segment(1, 30_000, &gop(10, 10)));
        let frames = &b.tracks[0].frames;
        assert!(!Arc::ptr_eq(
            frames[0].info.as_ref().unwrap(),
            frames[10].info.as_ref().unwrap()
        ));
        // Another codec needs changeType() first, even where the type
        // named no codec to hold it to.
        let vp9 = mp4::init(&[mp4::vp9(1, 90_000)], None);
        let mut open = SourceBuffer::new(Mime::parse("video/mp4").unwrap());
        append(&mut open, &mp4::init(&[mp4::video(1, 90_000)], None));
        let refused = open.append(&vp9, &Measure::default()).map(|_| ());
        assert!(
            refused
                .as_ref()
                .is_err_and(|e| format!("{e:?}").contains("changeType")),
            "{refused:?}"
        );
        let mut b2 = mp4_buffer();
        append(&mut b2, &mp4::init(&[mp4::video(1, 90_000)], None));
        b2.change_type(Mime::parse("video/mp4; codecs=\"vp09.00.40.08\"").unwrap());
        append(&mut b2, &vp9);
        assert_eq!(b2.tracks[0].info.codec, Codec::Vp9);
    }

    #[test]
    fn webm_audio_and_video_in_one_buffer() {
        let mut b = SourceBuffer::new(Mime::parse("video/webm; codecs=\"vp9, opus\"").unwrap());
        append(
            &mut b,
            &webm::header(&[webm::vp9(1), webm::opus(2)], Some(4.0), false),
        );
        let blocks: Vec<B> = (0..50)
            .flat_map(|i| {
                [
                    B::simple(1, i * 20, i % 25 == 0, 50),
                    B::simple(2, i * 20, true, 10),
                ]
            })
            .collect();
        append(&mut b, &webm::cluster(0, &blocks, true));
        // The last video frame of the cluster waits for its duration.
        b.reset_parser_state();
        assert!(close(&b.buffered(false), &[(0.0, 1.0)]));
        assert!(close(&b.buffered(true), &[(0.0, 1.0)]));
        assert_eq!(b.tracks.len(), 2);
    }
}
