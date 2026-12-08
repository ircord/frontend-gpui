//! How fast this machine decodes a stream, to check the promise of
//! [`crate::support`] (1080p at 30 frames on the processor):
//!
//! ```text
//! IRCORD_DECODE_BENCH=/path/to/1080p.ivf cargo xtask shell -- \
//!     cargo test --release -p ircord-web-decode bench -- --ignored --nocapture
//! ```
//!
//! The stream is AV1 or VP9 in IVF. It decodes the whole stream on 1, 2, 4
//! and 8 threads (VP9 once: its decoder has one), and times the conversion
//! of a picture to BGRA at 640 × 360 and at its own size. Besides the mean
//! it prints the slowest frame and the slowest six in a row: the player
//! keeps six pictures ahead, so those decide whether playback stutters.

use std::time::{Duration, Instant};

use crate::codec::VideoDecoder;
use crate::picture;
use crate::testdata;
use crate::track::{Codec, Track};

#[test]
#[ignore = "a measurement: IRCORD_DECODE_BENCH names an IVF file"]
fn bench() {
    let path = std::env::var("IRCORD_DECODE_BENCH").expect("IRCORD_DECODE_BENCH");
    let (fourcc, frames) = testdata::ivf_bytes(&std::fs::read(&path).expect("the stream"));
    let codec = match &fourcc {
        b"AV01" => Codec::Av1,
        b"VP90" => Codec::Vp9,
        other => panic!("{} is neither AV1 nor VP9", String::from_utf8_lossy(other)),
    };
    let span = frames.last().unwrap().pts - frames[0].pts + frames.last().unwrap().duration;
    let bytes: usize = frames.iter().map(|f| f.data.len()).sum();
    println!(
        "{path}: {codec:?}, {} frames, {:.1} s, {:.0} kbit/s",
        frames.len(),
        span,
        bytes as f64 * 8.0 / span / 1000.0
    );
    let threads: &[usize] = if codec == Codec::Av1 {
        &[1, 2, 4, 8]
    } else {
        &[1]
    };
    for &n in threads {
        let mut d = VideoDecoder::new(&Track::new(codec, Vec::new()), n).unwrap();
        let started = Instant::now();
        let mut pictures = 0;
        let mut size = (0, 0);
        let mut each = Vec::with_capacity(frames.len());
        for (i, f) in frames.iter().enumerate() {
            let frame_started = Instant::now();
            d.send(&f.data, i as i64).unwrap();
            while let Some(p) = d.picture().unwrap() {
                size = p.size();
                pictures += 1;
            }
            each.push(frame_started.elapsed());
        }
        while let Some(p) = d.picture().unwrap() {
            size = p.size();
            pictures += 1;
        }
        let took = started.elapsed().as_secs_f64();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let worst = each.iter().copied().max().unwrap_or_default();
        let worst_six = each
            .windows(6)
            .map(|w| w.iter().sum::<Duration>())
            .max()
            .unwrap_or_default();
        println!(
            "  {n} thread(s): {pictures} pictures of {}x{} in {took:.2} s = {:.1} a second; \
             slowest frame {:.1} ms, slowest six {:.1} ms",
            size.0,
            size.1,
            pictures as f64 / took,
            ms(worst),
            ms(worst_six)
        );
    }
    let mut d = VideoDecoder::new(&Track::new(codec, Vec::new()), 1).unwrap();
    d.send(&frames[0].data, 0).unwrap();
    let p = std::iter::from_fn(|| d.picture().unwrap()).next().unwrap();
    let (w, h) = p.size();
    for (bw, bh) in [(640, 360), (w, h)] {
        let yuv = p.yuv().unwrap();
        let (ow, oh) = picture::fit(w, h, bw, bh);
        let times: Vec<f64> = (0..20)
            .map(|_| {
                let started = Instant::now();
                std::hint::black_box(picture::to_bgra(&yuv, ow, oh));
                started.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let most = times.iter().copied().fold(0.0, f64::max);
        println!("  to BGRA at {ow}x{oh}: {mean:.1} ms, at most {most:.1} ms");
    }
}
