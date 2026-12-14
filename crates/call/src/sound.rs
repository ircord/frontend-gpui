//! The microphone and the speaker, through cpal: WASAPI on Windows,
//! CoreAudio on macOS, and on Linux PulseAudio (which PipeWire serves too)
//! where it runs, else ALSA.
//!
//! A device is remembered by cpal's device ID (`host:device`), which stays
//! the same while devices come and go. Each open stream lives on a thread of
//! its own (cpal's streams may not move between threads) until its handle
//! is dropped. Streams hand over and take [`dsp::RATE`] mono; the device's
//! own rate and channels are converted here.

use std::collections::VecDeque;
use std::str::FromStr;
use std::sync::mpsc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig, SupportedStreamConfig};
use ircord_client::voice::{Device, Devices, Recording};

use crate::dsp::{self, FRAME, RATE, Resampler};

fn host() -> cpal::Host {
    // With the PulseAudio host built in (Linux), cpal prefers it when a
    // server answers.
    cpal::default_host()
}

fn describe(device: &cpal::Device) -> Option<Device> {
    let id = device.id().ok()?.to_string();
    let name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| id.clone());
    Some(Device { id, name })
}

/// The microphones and speakers there are.
pub fn devices() -> Devices {
    let host = host();
    let list = |devices: Result<Vec<cpal::Device>, cpal::Error>| {
        devices
            .map(|d| d.iter().filter_map(describe).collect())
            .unwrap_or_else(|e| {
                log::warn!("voice: listing sound devices: {e}");
                Vec::new()
            })
    };
    Devices {
        microphones: list(host.input_devices().map(|d| d.collect())),
        speakers: list(host.output_devices().map(|d| d.collect())),
    }
}

/// The device `id` names, or the system's default when it names none or
/// one that is not there.
fn find(id: Option<&str>, input: bool) -> Option<cpal::Device> {
    let host = host();
    let chosen = id
        .and_then(|id| cpal::DeviceId::from_str(id).ok())
        .and_then(|id| host.device_by_id(&id));
    chosen.or_else(|| {
        if input {
            host.default_input_device()
        } else {
            host.default_output_device()
        }
    })
}

/// A configuration at [`RATE`] where the device offers one, else its own.
fn config(device: &cpal::Device, input: bool) -> Result<SupportedStreamConfig, String> {
    let ranges: Vec<_> = if input {
        device
            .supported_input_configs()
            .map(|c| c.collect())
            .unwrap_or_default()
    } else {
        device
            .supported_output_configs()
            .map(|c| c.collect())
            .unwrap_or_default()
    };
    let usable = |f: SampleFormat| {
        matches!(
            f,
            SampleFormat::F32 | SampleFormat::I16 | SampleFormat::I32 | SampleFormat::U16
        )
    };
    let at_rate = ranges
        .into_iter()
        .filter(|r| usable(r.sample_format()))
        .filter(|r| r.min_sample_rate() <= RATE && RATE <= r.max_sample_rate())
        // Fewer channels first: mono suits a voice.
        .min_by_key(|r| (r.channels(), r.sample_format() != SampleFormat::F32))
        .map(|r| r.with_sample_rate(RATE));
    match at_rate {
        Some(config) => Ok(config),
        None => if input {
            device.default_input_config()
        } else {
            device.default_output_config()
        }
        .map_err(|e| e.to_string()),
    }
}

/// An open stream; dropping it closes the device.
pub struct Stream {
    _stop: mpsc::Sender<()>,
}

/// Run `open` on a thread of its own and keep what it opens until the
/// handle is dropped.
fn hold(
    name: &str,
    open: impl FnOnce() -> Result<cpal::Stream, String> + Send + 'static,
) -> Result<Stream, String> {
    let (stop, stopped) = mpsc::channel::<()>();
    let (opened, result) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let stream = match open().and_then(|s| s.play().map(|()| s).map_err(|e| e.to_string()))
            {
                Ok(stream) => stream,
                Err(e) => {
                    let _ = opened.send(Err(e));
                    return;
                }
            };
            let _ = opened.send(Ok(()));
            // Until the handle is dropped.
            let _ = stopped.recv();
            drop(stream);
        })
        .map_err(|e| e.to_string())?;
    result
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| "the sound device did not answer".to_string())??;
    Ok(Stream { _stop: stop })
}

