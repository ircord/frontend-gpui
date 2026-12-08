//! The test streams in `tests/data` (see the README there), read into
//! coded frames as a source buffer would give them.

use std::sync::{Arc, Mutex, MutexGuard};

use crate::track::Sample;

/// Held by every test that opens an AV1 decoder, so only one decodes at a
/// time. Two at once on a few processors trip rav1d's own debug check on
/// its worker threads (an overlap in its CDEF buffers, `disjoint_mut.rs`),
/// which aborts the whole test binary; release builds carry no such check.
pub fn one_av1_decoder() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn read(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The frames of an IVF file in `tests/data`, with their times in seconds.
pub fn ivf(name: &str) -> Vec<Sample> {
    ivf_bytes(&read(name)).1
}

/// The codec's four letters and the frames of an IVF file.
pub fn ivf_bytes(data: &[u8]) -> ([u8; 4], Vec<Sample>) {
    assert_eq!(&data[..4], b"DKIF", "not IVF");
    let le32 = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
    let header = u16::from_le_bytes([data[6], data[7]]) as usize;
    let (rate, scale) = (le32(16) as f64, le32(20) as f64);
    let tick = scale / rate;
    let mut out: Vec<Sample> = Vec::new();
    let mut at = header;
    while at + 12 <= data.len() {
        let size = le32(at) as usize;
        let pts = u64::from_le_bytes(data[at + 4..at + 12].try_into().unwrap()) as f64 * tick;
        let frame = &data[at + 12..at + 12 + size];
        if let Some(last) = out.last_mut() {
            last.duration = pts - last.pts;
        }
        out.push(Sample {
            pts,
            duration: 1.0 / 30.0,
            key: out.is_empty(),
            data: Arc::from(frame),
        });
        at += 12 + size;
    }
    (data[8..12].try_into().unwrap(), out)
}

/// The access units of an ADTS file, without their headers, and the
/// `AudioSpecificConfig` the first header amounts to.
pub fn adts(name: &str) -> (Vec<u8>, Vec<Sample>) {
    let data = read(name);
    let mut out = Vec::new();
    let mut at = 0;
    let mut config = Vec::new();
    let mut pts = 0.0;
    while at + 7 <= data.len() {
        let h = &data[at..];
        assert_eq!((h[0], h[1] & 0xf6), (0xff, 0xf0), "an ADTS header");
        let object = (h[2] >> 6) + 1;
        let rate_index = (h[2] >> 2) & 0xf;
        let channels = ((h[2] & 1) << 2) | (h[3] >> 6);
        let length = (((h[3] & 3) as usize) << 11) | ((h[4] as usize) << 3) | (h[5] as usize >> 5);
        let header = if h[1] & 1 == 1 { 7 } else { 9 };
        let rate = [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000][rate_index as usize];
        if config.is_empty() {
            config =
                (((object as u16) << 11) | ((rate_index as u16) << 7) | ((channels as u16) << 3))
                    .to_be_bytes()
                    .to_vec();
        }
        out.push(Sample {
            pts,
            duration: 1024.0 / rate as f64,
            key: true,
            data: Arc::from(&data[at + header..at + length]),
        });
        pts += 1024.0 / rate as f64;
        at += length;
    }
    (config, out)
}

/// The strongest frequency among `candidates` in mono `samples` at `rate`.
pub fn tone(samples: &[f32], rate: u32, candidates: &[f64]) -> f64 {
    let power = |f: f64| {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, s) in samples.iter().enumerate() {
            let a = std::f64::consts::TAU * f * i as f64 / rate as f64;
            re += *s as f64 * a.cos();
            im += *s as f64 * a.sin();
        }
        re * re + im * im
    };
    *candidates
        .iter()
        .max_by(|a, b| power(**a).total_cmp(&power(**b)))
        .unwrap()
}
