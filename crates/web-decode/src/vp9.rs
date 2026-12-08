//! VP9 through `rusty_vp9`, a decoder in Rust.

use rusty_vp9::{DecodedFrame, Error, Vp9Decoder};

use crate::picture::{Chroma, Matrix, Yuv};

pub struct Decoder {
    inner: Vp9Decoder,
    /// The colour matrix and range the last key frame gave.
    colour: (Matrix, bool),
    ready: Vec<DecodedFrame>,
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            inner: Vp9Decoder::new(),
            colour: (Matrix::Bt601, false),
            ready: Vec::new(),
        }
    }

    /// Give the decoder one frame or superframe, presented at `pts`.
    pub fn send(&mut self, data: &[u8], pts: i64) -> Result<(), String> {
        if let Some(colour) = key_frame_colour(data) {
            self.colour = colour;
        }
        self.inner
            .push(data, Some(pts))
            .map_err(|e| format!("VP9: {e}"))?;
        loop {
            match self.inner.next_frame() {
                Ok(frame) => self.ready.push(frame),
                Err(Error::Again) | Err(Error::Eof) => return Ok(()),
                Err(e) => return Err(format!("VP9: the stream does not decode ({e})")),
            }
        }
    }

    /// The next picture, if one is ready.
    pub fn picture(&mut self) -> Option<Picture> {
        if self.ready.is_empty() {
            return None;
        }
        Some(Picture {
            frame: self.ready.remove(0),
            colour: self.colour,
        })
    }

    /// Forget everything: after a seek, decoding starts again at a key
    /// frame.
    pub fn flush(&mut self) {
        self.inner = Vp9Decoder::new();
        self.ready.clear();
    }
}

pub struct Picture {
    frame: DecodedFrame,
    colour: (Matrix, bool),
}

impl Picture {
    pub fn pts(&self) -> i64 {
        self.frame.pts.unwrap_or(0)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.frame.width, self.frame.height)
    }

    /// The planes, if they are 8-bit.
    pub fn yuv(&self) -> Option<Yuv<'_>> {
        let f = &self.frame;
        if f.bit_depth != 8 || f.planes.len() < 3 || f.strides.len() < 3 {
            return None;
        }
        let chroma = match (f.subsampling_x, f.subsampling_y) {
            (1, 1) => Chroma::Half,
            (1, 0) => Chroma::HalfWidth,
            _ => Chroma::Full,
        };
        Some(Yuv {
            width: f.width as usize,
            height: f.height as usize,
            y: &f.planes[0],
            y_stride: f.strides[0],
            u: &f.planes[1],
            v: &f.planes[2],
            uv_stride: f.strides[1],
            chroma,
            matrix: self.colour.0,
            full: self.colour.1,
        })
    }
}

/// The colour matrix and range a key frame's header names (VP9 bitstream
/// specification, 6.2 and 6.2.2), or `None` for any other frame.
fn key_frame_colour(data: &[u8]) -> Option<(Matrix, bool)> {
    let mut bits = Bits { data, at: 0 };
    if bits.read(2)? != 2 {
        return None;
    }
    let profile = bits.read(1)? | (bits.read(1)? << 1);
    if profile == 3 {
        bits.read(1)?;
    }
    // show_existing_frame, then frame_type (0: a key frame).
    if bits.read(1)? == 1 || bits.read(1)? != 0 {
        return None;
    }
    // show_frame, error_resilient_mode, the sync code.
    bits.read(2)?;
    if bits.read(24)? != 0x49_83_42 {
        return None;
    }
    if profile >= 2 {
        bits.read(1)?;
    }
    let matrix = match bits.read(3)? {
        2 => Matrix::Bt709,
        5 => Matrix::Bt2020,
        // Unknown, BT.601, SMPTE 170 and 240; sRGB is never sent here.
        _ => Matrix::Bt601,
    };
    let full = bits.read(1)? == 1;
    Some((matrix, full))
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            let byte = *self.data.get(self.at / 8)?;
            v = (v << 1) | u32::from((byte >> (7 - self.at % 8)) & 1);
            self.at += 1;
        }
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture;
    use crate::testdata;

    /// A stream libvpx made (GStreamer's `vp9enc`, a white ball moving on
    /// black, key frames every six) decodes whole, with its times, and
    /// looks like what was encoded.
    #[test]
    fn decodes_a_libvpx_stream() {
        let frames = testdata::ivf("vp9-176x144.ivf");
        assert_eq!(frames.len(), 12);
        let mut decoder = Decoder::new();
        let mut pictures = Vec::new();
        for (i, f) in frames.iter().enumerate() {
            decoder.send(&f.data, i as i64).unwrap();
            while let Some(p) = decoder.picture() {
                pictures.push(p);
            }
        }
        assert_eq!(pictures.len(), 12);
        for (i, p) in pictures.iter().enumerate() {
            assert_eq!(p.pts(), i as i64);
            assert_eq!(p.size(), (176, 144));
            let y = p.yuv().unwrap();
            let bgra = picture::to_bgra(&y, 176, 144);
            let bright = bgra.chunks(4).filter(|px| px[1] > 200).count();
            let dark = bgra.chunks(4).filter(|px| px[1] < 40).count();
            assert!(dark > 176 * 144 / 2, "frame {i}: mostly black ({dark})");
            assert!(bright > 50, "frame {i}: the ball ({bright})");
        }
        // A flush forgets the pictures inter frames refer to: the one after
        // the key frame at 6 gives nothing, the key frame decodes again.
        decoder.flush();
        let inter = decoder.send(&frames[7].data, 7);
        assert!(
            inter.is_err() || decoder.picture().is_none(),
            "an inter frame decoded after a flush"
        );
        decoder.flush();
        decoder.send(&frames[6].data, 6).unwrap();
        assert_eq!(decoder.picture().map(|p| p.pts()), Some(6));
    }

    #[test]
    fn a_key_frame_header_names_its_colour() {
        // Profile 0 key frame, shown, sync code, colour space 2 (BT.709),
        // video range.
        let mut bits = String::from("10" /* marker */);
        bits += "00"; // profile 0
        bits += "0"; // show_existing_frame
        bits += "0"; // key frame
        bits += "1"; // show_frame
        bits += "0"; // error_resilient_mode
        bits += "010010011000001101000010"; // sync code
        bits += "010"; // BT.709
        bits += "0"; // video range
        while bits.len() % 8 != 0 {
            bits.push('0');
        }
        let bytes: Vec<u8> = bits
            .as_bytes()
            .chunks(8)
            .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 2).unwrap())
            .collect();
        assert_eq!(key_frame_colour(&bytes), Some((Matrix::Bt709, false)));
        let mut inter = bytes.clone();
        inter[0] |= 0b0000_0100; // frame_type 1
        assert_eq!(key_frame_colour(&inter), None);
    }
}
