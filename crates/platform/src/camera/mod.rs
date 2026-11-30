//! The camera, for scanning a QR code: the first camera the system offers,
//! pictures as BGRA no larger than the size asked for, and a QR reader for
//! those pictures. Nothing is recorded or sent anywhere; a picture lives
//! until the next one replaces it.
//!
//! Linux asks the `ircord-video` helper (GStreamer's `v4l2src`), Windows
//! Media Foundation's source reader, macOS AVFoundation's capture session.
pub use crate::video::Frame;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Opening the camera, or waiting for the first picture.
    Starting,
    /// Pictures arrive.
    Running,
    /// The system has no camera to open.
    NoCamera,
    /// The system, or the person, does not let this app use the camera.
    Denied,
    /// The camera opened but stopped, or would not start.
    Failed,
}

/// An open camera. Dropping it turns the camera off.
pub trait Camera {
    fn state(&self) -> State;
    /// The newest picture if it is newer than `after`.
    fn frame(&self, after: u64) -> Option<Frame>;
}

/// Turn on the first camera, with pictures at most `width` by `height`.
/// An error is a camera that cannot even be asked for (no backend, no
/// helper); a camera that is missing or refused shows in [`Camera::state`].
pub fn open(width: u32, height: u32) -> Result<Box<dyn Camera>, String> {
    #[cfg(target_os = "linux")]
    return linux::open(width, height).map(|c| Box::new(c) as Box<dyn Camera>);
    #[cfg(windows)]
    return windows::open(width, height).map(|c| Box::new(c) as Box<dyn Camera>);
    #[cfg(target_os = "macos")]
    return macos::open(width, height).map(|c| Box::new(c) as Box<dyn Camera>);
    #[allow(unreachable_code)]
    {
        let _ = (width, height);
        Err("no camera backend in this build".into())
    }
}

/// The text of every QR code in `frame`.
pub fn read_qr(frame: &Frame) -> Vec<String> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h == 0 || frame.bgra.len() < w * h * 4 {
        return Vec::new();
    }
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        let p = &frame.bgra[(y * w + x) * 4..];
        // Rec. 601 luma from B, G, R.
        ((u32::from(p[2]) * 299 + u32::from(p[1]) * 587 + u32::from(p[0]) * 114) / 1000) as u8
    });
    image
        .detect_grids()
        .into_iter()
        .filter_map(|grid| grid.decode().ok().map(|(_, text)| text))
        .collect()
}

/// Scale a BGRA picture of `width` by `height` (rows `stride` bytes apart)
/// down to fit `max_w` by `max_h`, keeping its shape, nearest pixel; alpha
/// set opaque. Backends whose system hands out full-size pictures use it.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn fit(
    pixels: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    max_w: u32,
    max_h: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if width == 0
        || height == 0
        || stride < width * 4
        || pixels.len() < stride * (height - 1) + width * 4
    {
        return None;
    }
    let scale = f64::min(
        1.0,
        f64::min(
            f64::from(max_w.max(1)) / width as f64,
            f64::from(max_h.max(1)) / height as f64,
        ),
    );
    let (ow, oh) = (
        ((width as f64 * scale) as usize).max(1),
        ((height as f64 * scale) as usize).max(1),
    );
    let mut out = Vec::with_capacity(ow * oh * 4);
    for y in 0..oh {
        let sy = y * height / oh;
        for x in 0..ow {
            let sx = x * width / ow;
            let p = &pixels[sy * stride + sx * 4..sy * stride + sx * 4 + 4];
            out.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
    }
    Some((ow as u32, oh as u32, out))
}

/// The `height` rows of `width` BGRA pixels in `buffer`, top row first:
/// the top row starts at byte `top`, and each next one `pitch` bytes on
/// (negative for a picture stored bottom-up). `None` when a row would lie
/// outside `buffer`, as it does when the system's picture is smaller than
/// the size it said: the rows are read from the slice, never past it.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn rows(
    buffer: &[u8],
    top: usize,
    pitch: isize,
    width: usize,
    height: usize,
) -> Option<Vec<u8>> {
    let row = width.checked_mul(4)?;
    if width == 0 || height == 0 || pitch.unsigned_abs() < row {
        return None;
    }
    let mut out = Vec::with_capacity(row * height);
    for y in 0..height {
        let start = top.checked_add_signed(pitch.checked_mul(y as isize)?)?;
        out.extend_from_slice(buffer.get(start..start.checked_add(row)?)?);
    }
    Some(out)
}

