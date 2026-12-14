//! The sound itself, without devices or the network: what the microphone's
//! samples go through on their way to the room, and how the room's voices
//! are mixed for the speaker.
//!
//! Everything runs at [`RATE`], mono, in frames of [`FRAME`] samples (10 ms),
//! the unit WebRTC's audio processing and RNNoise both work in. The devices
//! (`sound.rs`) convert their own rate and channels to and from this.
//!
//! The microphone's path, as the web client's: WebRTC's audio processing
//! (echo cancellation, automatic gain, its own noise suppression for
//! "Standard"), then RNNoise for "Enhanced", then the gain set in Settings.

use std::collections::{HashMap, VecDeque};

use ircord_client::voice::{AudioSettings, NoiseSuppression};
use livekit::webrtc::native::apm::AudioProcessingModule;

/// The rate everything here runs at.
pub const RATE: u32 = 48_000;

/// One frame: 10 ms at [`RATE`].
pub const FRAME: usize = (RATE / 100) as usize;

/// Turns a stream at one rate into a stream at another, by straight lines
/// between neighbouring samples: plenty for speech, and cheap.
#[derive(Debug, Clone)]
pub struct Resampler {
    /// Input samples per output sample.
    step: f64,
    /// Where the next output sample lies, counted in input samples from the
    /// start of the next input (`-1.0` is `previous`).
    position: f64,
    previous: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self {
            step: from as f64 / to as f64,
            position: 0.0,
            previous: 0.0,
        }
    }

    /// Whether this changes nothing.
    pub fn is_identity(&self) -> bool {
        self.step == 1.0
    }

    /// Resample `input`, appending to `output`.
    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if self.is_identity() {
            output.extend_from_slice(input);
            return;
        }
        let last = input.len() as f64 - 1.0;
        while self.position < last {
            let floor = self.position.floor();
            let i = floor as isize;
            let a = if i < 0 {
                self.previous
            } else {
                input[i as usize]
            };
            let b = input[(i + 1) as usize];
            let t = (self.position - floor) as f32;
            output.push(a + (b - a) * t);
            self.position += self.step;
        }
        self.position -= input.len() as f64;
        self.previous = input[input.len() - 1];
    }
}

/// Cuts a stream into [`FRAME`]s.
#[derive(Debug, Default)]
pub struct Framer {
    pending: Vec<f32>,
}

impl Framer {
    /// Add `samples`; `frame` runs for every whole frame there now is.
    pub fn push(&mut self, samples: &[f32], mut frame: impl FnMut(&[f32])) {
        self.pending.extend_from_slice(samples);
        let whole = self.pending.len() / FRAME * FRAME;
        for chunk in self.pending[..whole].as_chunks::<FRAME>().0 {
            frame(chunk);
        }
        self.pending.drain(..whole);
    }
}

/// `samples` (any number of channels, interleaved) as one channel.
pub fn mono(samples: &[f32], channels: usize, out: &mut Vec<f32>) {
    if channels <= 1 {
        out.extend_from_slice(samples);
        return;
    }
    out.extend(
        samples
            .chunks_exact(channels)
            .map(|c| c.iter().sum::<f32>() / channels as f32),
    );
}

/// A sample in `-1.0..=1.0` as 16 bits.
pub fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16
}

pub fn to_f32(sample: i16) -> f32 {
    sample as f32 / i16::MAX as f32
}

/// Scale `frame` to `percent`, clipping what would overflow.
pub fn gain(frame: &mut [i16], percent: u16) {
    if percent == 100 {
        return;
    }
    let factor = percent as f32 / 100.0;
    for s in frame {
        *s = (*s as f32 * factor)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    }
}

/// The microphone's processing for one call or test, as `settings` ask.
pub struct Processor {
    apm: Option<AudioProcessingModule>,
    rnnoise: Option<Box<nnnoiseless::DenoiseState<'static>>>,
    gain: u16,
    /// RNNoise's buffers, kept between frames.
    scratch: (Vec<f32>, Vec<f32>),
}

impl Processor {
    pub fn new(settings: &AudioSettings) -> Self {
        let standard = settings.noise_suppression == NoiseSuppression::Standard;
        let apm = (settings.echo_cancellation || settings.auto_gain || standard).then(|| {
            AudioProcessingModule::new(
                settings.echo_cancellation,
                settings.auto_gain,
                true,
                standard,
            )
        });
        let rnnoise = (settings.noise_suppression == NoiseSuppression::Enhanced)
            .then(nnnoiseless::DenoiseState::new);
        Self {
            apm,
            rnnoise,
            gain: settings.gain,
            scratch: (vec![0.0; FRAME], vec![0.0; FRAME]),
        }
    }