/// Record from the microphone `id` (`None`: the default). `sink` gets
/// [`RATE`] mono samples, on the device's thread.
pub fn open_input(
    id: Option<&str>,
    sink: impl FnMut(&[f32]) + Send + 'static,
) -> Result<Stream, String> {
    let id = id.map(str::to_string);
    hold("voice-microphone", move || {
        let device = find(id.as_deref(), true).ok_or("no microphone")?;
        let supported = config(&device, true)?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.config();
        match format {
            SampleFormat::F32 => input::<f32>(&device, config, sink),
            SampleFormat::I16 => input::<i16>(&device, config, sink),
            SampleFormat::I32 => input::<i32>(&device, config, sink),
            SampleFormat::U16 => input::<u16>(&device, config, sink),
            other => Err(format!("unsupported sample format {other}")),
        }
    })
}

fn input<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut sink: impl FnMut(&[f32]) + Send + 'static,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let mut resampler = Resampler::new(config.sample_rate, RATE);
    let (mut floats, mut single, mut out) = (Vec::new(), Vec::new(), Vec::new());
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| {
                floats.clear();
                floats.extend(data.iter().map(|s| f32::from_sample(*s)));
                single.clear();
                dsp::mono(&floats, channels, &mut single);
                out.clear();
                resampler.process(&single, &mut out);
                sink(&out);
            },
            |e| log::warn!("voice: microphone: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// Play to the speaker `id` (`None`: the default). `source` fills frames of
/// [`FRAME`] samples at [`RATE`], mono, on the device's thread.
pub fn open_output(
    id: Option<&str>,
    source: impl FnMut(&mut [i16]) + Send + 'static,
) -> Result<Stream, String> {
    let id = id.map(str::to_string);
    hold("voice-speaker", move || {
        let device = find(id.as_deref(), false).ok_or("no speaker")?;
        let supported = config(&device, false)?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.config();
        match format {
            SampleFormat::F32 => output::<f32>(&device, config, source),
            SampleFormat::I16 => output::<i16>(&device, config, source),
            SampleFormat::I32 => output::<i32>(&device, config, source),
            SampleFormat::U16 => output::<u16>(&device, config, source),
            other => Err(format!("unsupported sample format {other}")),
        }
    })
}

fn output<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut source: impl FnMut(&mut [i16]) + Send + 'static,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut resampler = Resampler::new(RATE, config.sample_rate);
    let mut pending: VecDeque<f32> = VecDeque::new();
    let (mut frame, mut floats, mut out) = ([0i16; FRAME], Vec::new(), Vec::new());
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _| {
                let wanted = data.len() / channels.max(1);
                while pending.len() < wanted {
                    source(&mut frame);
                    floats.clear();
                    floats.extend(frame.iter().map(|s| dsp::to_f32(*s)));
                    out.clear();
                    resampler.process(&floats, &mut out);
                    pending.extend(out.iter());
                }
                for slot in data.chunks_mut(channels.max(1)) {
                    let s = T::from_sample(pending.pop_front().unwrap_or(0.0));
                    slot.fill(s);
                }
            },
            |e| log::warn!("voice: speaker: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// Play `recording` once on the speaker `id`, in the background.
pub fn play(recording: &Recording, id: Option<&str>) {
    let samples = recording.samples.clone();
    let mut resampler = Resampler::new(recording.sample_rate, RATE);
    let mut at_rate = Vec::new();
    let floats: Vec<f32> = samples.iter().map(|s| dsp::to_f32(*s)).collect();
    resampler.process(&floats, &mut at_rate);
    let length = Duration::from_millis(at_rate.len() as u64 * 1000 / RATE as u64);
    let mut queue: VecDeque<i16> = at_rate.into_iter().map(dsp::to_i16).collect();
    let id = id.map(str::to_string);
    std::thread::spawn(move || {
        let stream = open_output(id.as_deref(), move |frame| {
            for s in frame.iter_mut() {
                *s = queue.pop_front().unwrap_or(0);
            }
        });
        match stream {
            Ok(stream) => {
                std::thread::sleep(length + Duration::from_millis(300));
                drop(stream);
            }
            Err(e) => log::warn!("voice: playing the microphone test: {e}"),
        }
    });
}
