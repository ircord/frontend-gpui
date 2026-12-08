//! AAC-LC through Symphonia's decoder.

use symphonia_codec_aac::AacDecoder;
use symphonia_core::audio::SampleBuffer;
use symphonia_core::codecs::{CODEC_TYPE_AAC, CodecParameters, Decoder as _, DecoderOptions};
use symphonia_core::formats::Packet;

pub struct Decoder {
    inner: AacDecoder,
    rate: u32,
    channels: u16,
    buffer: Option<SampleBuffer<f32>>,
}

impl Decoder {
    /// A decoder for the stream `config` (an `AudioSpecificConfig`)
    /// describes. Only AAC-LC, mono or stereo, is taken.
    pub fn new(config: &[u8]) -> Result<Self, String> {
        let (rate, channels) = audio_specific_config(config)?;
        let mut params = CodecParameters::new();
        params.for_codec(CODEC_TYPE_AAC);
        params.extra_data = Some(config.into());
        let inner = AacDecoder::try_new(&params, &DecoderOptions::default())
            .map_err(|e| format!("AAC: {e}"))?;
        Ok(Self {
            inner,
            rate,
            channels,
            buffer: None,
        })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// One access unit's samples, interleaved.
    pub fn decode(&mut self, unit: &[u8]) -> Result<&[f32], String> {
        let packet = Packet::new_from_slice(0, 0, 1024, unit);
        let decoded = self
            .inner
            .decode(&packet)
            .map_err(|e| format!("AAC: the access unit does not decode ({e})"))?;
        let spec = *decoded.spec();
        let frames = decoded.capacity() as u64;
        let buffer = self
            .buffer
            .get_or_insert_with(|| SampleBuffer::new(frames, spec));
        buffer.copy_interleaved_ref(decoded);
        Ok(buffer.samples())
    }

    /// Forget the previous access units: after a seek.
    pub fn flush(&mut self) {
        self.inner.reset();
    }
}

const RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// The sample rate and channel count of an `AudioSpecificConfig` (ISO/IEC
/// 14496-3, 1.6.2.1), if it is AAC-LC (object type 2) in mono or stereo.
pub fn audio_specific_config(config: &[u8]) -> Result<(u32, u16), String> {
    if config.len() < 2 {
        return Err("AAC: no AudioSpecificConfig".into());
    }
    let bits = u16::from_be_bytes([config[0], config[1]]);
    let object = bits >> 11;
    let index = ((bits >> 7) & 0xf) as usize;
    let channels = (bits >> 3) & 0xf;
    if object != 2 {
        return Err(format!("AAC: object type {object} is not AAC-LC"));
    }
    let rate = *RATES
        .get(index)
        .ok_or_else(|| "AAC: an explicit sample rate is not taken".to_string())?;
    if !(1..=2).contains(&channels) {
        return Err(format!("AAC: {channels} channels are not taken"));
    }
    Ok((rate, channels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata;

    /// FFmpeg's AAC encoder's 440 Hz comes back as 440 Hz, in stereo.
    #[test]
    fn decodes_a_tone() {
        let (config, units) = testdata::adts("sine-440.aac");
        let mut decoder = Decoder::new(&config).unwrap();
        assert_eq!((decoder.rate(), decoder.channels()), (44_100, 2));
        let mut left: Vec<f32> = Vec::new();
        for u in &units {
            let pcm = decoder.decode(&u.data).unwrap();
            assert_eq!(pcm.len(), 2048);
            left.extend(pcm.iter().step_by(2));
        }
        // Past the encoder's start-up.
        let steady = &left[4096..];
        let peak = steady.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.2 && peak < 1.0, "peak {peak}");
        assert_eq!(
            testdata::tone(steady, 44_100, &[220.0, 440.0, 880.0, 1000.0]),
            440.0
        );
        decoder.flush();
        assert!(decoder.decode(&units[3].data).is_ok());
    }

    #[test]
    fn reads_the_audio_specific_config() {
        // YouTube's itag 140: AAC-LC, 44.1 kHz, stereo.
        assert_eq!(audio_specific_config(&[0x12, 0x10]), Ok((44_100, 2)));
        // 48 kHz mono.
        assert_eq!(audio_specific_config(&[0x11, 0x88]), Ok((48_000, 1)));
        // HE-AAC (object type 5) is not taken.
        assert!(audio_specific_config(&[0x2b, 0x92]).is_err());
        assert!(audio_specific_config(&[0x12]).is_err());
    }
}
