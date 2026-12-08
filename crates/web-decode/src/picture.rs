//! A decoded picture's planes, turned into the BGRA picture the app draws,
//! scaled down into the box asked for on the way.

/// How chroma is sampled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chroma {
    /// 4:2:0: chroma at half width and half height.
    Half,
    /// 4:2:2: half width, full height.
    HalfWidth,
    /// 4:4:4.
    Full,
    /// Luma only.
    None,
}

/// Which colour matrix turns Y'CbCr into R'G'B'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// A decoded 8-bit picture, borrowed from its decoder.
pub struct Yuv<'a> {
    pub width: usize,
    pub height: usize,
    pub y: &'a [u8],
    pub y_stride: usize,
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub uv_stride: usize,
    pub chroma: Chroma,
    pub matrix: Matrix,
    /// Full range (0 to 255) rather than video range (16 to 235).
    pub full: bool,
}

/// The size a `width` × `height` picture is drawn at inside a box of
/// `max_w` × `max_h`: as large as fits with its shape kept, never larger
/// than it is.
pub fn fit(width: u32, height: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (0, 0);
    }
    if width <= max_w && height <= max_h {
        return (width, height);
    }
    let scale = (max_w as f64 / width as f64).min(max_h as f64 / height as f64);
    (
        ((width as f64 * scale).round() as u32).max(1),
        ((height as f64 * scale).round() as u32).max(1),
    )
}

/// Fixed-point coefficients (14 fractional bits) of one matrix and range.
struct Coefficients {
    y: i32,
    y_offset: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
}

fn coefficients(matrix: Matrix, full: bool) -> Coefficients {
    // Kr and Kb of each matrix (BT.601, BT.709, BT.2020 non-constant).
    let (kr, kb): (f64, f64) = match matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt2020 => (0.2627, 0.0593),
    };
    let kg = 1.0 - kr - kb;
    // Video range spreads 219 steps of luma and 224 of chroma over 255.
    let (ys, cs, offset) = if full {
        (1.0, 1.0, 0)
    } else {
        (255.0 / 219.0, 255.0 / 224.0, 16)
    };
    let f = |x: f64| (x * 16384.0).round() as i32;
    Coefficients {
        y: f(ys),
        y_offset: offset,
        rv: f(cs * 2.0 * (1.0 - kr)),
        gu: f(cs * 2.0 * (1.0 - kb) * kb / kg),
        gv: f(cs * 2.0 * (1.0 - kr) * kr / kg),
        bu: f(cs * 2.0 * (1.0 - kb)),
    }
}

/// For each output position, the source sample left of it and how far
/// towards the next one it lies (16 fractional bits), for a plane of `len`
/// samples drawn over `out` positions.
fn taps(len: usize, out: usize) -> Vec<(usize, u32)> {
    let step = len as f64 / out as f64;
    (0..out)
        .map(|i| {
            let s = ((i as f64 + 0.5) * step - 0.5).clamp(0.0, (len - 1) as f64);
            let i0 = s.floor() as usize;
            (i0, ((s - i0 as f64) * 65536.0) as u32)
        })
        .collect()
}

/// `a` to `b` at `t` (16 fractional bits), with 8 fractional bits kept.
#[inline]
fn lerp(a: u8, b: u8, t: u32) -> u32 {
    (a as u32 * (65536 - t) + b as u32 * t) >> 8
}

#[inline]
fn sample(
    plane: &[u8],
    stride: usize,
    w: usize,
    h: usize,
    x: (usize, u32),
    y: (usize, u32),
) -> i32 {
    let x1 = (x.0 + 1).min(w - 1);
    let y1 = (y.0 + 1).min(h - 1);
    let r0 = y.0 * stride;
    let r1 = y1 * stride;
    let top = lerp(plane[r0 + x.0], plane[r0 + x1], x.1) as u64;
    let bottom = lerp(plane[r1 + x.0], plane[r1 + x1], x.1) as u64;
    let blended = (top * (65536 - y.1) as u64 + bottom * y.1 as u64) >> 16;
    ((blended + 128) >> 8) as i32
}

#[inline]
fn bgra(c: &Coefficients, y: i32, u: i32, v: i32, px: &mut [u8; 4]) {
    let l = (y - c.y_offset) * c.y;
    let clamp = |x: i32| ((x + 8192) >> 14).clamp(0, 255) as u8;
    px[0] = clamp(l + c.bu * u);
    px[1] = clamp(l - c.gu * u - c.gv * v);
    px[2] = clamp(l + c.rv * v);
    px[3] = 255;
}

/// The picture as BGRA at `out_w` × `out_h`, filtered bilinearly when it
/// is scaled.
pub fn to_bgra(p: &Yuv<'_>, out_w: u32, out_h: u32) -> Vec<u8> {
    let (ow, oh) = (out_w as usize, out_h as usize);
    let mut out = vec![0u8; ow * oh * 4];
    if ow == 0 || oh == 0 || p.width == 0 || p.height == 0 {
        return out;
    }
    let c = coefficients(p.matrix, p.full);
    if (ow, oh) == (p.width, p.height) {
        same_size(p, &c, &mut out);
        return out;
    }
    let (cw, ch) = match p.chroma {
        Chroma::Half => (p.width.div_ceil(2), p.height.div_ceil(2)),
        Chroma::HalfWidth => (p.width.div_ceil(2), p.height),
        Chroma::Full => (p.width, p.height),
        Chroma::None => (0, 0),
    };
    let lx = taps(p.width, ow);
    let ly = taps(p.height, oh);
    let (cx, cy) = if cw > 0 {
        (taps(cw, ow), taps(ch, oh))
    } else {
        (Vec::new(), Vec::new())
    };
    for (oy, row) in out.chunks_exact_mut(ow * 4).enumerate() {
        for (ox, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let y = sample(p.y, p.y_stride, p.width, p.height, lx[ox], ly[oy]);
            let (u, v) = if cw > 0 {
                (
                    sample(p.u, p.uv_stride, cw, ch, cx[ox], cy[oy]) - 128,
                    sample(p.v, p.uv_stride, cw, ch, cx[ox], cy[oy]) - 128,
                )
            } else {
                (0, 0)
            };
            bgra(&c, y, u, v, px);
        }
    }
    out
}

