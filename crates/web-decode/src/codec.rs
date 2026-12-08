//! One face for the video decoders and one for the audio decoders.

use crate::picture::Yuv;
use crate::track::{Codec, Track};
use crate::{aac, av1, opus, vp9};

pub enum VideoDecoder {
    Av1(av1::Decoder),
    Vp9(Box<vp9::Decoder>),
}

pub enum Picture {
    Av1(av1::Picture),
    Vp9(vp9::Picture),
}

impl VideoDecoder {
    pub fn new(track: &Track, threads: usize) -> Result<Self, String> {
        match track.codec {
            // The sequence header comes with every key frame (MP4's and
            // WebM's AV1 bindings require it there), so `av1C` is not read.
            Codec::Av1 => Ok(Self::Av1(av1::Decoder::new(threads)?)),
            Codec::Vp9 => Ok(Self::Vp9(Box::new(vp9::Decoder::new()))),
            c => Err(format!("{c:?} is not a video codec")),
        }
    }

    /// One coded frame, presented at `pts` microseconds.
    pub fn send(&mut self, data: &[u8], pts: i64) -> Result<(), String> {
        match self {
            Self::Av1(d) => d.send(data, pts),
            Self::Vp9(d) => d.send(data, pts),
        }
    }

    pub fn picture(&mut self) -> Result<Option<Picture>, String> {
        match self {
            Self::Av1(d) => Ok(d.picture()?.map(Picture::Av1)),
            Self::Vp9(d) => Ok(d.picture().map(Picture::Vp9)),
        }
    }

    pub fn flush(&mut self) {
        match self {
            Self::Av1(d) => d.flush(),
            Self::Vp9(d) => d.flush(),
        }
    }
}

impl Picture {
    pub fn pts(&self) -> i64 {
        match self {
            Self::Av1(p) => p.pts(),
            Self::Vp9(p) => p.pts(),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Av1(p) => p.size(),
            Self::Vp9(p) => p.size(),
        }
    }

    pub fn yuv(&self) -> Option<Yuv<'_>> {
        match self {
            Self::Av1(p) => p.yuv(),
            Self::Vp9(p) => p.yuv(),
        }
    }
}

pub enum AudioDecoder {
    Opus(Box<opus::Decoder>),
    Aac(Box<aac::Decoder>),
}

impl AudioDecoder {
    pub fn new(track: &Track) -> Result<Self, String> {
        match track.codec {
            Codec::Opus => {
                let head = opus::head(&track.config, track.channels)?;
                Ok(Self::Opus(Box::new(opus::Decoder::new(head)?)))
            }
            Codec::Aac => Ok(Self::Aac(Box::new(aac::Decoder::new(&track.config)?))),
            c => Err(format!("{c:?} is not an audio codec")),
        }
    }

    pub fn rate(&self) -> u32 {
        match self {
            Self::Opus(_) => opus::RATE,
            Self::Aac(d) => d.rate(),
        }
    }

    pub fn channels(&self) -> u16 {
        match self {
            Self::Opus(d) => d.channels(),
            Self::Aac(d) => d.channels(),
        }
    }

    /// Frames to leave out at the very start of the stream (Opus's
    /// pre-skip).
    pub fn pre_skip(&self) -> usize {
        match self {
            Self::Opus(d) => d.pre_skip() as usize,
            Self::Aac(_) => 0,
        }
    }

    /// One packet's samples, interleaved.
    pub fn decode(&mut self, data: &[u8]) -> Result<&[f32], String> {
        match self {
            Self::Opus(d) => d.decode(data),
            Self::Aac(d) => d.decode(data),
        }
    }

    pub fn flush(&mut self) {
        match self {
            Self::Opus(d) => d.flush(),
            Self::Aac(d) => d.flush(),
        }
    }
}