    /// Process one microphone frame in place.
    pub fn capture(&mut self, frame: &mut [i16]) {
        debug_assert_eq!(frame.len(), FRAME);
        if let Some(apm) = &mut self.apm
            && let Err(e) = apm.process_stream(frame, RATE as i32, 1)
        {
            log::debug!("voice: audio processing: {}", e.message);
        }
        if let Some(rnnoise) = &mut self.rnnoise {
            let (input, output) = &mut self.scratch;
            // RNNoise takes samples at 16-bit scale.
            for (i, s) in input.iter_mut().zip(frame.iter()) {
                *i = *s as f32;
            }
            rnnoise.process_frame(output, input);
            for (s, o) in frame.iter_mut().zip(output.iter()) {
                *s = o.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            }
        }
        gain(frame, self.gain);
    }

    /// The speaker is about to play `frame`: echo cancellation listens.
    pub fn playing(&mut self, frame: &mut [i16]) {
        if let Some(apm) = &mut self.apm
            && let Err(e) = apm.process_reverse_stream(frame, RATE as i32, 1)
        {
            log::debug!("voice: audio processing (speaker): {}", e.message);
        }
    }
}

/// How much a voice may queue up before its oldest samples are dropped, so
/// a stall never turns into lasting delay: 200 ms.
const MAX_QUEUED: usize = FRAME * 20;

/// What a voice queues before it starts to play, against network jitter.
const START_AFTER: usize = FRAME * 2;

#[derive(Default)]
struct Voice {
    queue: VecDeque<i16>,
    playing: bool,
}

/// The room's voices, each at its own volume, mixed for the speaker.
#[derive(Default)]
pub struct Mixer {
    voices: HashMap<String, Voice>,
    /// Each voice's volume, kept apart so it can be set before the voice's
    /// first samples arrive.
    volumes: HashMap<String, f32>,
    deafened: bool,
}

impl Mixer {
    /// Queue `samples` of `id`'s voice.
    pub fn push(&mut self, id: &str, samples: &[i16]) {
        let voice = self.voices.entry(id.to_string()).or_default();
        voice.queue.extend(samples);
        if voice.queue.len() > MAX_QUEUED {
            let extra = voice.queue.len() - MAX_QUEUED;
            voice.queue.drain(..extra);
        }
        if voice.queue.len() >= START_AFTER {
            voice.playing = true;
        }
    }

    /// `id` left: stop playing it.
    pub fn remove(&mut self, id: &str) {
        self.voices.remove(id);
        self.volumes.remove(id);
    }

    /// Play `id` at `volume` percent (100 until set).
    pub fn set_volume(&mut self, id: &str, volume: u16) {
        self.volumes.insert(id.to_string(), volume as f32 / 100.0);
    }

    pub fn set_deafened(&mut self, deafened: bool) {
        self.deafened = deafened;
    }