/// Unscaled: each pixel with the chroma sample it lies in.
fn same_size(p: &Yuv<'_>, c: &Coefficients, out: &mut [u8]) {
    let (sx, sy) = match p.chroma {
        Chroma::Half => (1, 1),
        Chroma::HalfWidth => (1, 0),
        Chroma::Full | Chroma::None => (0, 0),
    };
    for (row, line) in out.chunks_exact_mut(p.width * 4).enumerate() {
        let y = &p.y[row * p.y_stride..][..p.width];
        let at = (row >> sy) * p.uv_stride;
        for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (u, v) = if p.chroma == Chroma::None {
                (0, 0)
            } else {
                (
                    p.u[at + (x >> sx)] as i32 - 128,
                    p.v[at + (x >> sx)] as i32 - 128,
                )
            };
            bgra(c, y[x] as i32, u, v, px);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(y: u8, u: u8, v: u8, matrix: Matrix, full: bool) -> [u8; 4] {
        let (yp, up, vp) = (vec![y; 16], vec![u; 4], vec![v; 4]);
        let p = Yuv {
            width: 4,
            height: 4,
            y: &yp,
            y_stride: 4,
            u: &up,
            v: &vp,
            uv_stride: 2,
            chroma: Chroma::Half,
            matrix,
            full,
        };
        to_bgra(&p, 2, 2)[..4].try_into().unwrap()
    }

    #[test]
    fn video_range_black_white_and_primaries() {
        assert_eq!(flat(16, 128, 128, Matrix::Bt709, false), [0, 0, 0, 255]);
        assert_eq!(
            flat(235, 128, 128, Matrix::Bt709, false),
            [255, 255, 255, 255]
        );
        // BT.709 red, green and blue in video range, to within a step.
        let close = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2);
        assert!(close(
            flat(63, 102, 240, Matrix::Bt709, false),
            [0, 0, 255, 255]
        ));
        assert!(close(
            flat(173, 42, 26, Matrix::Bt709, false),
            [0, 255, 0, 255]
        ));
        assert!(close(
            flat(32, 240, 118, Matrix::Bt709, false),
            [255, 0, 0, 255]
        ));
        // BT.601 red.
        assert!(close(
            flat(81, 90, 240, Matrix::Bt601, false),
            [0, 0, 255, 255]
        ));
        // Full range grey stays grey.
        assert_eq!(
            flat(128, 128, 128, Matrix::Bt601, true),
            [128, 128, 128, 255]
        );
    }

    /// Unscaled, each pixel takes its own chroma sample.
    #[test]
    fn an_unscaled_picture_keeps_every_pixel() {
        // 4×2: a white pixel at (1, 0); the right half's chroma is red.
        let mut y = vec![16u8; 8];
        y[1] = 235;
        let (u, v) = (vec![128u8, 102], vec![128u8, 240]);
        let p = Yuv {
            width: 4,
            height: 2,
            y: &y,
            y_stride: 4,
            u: &u,
            v: &v,
            uv_stride: 2,
            chroma: Chroma::Half,
            matrix: Matrix::Bt709,
            full: false,
        };
        let out = to_bgra(&p, 4, 2);
        assert_eq!(&out[..8], &[0, 0, 0, 255, 255, 255, 255, 255]);
        // Right half: Y 16 with red chroma is a dark red, as in the
        // bottom row.
        assert_eq!(&out[8..12], &out[24..28]);
        assert!(out[10] > out[9] && out[10] > out[8], "{:?}", &out[8..12]);
    }

    #[test]
    fn fit_keeps_the_shape_and_never_enlarges() {
        assert_eq!(fit(1920, 1080, 640, 640), (640, 360));
        assert_eq!(fit(640, 360, 1920, 1080), (640, 360));
        assert_eq!(fit(1080, 1920, 640, 360), (203, 360));
        assert_eq!(fit(0, 10, 100, 100), (0, 0));
    }

    #[test]
    fn a_scaled_picture_keeps_its_edges() {
        // Left half black, right half white, 8×2, drawn at 4×1.
        let y: Vec<u8> = (0..16).map(|i| if i % 8 < 4 { 16 } else { 235 }).collect();
        let (u, v) = (vec![128u8; 4], vec![128u8; 4]);
        let p = Yuv {
            width: 8,
            height: 2,
            y: &y,
            y_stride: 8,
            u: &u,
            v: &v,
            uv_stride: 4,
            chroma: Chroma::Half,
            matrix: Matrix::Bt709,
            full: false,
        };
        let out = to_bgra(&p, 4, 1);
        let lum: Vec<u8> = out.chunks(4).map(|px| px[1]).collect();
        assert_eq!(lum[0], 0);
        assert_eq!(lum[3], 255);
        assert!(lum[1] < 128 && lum[2] > 128, "{lum:?}");
    }
}