/// A picture of `text` as a QR code, dark on white with its quiet zone,
/// `module` pixels a module, in a white `width` by `height` frame: what a
/// fake camera shows in tests.
#[cfg(any(test, feature = "test-support"))]
pub fn qr_picture(text: &str, module: u32, width: u32, height: u32) -> Option<Frame> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let size = code.width() as u32;
    let modules = code.to_colors();
    let side = (size + 8) * module;
    if side > width || side > height {
        return None;
    }
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let mut bgra = vec![255u8; (width * height * 4) as usize];
    for (i, color) in modules.iter().enumerate() {
        if *color != qrcode::Color::Dark {
            continue;
        }
        let (mx, my) = (i as u32 % size, i as u32 / size);
        for dy in 0..module {
            for dx in 0..module {
                let x = left + (mx + 4) * module + dx;
                let y = top + (my + 4) * module + dy;
                let at = ((y * width + x) * 4) as usize;
                bgra[at..at + 3].copy_from_slice(&[0, 0, 0]);
            }
        }
    }
    Some(Frame {
        width,
        height,
        bgra,
        serial: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_a_qr_code_reads_back() {
        let text = "ircord-e2ee-approve:2:12345678901234567890";
        let frame = qr_picture(text, 4, 320, 240).unwrap();
        assert_eq!(read_qr(&frame), vec![text.to_string()]);
    }

    #[test]
    fn a_blank_picture_has_no_code() {
        let frame = Frame {
            width: 64,
            height: 48,
            bgra: vec![200; 64 * 48 * 4],
            serial: 1,
        };
        assert!(read_qr(&frame).is_empty());
        // A short buffer is no picture.
        let short = Frame {
            bgra: vec![0; 10],
            ..frame
        };
        assert!(read_qr(&short).is_empty());
    }

    #[test]
    fn rows_are_read_top_down_or_bottom_up_and_never_past_the_buffer() {
        // Two rows of one pixel each, padded to 8 bytes: row 0 is 1s, row 1 is 2s.
        let buffer = [1, 1, 1, 1, 0, 0, 0, 0, 2, 2, 2, 2, 0, 0, 0, 0];
        assert_eq!(rows(&buffer, 0, 8, 1, 2).unwrap(), [1, 1, 1, 1, 2, 2, 2, 2]);
        // Stored bottom-up: the top row is the last one in memory.
        assert_eq!(
            rows(&buffer, 8, -8, 1, 2).unwrap(),
            [2, 2, 2, 2, 1, 1, 1, 1]
        );
        // A picture said to be taller, or wider, than the buffer holds.
        assert_eq!(rows(&buffer, 0, 8, 1, 3), None);
        assert_eq!(rows(&buffer, 0, 8, 3, 2), None);
        assert_eq!(rows(&buffer, 8, -8, 1, 3), None);
        assert_eq!(rows(&buffer[..11], 0, 8, 1, 2), None);
        // A pitch shorter than a row, and nothing at all.
        assert_eq!(rows(&buffer, 0, 2, 1, 2), None);
        assert_eq!(rows(&buffer, 0, 8, 0, 2), None);
        assert_eq!(rows(&[], 0, 8, 1, 1), None);
    }

    #[test]
    fn a_large_picture_fits_the_box_and_keeps_its_shape() {
        // 8 by 4, rows padded to 40 bytes, each pixel's blue its x.
        let (w, h, stride) = (8usize, 4usize, 40usize);
        let mut pixels = vec![0u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                pixels[y * stride + x * 4] = x as u8;
            }
        }
        let (ow, oh, out) = fit(&pixels, w, h, stride, 4, 4).unwrap();
        assert_eq!((ow, oh), (4, 2));
        assert_eq!(out.len(), 4 * 2 * 4);
        assert_eq!(
            out.chunks(4).take(4).map(|p| p[0]).collect::<Vec<_>>(),
            [0, 2, 4, 6]
        );
        assert!(out.chunks(4).all(|p| p[3] == 255));
        // Smaller than the box: as it is.
        let (ow, oh, _) = fit(&pixels, w, h, stride, 100, 100).unwrap();
        assert_eq!((ow, oh), (8, 4));
        // Too few bytes: nothing.
        assert!(fit(&pixels[..20], w, h, stride, 4, 4).is_none());
    }
}
