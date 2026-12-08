//! Opus through `opus-pure`, a decoder in Rust.

use opus_pure::OpusDecoder;

/// Opus always decodes to 48 kHz here.
pub const RATE: u32 = 48_000;
/// The longest packet: 120 ms at 48 kHz.
const MAX_FRAME: usize = 5_760;

/// What an Opus track's setup says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    pub channels: u16,
    /// Samples (at 48 kHz) the encoder put before the audio.
    pub pre_skip: u16,
    /// Gain to apply, in 1/256 dB.
    pub gain: i16,
}

/// Reads WebM's `CodecPrivate` (an `OpusHead`, RFC 7845 5.1, little-endian)
/// or MP4's `dOps` body (the same fields, big-endian, without the magic and
/// with version 0). Only mapping family 0 (mono or stereo) is taken.
pub fn head(config: &[u8], channels: u16) -> Result<Head, String> {
    if config.is_empty() {
        // No setup at all: what the container says, stereo by default.
        return Ok(Head {
            channels: if channels == 1 { 1 } else { 2 },
            pre_skip: 0,
            gain: 0,
        });
    }
    let (fields, le) = match config.strip_prefix(b"OpusHead") {
        Some(rest) => (rest, true),
        None => (config, false),
    };
    if fields.len() < 11 {
        return Err("Opus: the setup is too short".into());
    }
    let u16_at = |i: usize| {
        let b = [fields[i], fields[i + 1]];
        if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let channels = fields[1] as u16;
    let mapping = fields[10];
    if mapping != 0 || !(1..=2).contains(&channels) {
        return Err(format!(
            "Opus: {channels} channels in mapping family {mapping} are not taken"
        ));
    }
    Ok(Head {
        channels,
        pre_skip: u16_at(2),
        gain: u16_at(8) as i16,
    })
}

pub struct Decoder {
    inner: OpusDecoder,
    head: Head,
    gain: f32,
    buffer: Vec<f32>,
}

impl Decoder {
    pub fn new(head: Head) -> Result<Self, String> {
        let inner = OpusDecoder::new(RATE as i32, head.channels as usize)
            .map_err(|e| format!("Opus: {e}"))?;
        Ok(Self {
            inner,
            head,
            gain: 10f32.powf(head.gain as f32 / 256.0 / 20.0),
            buffer: vec![0.0; MAX_FRAME * head.channels as usize],
        })
    }

    pub fn channels(&self) -> u16 {
        self.head.channels
    }

    pub fn pre_skip(&self) -> u16 {
        self.head.pre_skip
    }

    /// One packet's samples, interleaved.
    pub fn decode(&mut self, packet: &[u8]) -> Result<&[f32], String> {
        let n = self
            .inner
            .decode(packet, MAX_FRAME, &mut self.buffer)
            .map_err(|e| format!("Opus: the packet does not decode ({e})"))?;
        let out = &mut self.buffer[..n * self.head.channels as usize];
        if self.gain != 1.0 {
            for s in out.iter_mut() {
                *s *= self.gain;
            }
        }
        Ok(out)
    }

    /// Forget the previous packets: after a seek.
    pub fn flush(&mut self) {
        let _ = self.inner.reset_state();
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testdata;

    /// A tone encoded with `opus-pure`'s encoder, 20 ms packets, decodes
    /// back to the same tone.
    #[test]
    fn decodes_a_tone() {
        let packets = sine_packets(440.0, 25);
        let mut decoder = Decoder::new(Head {
            channels: 2,
            pre_skip: 312,
            gain: 0,
        })
        .unwrap();
        let mut left: Vec<f32> = Vec::new();
        for p in &packets {
            let pcm = decoder.decode(p).unwrap();
            assert_eq!(pcm.len(), 960 * 2);
            left.extend(pcm.iter().step_by(2));
        }
        let steady = &left[4800..];
        let peak = steady.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.2 && peak < 0.7, "peak {peak}");
        assert_eq!(testdata::tone(steady, RATE, &[220.0, 440.0, 880.0]), 440.0);
    }

    /// `count` 20 ms packets of a stereo sine at `hz`.
    pub fn sine_packets(hz: f64, count: usize) -> Vec<Vec<u8>> {
        let mut encoder =
            opus_pure::OpusEncoder::new(48_000, 2, opus_pure::Application::Audio).unwrap();
        let mut out = Vec::new();
        let mut buffer = vec![0u8; opus_pure::MAX_PACKET_BYTES];
        for p in 0..count {
            let pcm: Vec<f32> = (0..960)
                .flat_map(|i| {
                    let t = (p * 960 + i) as f64 / 48_000.0;
                    let s = (0.4 * (std::f64::consts::TAU * hz * t).sin()) as f32;
                    [s, s]
                })
                .collect();
            let n = encoder.encode(&pcm, 960, &mut buffer).unwrap();
            out.push(buffer[..n].to_vec());
        }
        out
    }

    #[test]
    fn reads_both_forms_of_the_setup() {
        // OpusHead: version 1, 2 channels, pre-skip 312, 48 kHz, gain 0,
        // family 0.
        let mut webm = b"OpusHead".to_vec();
        webm.extend([1, 2]);
        webm.extend(312u16.to_le_bytes());
        webm.extend(48_000u32.to_le_bytes());
        webm.extend(0i16.to_le_bytes());
        webm.push(0);
        assert_eq!(
            head(&webm, 0),
            Ok(Head {
                channels: 2,
                pre_skip: 312,
                gain: 0
            })
        );
        let mut dops = vec![0, 1];
        dops.extend(3840u16.to_be_bytes());
        dops.extend(48_000u32.to_be_bytes());
        dops.extend((-256i16).to_be_bytes());
        dops.push(0);
        assert_eq!(
            head(&dops, 0),
            Ok(Head {
                channels: 1,
                pre_skip: 3840,
                gain: -256
            })
        );
        let mut surround = webm.clone();
        surround[9] = 6;
        surround[18] = 1;
        assert!(head(&surround, 0).is_err());
    }
}
