//! AV1 through rav1d, the Rust port of dav1d, by its dav1d-shaped API.

use std::ffi::c_int;
use std::ptr::NonNull;

use rav1d::include::dav1d::data::Dav1dData;
use rav1d::include::dav1d::dav1d::{Dav1dContext, Dav1dSettings};
use rav1d::include::dav1d::headers::{
    DAV1D_MC_BT470BG, DAV1D_MC_BT601, DAV1D_MC_BT709, DAV1D_MC_BT2020_CL, DAV1D_MC_BT2020_NCL,
    DAV1D_MC_SMPTE240, DAV1D_PIXEL_LAYOUT_I400, DAV1D_PIXEL_LAYOUT_I420, DAV1D_PIXEL_LAYOUT_I422,
};
use rav1d::include::dav1d::picture::Dav1dPicture;
use rav1d::src::lib::{
    dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings, dav1d_flush,
    dav1d_get_picture, dav1d_open, dav1d_picture_unref, dav1d_send_data,
};

use crate::picture::{Chroma, Matrix, Yuv};

/// dav1d's "try again": `-EAGAIN`, as the C library of the target defines
/// it.
const AGAIN: c_int = -libc::EAGAIN;

pub struct Decoder {
    context: Option<Dav1dContext>,
    /// A temporal unit dav1d has not taken yet: it wants a picture taken
    /// out first.
    pending: Option<Dav1dData>,
}

impl Decoder {
    /// A decoder on `threads` threads (0: one per processor).
    pub fn new(threads: usize) -> Result<Self, String> {
        let mut settings = std::mem::MaybeUninit::<Dav1dSettings>::uninit();
        // SAFETY: `settings` is valid to write to, and written whole.
        let mut settings = unsafe {
            dav1d_default_settings(NonNull::new_unchecked(settings.as_mut_ptr()));
            settings.assume_init()
        };
        settings.n_threads = threads.min(256) as c_int;
        let mut context = None;
        // SAFETY: both pointers are valid for the call.
        let r = unsafe {
            dav1d_open(
                Some(NonNull::from(&mut context)),
                Some(NonNull::from(&mut settings)),
            )
        };
        if r.0 < 0 || context.is_none() {
            return Err(format!("AV1: the decoder did not open ({})", r.0));
        }
        Ok(Self {
            context,
            pending: None,
        })
    }

    /// Give the decoder one temporal unit, presented at `pts` (an opaque
    /// number given back with its picture). Take the pictures out with
    /// [`Decoder::picture`] before the next one.
    pub fn send(&mut self, unit: &[u8], pts: i64) -> Result<(), String> {
        if unit.is_empty() {
            return Ok(());
        }
        self.drop_pending();
        let mut data = Dav1dData::default();
        // SAFETY: `data` is valid to write to.
        let buffer = unsafe { dav1d_data_create(Some(NonNull::from(&mut data)), unit.len()) };
        if buffer.is_null() {
            return Err("AV1: no memory for a temporal unit".into());
        }
        // SAFETY: `buffer` holds `unit.len()` bytes that nothing else uses.
        unsafe { std::ptr::copy_nonoverlapping(unit.as_ptr(), buffer, unit.len()) };
        data.m.timestamp = pts;
        self.pending = Some(data);
        Ok(())
    }

    /// The next picture, if one is ready.
    pub fn picture(&mut self) -> Result<Option<Picture>, String> {
        loop {
            if let Some(data) = self.pending.as_mut() {
                // SAFETY: the context is open; `data` is valid to read and
                // write.
                let r = unsafe { dav1d_send_data(self.context, Some(NonNull::from(data))) };
                if r.0 == 0 {
                    // Taken whole: dav1d has released it.
                    if self.pending.as_ref().is_some_and(|d| d.sz == 0) {
                        self.pending = None;
                    }
                } else if r.0 != AGAIN {
                    self.drop_pending();
                    return Err(format!("AV1: the stream does not decode ({})", r.0));
                }
            }
            let mut picture = Dav1dPicture::default();
            // SAFETY: the context is open; `picture` is valid to write to.
            let r = unsafe { dav1d_get_picture(self.context, Some(NonNull::from(&mut picture))) };
            if r.0 == 0 {
                return Ok(Some(Picture(picture)));
            }
            if r.0 != AGAIN {
                return Err(format!("AV1: the stream does not decode ({})", r.0));
            }
            // Nothing out: done unless dav1d still holds input back.
            if self.pending.is_none() {
                return Ok(None);
            }
        }
    }