    /// The next `out.len()` samples of the mix. Queues drain while deafened,
    /// so undeafening does not replay the past.
    pub fn mix(&mut self, out: &mut [i16]) {
        let mut sum = vec![0f32; out.len()];
        for (id, voice) in self.voices.iter_mut() {
            if !voice.playing {
                continue;
            }
            let volume = self.volumes.get(id).copied().unwrap_or(1.0);
            for slot in sum.iter_mut() {
                match voice.queue.pop_front() {
                    Some(s) => *slot += s as f32 * volume,
                    None => {
                        // Ran dry: wait to queue up again.
                        voice.playing = false;
                        break;
                    }
                }
            }
        }
        for (o, s) in out.iter_mut().zip(sum) {
            *o = if self.deafened {
                0
            } else {
                s.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_the_duration_and_the_shape() {
        let mut up = Resampler::new(44_100, RATE);
        let ramp: Vec<f32> = (0..441).map(|i| i as f32 / 441.0).collect();
        let mut out = Vec::new();
        // In pieces, as a device hands them over.
        for piece in ramp.chunks(100) {
            up.process(piece, &mut out);
        }
        assert!((out.len() as i64 - 480).abs() <= 2, "{}", out.len());
        // Still a ramp: rising, from 0 towards 1.
        assert!(out.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(out[0], 0.0);

        let mut same = Resampler::new(RATE, RATE);
        let mut out = Vec::new();
        same.process(&[0.5, 0.25], &mut out);
        assert_eq!(out, [0.5, 0.25]);

        let mut down = Resampler::new(RATE, 16_000);
        let mut out = Vec::new();
        down.process(&vec![0.1; 4800], &mut out);
        assert!((out.len() as i64 - 1600).abs() <= 1);
        assert!(out.iter().all(|s| (s - 0.1).abs() < 1e-6));
    }

    #[test]
    fn frames_are_whole_and_nothing_is_lost() {
        let mut framer = Framer::default();
        let mut frames = Vec::new();
        framer.push(&vec![1.0; 700], |f| frames.push(f.to_vec()));
        assert_eq!(frames.len(), 1);
        framer.push(&vec![2.0; 300], |f| frames.push(f.to_vec()));
        assert_eq!(frames.len(), 2);
        assert!(frames.iter().all(|f| f.len() == FRAME));
        assert_eq!(frames[1][219], 1.0);
        assert_eq!(frames[1][220], 2.0);
    }

    #[test]
    fn channels_are_mixed_down() {
        let mut out = Vec::new();
        mono(&[1.0, 0.0, 0.5, 0.5], 2, &mut out);
        assert_eq!(out, [0.5, 0.5]);
    }

    #[test]
    fn gain_scales_and_clips() {
        let mut frame = [1000, -1000, 30_000];
        gain(&mut frame, 200);
        assert_eq!(frame, [2000, -2000, i16::MAX]);
        gain(&mut frame, 0);
        assert_eq!(frame, [0, 0, 0]);
        let mut frame = [123];
        gain(&mut frame, 100);
        assert_eq!(frame, [123]);
        assert_eq!(to_i16(2.0), i16::MAX);
        assert_eq!(to_i16(0.0), 0);
    }

    #[test]
    fn each_voice_plays_at_its_own_volume() {
        let mut mixer = Mixer::default();
        // Set before the voice's first samples.
        mixer.set_volume("bob", 50);
        mixer.push("ann", &[1000; START_AFTER]);
        mixer.push("bob", &[1000; START_AFTER]);
        let mut out = [0i16; 4];
        mixer.mix(&mut out);
        assert_eq!(out, [1500; 4]);
        mixer.set_volume("bob", 200);
        mixer.mix(&mut out);
        assert_eq!(out, [3000; 4]);
        mixer.set_deafened(true);
        mixer.mix(&mut out);
        assert_eq!(out, [0; 4], "deafened");
        mixer.set_deafened(false);
        mixer.remove("bob");
        mixer.mix(&mut out);
        assert_eq!(out, [1000; 4]);
    }

    #[test]
    fn a_voice_waits_to_queue_up_and_never_lags_far() {
        let mut mixer = Mixer::default();
        mixer.push("ann", &[1000; FRAME]);
        let mut out = [0i16; 4];
        mixer.mix(&mut out);
        assert_eq!(out, [0; 4], "not enough queued yet");
        mixer.push("ann", &vec![7; MAX_QUEUED * 3]);
        mixer.mix(&mut out);
        assert_eq!(out, [7; 4], "the oldest samples were dropped");
        // Running dry plays silence, then waits again.
        let mut long = vec![0i16; MAX_QUEUED + 10];
        mixer.mix(&mut long);
        assert_eq!(long[long.len() - 1], 0);
        mixer.push("ann", &[5; FRAME]);
        mixer.mix(&mut out);
        assert_eq!(out, [0; 4]);
    }

    #[test]
    fn enhanced_noise_suppression_runs_rnnoise_on_each_frame() {
        let settings = AudioSettings {
            echo_cancellation: false,
            auto_gain: false,
            noise_suppression: NoiseSuppression::Enhanced,
            ..AudioSettings::default()
        };
        let mut processor = Processor::new(&settings);
        let mut direct = nnnoiseless::DenoiseState::new();
        // Steady noise from a fixed generator, at a level RNNoise takes for
        // noise (it is trained on speech in noise, so its verdict on
        // synthetic noise depends on the level).
        let mut x = 0x9E37_79B9u32;
        let mut energy_in = 0f64;
        let mut energy_out = 0f64;
        for n in 0..300 {
            let mut frame = [0i16; FRAME];
            for s in frame.iter_mut() {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                *s = ((x as f32 / u32::MAX as f32 * 2.0 - 1.0) * 1000.0) as i16;
            }
            let input: Vec<f32> = frame.iter().map(|s| *s as f32).collect();
            let mut expected = [0f32; FRAME];
            direct.process_frame(&mut expected, &input);
            processor.capture(&mut frame);
            for (got, want) in frame.iter().zip(expected) {
                assert_eq!(*got, want.round() as i16, "frame {n}");
            }
            if n >= 150 {
                energy_in += input.iter().map(|s| (*s as f64).powi(2)).sum::<f64>();
                energy_out += frame.iter().map(|s| (*s as f64).powi(2)).sum::<f64>();
            }
        }
        assert!(
            energy_out < energy_in / 4.0,
            "RNNoise took out most of the noise ({energy_out} of {energy_in})"
        );
    }

    #[test]
    fn processing_off_only_applies_gain() {
        let settings = AudioSettings {
            echo_cancellation: false,
            auto_gain: false,
            noise_suppression: NoiseSuppression::Off,
            gain: 50,
            ..AudioSettings::default()
        };
        let mut processor = Processor::new(&settings);
        let mut frame = [400i16; FRAME];
        processor.capture(&mut frame);
        assert!(frame.iter().all(|s| *s == 200));
    }
}
