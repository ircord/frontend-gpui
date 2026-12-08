//! Handing a media source's frames to its decoder: the media element's
//! side of the track buffers.
//!
//! Each track is fed in decode order from a random access point at or
//! before the playback position, a little ahead of the clock ([`LEAD`]).
//! A seek starts every track over. So does a change to frames already
//! handed over and not yet played (the page appended over them, or took
//! them out): the decoder drops what it has and the tracks are fed again
//! from the position. A frame whose configuration differs from the last
//! one handed over on its track (a new initialization segment) is preceded
//! by [`Decoder::configure`].
//!
//! Track numbers are the containers' own, which repeat across source
//! buffers (YouTube's audio and video buffers both have a track 1): the
//! decoder sees a number of the feed's for each (buffer, track).

use std::collections::HashMap;
use std::sync::Arc;

use super::TrackInfo;
use super::buffer::TrackBuffer;
use super::decode::Decoder;

/// How far ahead of the clock frames are handed over, in seconds.
pub const LEAD: f64 = 2.0;
/// A stream may start a little after the position (its first frame at
/// 0.02 s when playing from 0): it is fed from that first random access
/// point.
const START_SLACK: f64 = 0.25;

struct Cursor {
    /// The number the decoder knows the track by.
    id: u64,
    /// The decode time of the last frame handed over.
    last_dts: Option<f64>,
    info: Option<Arc<TrackInfo>>,
}

pub struct Feed {
    decoder: Box<dyn Decoder>,
    cursors: HashMap<(u64, u64), Cursor>,
    next_id: u64,
    ended: bool,
    /// This round: the position, whether to start over, whether every
    /// track has been handed over to its end.
    position: f64,
    restart: bool,
    all: bool,
}

impl Feed {
    pub fn new(decoder: Box<dyn Decoder>) -> Self {
        Self {
            decoder,
            cursors: HashMap::new(),
            next_id: 1,
            ended: false,
            position: 0.0,
            restart: false,
            all: true,
        }
    }

    pub fn decoder(&mut self) -> &mut dyn Decoder {
        self.decoder.as_mut()
    }

    /// Start over at `at`.
    pub fn seek(&mut self, at: f64) {
        self.decoder.flush(at);
        for c in self.cursors.values_mut() {
            c.last_dts = None;
        }
        self.ended = false;
    }

    /// A round: [`Feed::check`] each source buffer's tracks, then
    /// [`Feed::push`] them, then [`Feed::finish`]. ([`Feed::feed`] does it
    /// all for tracks at hand together.)
    pub fn begin(&mut self) {
        self.position = self.decoder.position();
        self.restart = false;
        self.all = true;
    }

    /// Look at what changed in the tracks of buffer `buffer` since the
    /// last round: a change to frames handed over and not yet played
    /// starts the decoder over.
    pub fn check(&mut self, buffer: u64, tracks: &mut [TrackBuffer]) {
        for t in tracks {
            let Some((from, to)) = t.take_changed() else {
                continue;
            };
            let handed = self
                .cursors
                .get(&(buffer, t.info.id))
                .and_then(|c| c.last_dts);
            // Frames already played do not matter.
            if handed.is_some_and(|d| from <= d && to >= self.position - 0.1) {
                self.restart = true;
            }
        }
    }

    /// Hand over what is due from the tracks of buffer `buffer`. `Err`:
    /// the decoder refused a configuration.
    pub fn push(&mut self, buffer: u64, tracks: &[TrackBuffer]) -> Result<(), String> {
        if std::mem::take(&mut self.restart) {
            self.seek(self.position);
        }
        let position = self.position;
        for t in tracks {
            let next_id = &mut self.next_id;
            let cursor = self.cursors.entry((buffer, t.info.id)).or_insert_with(|| {
                let id = *next_id;
                *next_id += 1;
                Cursor {
                    id,
                    last_dts: None,
                    info: None,
                }
            });
            let frames = &t.frames;
            let start = match cursor.last_dts {
                Some(d) => frames.partition_point(|f| f.dts <= d),
                None => match start_at(frames, position) {
                    Some(i) => i,
                    None => {
                        self.all = false;
                        continue;
                    }
                },
            };
            let mut i = start;
            while let Some(f) = frames.get(i)
                && f.dts <= position + LEAD
            {
                let info = f.info.clone().unwrap_or_else(|| t.info.clone());
                if cursor.info.as_ref().is_none_or(|c| !Arc::ptr_eq(c, &info)) {
                    let mut own = (*info).clone();
                    own.id = cursor.id;
                    self.decoder.configure(&own)?;
                    cursor.info = Some(info);
                }
                let mut f = f.clone();
                f.track = cursor.id;
                self.decoder.push(&f);
                cursor.last_dts = Some(f.dts);
                i += 1;
            }
            if i < frames.len() || frames.is_empty() {
                self.all = false;
            }
        }
        Ok(())
    }

    /// The end of a round. `ended`: the media source has ended, and once
    /// every track is handed over, the decoder hears so.
    pub fn finish(&mut self, ended: bool) {
        if std::mem::take(&mut self.restart) {
            self.seek(self.position);
            self.all = false;
        }
        if !ended {
            self.ended = false;
        } else if self.all && !self.ended {
            self.ended = true;
            self.decoder.end_of_stream();
        }
    }

    /// A whole round over `tracks` (each with the key of its source
    /// buffer).
    pub fn feed(
        &mut self,
        tracks: &mut [(u64, &mut TrackBuffer)],
        ended: bool,
    ) -> Result<(), String> {
        self.begin();
        for (b, t) in tracks.iter_mut() {
            self.check(*b, std::slice::from_mut(*t));
        }
        for (b, t) in tracks.iter() {
            self.push(*b, std::slice::from_ref(*t))?;
        }
        self.finish(ended);
        Ok(())
    }
}