    /// Forget everything: after a seek, decoding starts again at a key
    /// frame.
    pub fn flush(&mut self) {
        self.drop_pending();
        // SAFETY: the context is open.
        unsafe { dav1d_flush(self.context.expect("open")) };
    }

    fn drop_pending(&mut self) {
        if let Some(mut data) = self.pending.take() {
            // SAFETY: `data` came from `dav1d_data_create`.
            unsafe { dav1d_data_unref(Some(NonNull::from(&mut data))) };
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.drop_pending();
        // SAFETY: the context came from `dav1d_open` and is closed once.
        unsafe { dav1d_close(Some(NonNull::from(&mut self.context))) };
    }
}

/// A decoded picture, held until dropped.
pub struct Picture(Dav1dPicture);

impl Picture {
    pub fn pts(&self) -> i64 {
        self.0.m.timestamp
    }

    pub fn size(&self) -> (u32, u32) {
        (self.0.p.w.max(0) as u32, self.0.p.h.max(0) as u32)
    }

    /// The planes, if they are 8-bit (the only depth this crate says it
    /// takes).
    pub fn yuv(&self) -> Option<Yuv<'_>> {
        let p = &self.0;
        if p.p.bpc != 8 {
            return None;
        }
        let (w, h) = (p.p.w.max(0) as usize, p.p.h.max(0) as usize);
        let chroma = match p.p.layout {
            DAV1D_PIXEL_LAYOUT_I420 => Chroma::Half,
            DAV1D_PIXEL_LAYOUT_I422 => Chroma::HalfWidth,
            DAV1D_PIXEL_LAYOUT_I400 => Chroma::None,
            _ => Chroma::Full,
        };
        let (y_stride, uv_stride) = (p.stride[0], p.stride[1]);
        if y_stride < w as isize || (chroma != Chroma::None && uv_stride <= 0) {
            return None;
        }
        let ch = match chroma {
            Chroma::Half => h.div_ceil(2),
            Chroma::None => 0,
            _ => h,
        };
        let plane = |i: usize, stride: isize, rows: usize| -> &[u8] {
            match p.data[i] {
                // SAFETY: dav1d's planes hold `rows` rows of `stride`
                // bytes, alive while the picture is referenced.
                Some(ptr) if rows > 0 => unsafe {
                    std::slice::from_raw_parts(ptr.as_ptr() as *const u8, stride as usize * rows)
                },
                _ => &[],
            }
        };
        let (matrix, full) = match p.seq_hdr {
            // SAFETY: the sequence header lives as long as the picture.
            Some(s) => {
                let s = unsafe { s.as_ref() };
                let matrix = match s.mtrx {
                    DAV1D_MC_BT470BG | DAV1D_MC_BT601 | DAV1D_MC_SMPTE240 => Matrix::Bt601,
                    DAV1D_MC_BT2020_NCL | DAV1D_MC_BT2020_CL => Matrix::Bt2020,
                    DAV1D_MC_BT709 => Matrix::Bt709,
                    // Unspecified: what the size suggests, as players do.
                    _ if h > 576 => Matrix::Bt709,
                    _ => Matrix::Bt601,
                };
                (matrix, s.color_range != 0)
            }
            None => (Matrix::Bt709, false),
        };
        Some(Yuv {
            width: w,
            height: h,
            y: plane(0, y_stride, h),
            y_stride: y_stride as usize,
            u: plane(1, uv_stride, ch),
            v: plane(2, uv_stride, ch),
            uv_stride: uv_stride.max(0) as usize,
            chroma,
            matrix,
            full,
        })
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: the picture came from `dav1d_get_picture`.
        unsafe { dav1d_picture_unref(Some(NonNull::from(&mut self.0))) };
    }
}

#[cfg(test)]
mod tests {
    use md5::{Digest, Md5};

    use super::*;
    use crate::testdata;

    /// Every frame of AOM's conformance streams decodes to the reference
    /// picture, bit for bit (the `.md5` files hold the sums of the I420
    /// planes, as `aomdec --i420 --md5` writes them).
    #[test]
    fn decodes_the_conformance_vectors_exactly() {
        let _one = testdata::one_av1_decoder();
        for name in [
            "av1-1-b8-01-size-226x226.ivf",
            "av1-1-b8-23-film_grain-50.ivf",
        ] {
            let expected: Vec<String> = String::from_utf8(testdata::read(&format!("{name}.md5")))
                .unwrap()
                .lines()
                .map(|l| l.split_whitespace().next().unwrap().to_string())
                .collect();
            let mut decoder = Decoder::new(2).unwrap();
            let mut sums = Vec::new();
            let mut times = Vec::new();
            let mut take = |d: &mut Decoder| {
                while let Some(p) = d.picture().unwrap() {
                    let y = p.yuv().expect("8-bit");
                    assert_eq!(y.chroma, Chroma::Half);
                    let mut md5 = Md5::new();
                    for row in 0..y.height {
                        md5.update(&y.y[row * y.y_stride..][..y.width]);
                    }
                    let (cw, ch) = (y.width.div_ceil(2), y.height.div_ceil(2));
                    for plane in [y.u, y.v] {
                        for row in 0..ch {
                            md5.update(&plane[row * y.uv_stride..][..cw]);
                        }
                    }
                    sums.push(format!("{:x}", md5.finalize()));
                    times.push(p.pts());
                }
            };
            for (i, s) in testdata::ivf(name).iter().enumerate() {
                decoder.send(&s.data, i as i64 * 1000).unwrap();
                take(&mut decoder);
            }
            take(&mut decoder);
            assert_eq!(sums, expected, "{name}");
            let order: Vec<i64> = (0..expected.len() as i64).map(|i| i * 1000).collect();
            assert_eq!(
                times, order,
                "{name}: the times come back with their pictures"
            );
        }
    }

    /// A flush forgets the pictures an inter frame refers to: what follows
    /// it gives nothing until a key frame, which decodes as before.
    #[test]
    fn a_flush_starts_over() {
        let _one = testdata::one_av1_decoder();
        let frames = testdata::ivf("av1-1-b8-23-film_grain-50.ivf");
        let mut decoder = Decoder::new(1).unwrap();
        let first = |d: &mut Decoder| {
            d.send(&frames[0].data, 7).unwrap();
            let p = d.picture().unwrap().expect("a picture");
            (p.pts(), p.size(), p.yuv().unwrap().y[..64].to_vec())
        };
        let a = first(&mut decoder);
        assert_eq!(a.1, (352, 288));
        // Without a flush the next frame, an inter frame, decodes.
        decoder.send(&frames[1].data, 8).unwrap();
        assert_eq!(decoder.picture().unwrap().map(|p| p.pts()), Some(8));
        decoder.flush();
        assert!(decoder.picture().unwrap().is_none());
        // After it, the frame after that does not.
        let inter = decoder
            .send(&frames[2].data, 9)
            .and_then(|()| decoder.picture());
        assert!(
            !matches!(inter, Ok(Some(_))),
            "an inter frame decoded after a flush"
        );
        decoder.flush();
        assert_eq!(first(&mut decoder), a);
    }

    #[test]
    fn garbage_is_an_error_not_a_crash() {
        let _one = testdata::one_av1_decoder();
        for garbage in [&[0x12, 0x00, 0x0a, 0x0b, 1, 2, 3][..], &[0xff; 64]] {
            let mut decoder = Decoder::new(1).unwrap();
            decoder.send(garbage, 0).unwrap();
            assert!(decoder.picture().is_err(), "{garbage:02x?}");
            // And it stays an error, not a crash, when asked again.
            let _ = decoder.picture();
        }
    }
}