/// Where to start feeding to play from `at`: the last random access point
/// presented at or before it, or one just after it; `None` when no frame
/// is there yet.
fn start_at(frames: &[super::CodedFrame], at: f64) -> Option<usize> {
    let covered = frames
        .iter()
        .any(|f| f.pts <= at + START_SLACK && at < f.end() + 0.1);
    if !covered {
        return None;
    }
    let mut best = None;
    for (i, f) in frames.iter().enumerate() {
        if !f.key {
            continue;
        }
        if f.pts <= at + 1e-6 {
            best = Some(i);
        } else {
            if best.is_none() && f.pts <= at + START_SLACK {
                best = Some(i);
            }
            if f.pts > at + START_SLACK {
                break;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::super::decode::Measure;
    use super::super::testdata::mp4::{self, S};
    use super::super::{Mime, SourceBuffer};
    use super::*;
    use crate::Frame;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A decoder that writes down what it is told.
    #[derive(Clone, Default)]
    struct Log(Rc<RefCell<Vec<String>>>, Rc<RefCell<f64>>);

    impl Decoder for Log {
        fn configure(&mut self, t: &TrackInfo) -> Result<(), String> {
            self.0
                .borrow_mut()
                .push(format!("configure {} {}x{}", t.id, t.width, t.height));
            Ok(())
        }
        fn push(&mut self, f: &super::super::CodedFrame) {
            self.0.borrow_mut().push(format!(
                "push {} {:.3}{}",
                f.track,
                f.pts,
                if f.key { " key" } else { "" }
            ));
        }
        fn flush(&mut self, at: f64) {
            *self.1.borrow_mut() = at;
            self.0.borrow_mut().push(format!("flush {at}"));
        }
        fn end_of_stream(&mut self) {
            self.0.borrow_mut().push("end".into());
        }
        fn set_playing(&mut self, _: bool) {}
        fn set_rate(&mut self, _: f64) {}
        fn set_volume(&mut self, _: f64, _: bool) {}
        fn position(&mut self) -> f64 {
            *self.1.borrow()
        }
        fn picture(&mut self, _: u64) -> Option<Frame> {
            None
        }
        fn error(&self) -> Option<String> {
            None
        }
    }

    fn gop(n: usize, gop: usize) -> Vec<S> {
        (0..n)
            .map(|i| {
                if i % gop == 0 {
                    S::key(9000, 10)
                } else {
                    S::delta(9000, 10)
                }
            })
            .collect()
    }

    fn buffer() -> SourceBuffer {
        let mut b = SourceBuffer::new(Mime::parse("video/mp4").unwrap());
        b.append(
            &mp4::init(&[mp4::video(1, 90_000)], None),
            &Measure::default(),
        )
        .unwrap();
        // Ten frames a second for four seconds, a key frame each second.
        b.append(&mp4::segment(1, 0, &gop(40, 10)), &Measure::default())
            .unwrap();
        b
    }

    #[test]
    fn frames_go_out_a_little_ahead_from_a_key_frame() {
        let log = Log::default();
        let mut feed = Feed::new(Box::new(log.clone()));
        let mut b = buffer();
        feed.seek(1.5);
        log.0.borrow_mut().clear();
        feed.feed(&mut [(7, &mut b.tracks[0])], false).unwrap();
        let l = log.0.borrow().clone();
        assert_eq!(l[0], "configure 1 1280x720");
        assert_eq!(l[1], "push 1 1.000 key");
        // Up to 1.5 + 2 seconds.
        assert_eq!(l.last().unwrap(), "push 1 3.500");
        log.0.borrow_mut().clear();
        *log.1.borrow_mut() = 3.0;
        feed.feed(&mut [(7, &mut b.tracks[0])], true).unwrap();
        assert_eq!(
            log.0.borrow().join(" | "),
            "push 1 3.600 | push 1 3.700 | push 1 3.800 | push 1 3.900 | end"
        );
    }

    #[test]
    fn a_change_to_frames_handed_over_starts_over() {
        let log = Log::default();
        let mut feed = Feed::new(Box::new(log.clone()));
        let mut b = buffer();
        feed.feed(&mut [(7, &mut b.tracks[0])], false).unwrap();
        b.tracks[0].take_changed();
        // Taken out behind the clock: nothing to do.
        *log.1.borrow_mut() = 1.2;
        b.remove_range(0.0, 0.5);
        log.0.borrow_mut().clear();
        feed.feed(&mut [(7, &mut b.tracks[0])], false).unwrap();
        assert!(!log.0.borrow().iter().any(|l| l.starts_with("flush")));
        // Taken out ahead, where frames were handed over: start over.
        b.remove_range(2.0, 2.5);
        log.0.borrow_mut().clear();
        feed.feed(&mut [(7, &mut b.tracks[0])], false).unwrap();
        let l = log.0.borrow().clone();
        assert_eq!(l[0], "flush 1.2");
        assert_eq!(l[1], "push 1 1.000 key");
    }

    #[test]
    fn nothing_at_the_position_waits() {
        let log = Log::default();
        let mut feed = Feed::new(Box::new(log.clone()));
        let mut b = buffer();
        feed.seek(10.0);
        log.0.borrow_mut().clear();
        feed.feed(&mut [(7, &mut b.tracks[0])], true).unwrap();
        // Nothing lies at 10 s: it waits, and the end is not reached.
        assert!(log.0.borrow().is_empty());
    }
}
