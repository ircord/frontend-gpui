//! The video picture under the page picture.
//!
//! The page's painter draws everything but the video, and leaves the
//! `<video>` element's content box transparent: cleared after the
//! element's own background, before whatever lies over it (the player's
//! controls, captions). [`compose`] fills that box from below with the
//! element's background and the newest video picture, fitted as
//! `object-fit` says, and lays the page over it.
//!
//! Pictures are BGRA, rows top to bottom, with premultiplied alpha (what a
//! vector painter such as `vello_cpu` produces). The result is too.
use ircord_platform::video::Frame;

/// A box in picture pixels; it may reach past the picture's edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// CSS `object-fit` (centred, as the default `object-position`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// The whole picture, letterboxed: what `<video>` does by default.
    #[default]
    Contain,
    /// The box filled, the picture's overflow cut off.
    Cover,
    /// Stretched to the box.
    Fill,
}

/// One video to put under the page.
pub struct Layer<'a> {
    /// The newest picture; `None` before the first one, when only the
    /// background shows.
    pub frame: Option<&'a Frame>,
    /// The `<video>` element's content box.
    pub rect: Rect,
    /// The element's background, premultiplied BGRA (`[0; 4]`, the CSS
    /// default, leaves the letterbox transparent).
    pub background: [u8; 4],
    pub fit: Fit,
}

/// Write `page` (`width` by `height`) laid over `layers` into `out`.
/// `page` shorter than `width * height * 4` bytes leaves `out` empty.
pub fn compose(page: &[u8], width: u32, height: u32, layers: &[Layer], out: &mut Vec<u8>) {
    out.clear();
    let size = width as usize * height as usize * 4;
    if page.len() < size {
        return;
    }
    out.extend_from_slice(&page[..size]);
    for layer in layers {
        under(out, width, height, layer);
    }
}

/// The part of `rect` inside a `width` by `height` picture: x0, y0, x1, y1.
fn clip(rect: Rect, width: u32, height: u32) -> Option<(usize, usize, usize, usize)> {
    let x0 = i64::from(rect.x).max(0);
    let y0 = i64::from(rect.y).max(0);
    let x1 = (i64::from(rect.x) + i64::from(rect.width)).min(i64::from(width));
    let y1 = (i64::from(rect.y) + i64::from(rect.height)).min(i64::from(height));
    (x1 > x0 && y1 > y0).then_some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
}

/// Where the picture goes inside `rect`, in picture pixels, as floats:
/// left, top, width, height.
fn fitted(rect: Rect, frame: &Frame, fit: Fit) -> (f64, f64, f64, f64) {
    let (rw, rh) = (f64::from(rect.width), f64::from(rect.height));
    let (fw, fh) = (f64::from(frame.width), f64::from(frame.height));
    let (w, h) = match fit {
        Fit::Fill => (rw, rh),
        Fit::Contain | Fit::Cover => {
            let scale = if fit == Fit::Contain {
                (rw / fw).min(rh / fh)
            } else {
                (rw / fw).max(rh / fh)
            };
            (fw * scale, fh * scale)
        }
    };
    (
        f64::from(rect.x) + (rw - w) / 2.0,
        f64::from(rect.y) + (rh - h) / 2.0,
        w,
        h,
    )
}

fn under(out: &mut [u8], width: u32, height: u32, layer: &Layer) {
    let Some((x0, y0, x1, y1)) = clip(layer.rect, width, height) else {
        return;
    };
    let frame = layer.frame.filter(|f| {
        f.width > 0 && f.height > 0 && f.bgra.len() >= f.width as usize * f.height as usize * 4
    });
    let place = frame.map(|f| (f, fitted(layer.rect, f, layer.fit)));
    let row = width as usize * 4;
    for y in y0..y1 {
        for x in x0..x1 {
            let below = match place {
                Some((frame, (left, top, w, h))) => {
                    let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                    if px >= left && px < left + w && py >= top && py < top + h {
                        sample(
                            frame,
                            (px - left) / w * f64::from(frame.width) - 0.5,
                            (py - top) / h * f64::from(frame.height) - 0.5,
                        )
                    } else {
                        layer.background
                    }
                }
                None => layer.background,
            };
            let at = y * row + x * 4;
            let over = &mut out[at..at + 4];
            // Porter-Duff "over", premultiplied: page + below * (1 - page alpha).
            let keep = 255 - u32::from(over[3]);
            for (o, b) in over.iter_mut().zip(below) {
                *o = (u32::from(*o) + (u32::from(b) * keep + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// The picture at (`x`, `y`) in its own pixels (centres on whole numbers),
/// mixed from the four nearest; opaque, as video is.
fn sample(frame: &Frame, x: f64, y: f64) -> [u8; 4] {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let x = x.clamp(0.0, (w - 1) as f64);
    let y = y.clamp(0.0, (h - 1) as f64);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f64, y - y0 as f64);
    let at = |x: usize, y: usize, c: usize| f64::from(frame.bgra[(y * w + x) * 4 + c]);
    let mut pixel = [255u8; 4];
    for (c, value) in pixel.iter_mut().enumerate().take(3) {
        let top = at(x0, y0, c) * (1.0 - fx) + at(x1, y0, c) * fx;
        let bottom = at(x0, y1, c) * (1.0 - fx) + at(x1, y1, c) * fx;
        *value = (top * (1.0 - fy) + bottom * fy).round() as u8;
    }
    pixel
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [0, 0, 255, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    /// A picture of one colour.
    fn solid(width: u32, height: u32, bgra: [u8; 4]) -> Vec<u8> {
        bgra.repeat((width * height) as usize)
    }

    fn frame(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Frame {
        let mut bgra = Vec::new();
        for y in 0..height {
            for x in 0..width {
                bgra.extend_from_slice(&pixel(x, y));
            }
        }
        Frame {
            width,
            height,
            bgra,
            serial: 1,
        }
    }

    fn at(picture: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        picture[i..i + 4].try_into().unwrap()
    }

    fn layer(frame: Option<&Frame>, rect: Rect) -> Layer<'_> {
        Layer {
            frame,
            rect,
            background: [0, 0, 0, 255],
            fit: Fit::Contain,
        }
    }

    #[test]
    fn the_video_shows_through_the_pages_hole_and_nowhere_else() {
        // An opaque page with a clear 4 by 2 hole at (2, 1).
        let mut page = solid(8, 4, [10, 20, 30, 255]);
        for y in 1..3 {
            for x in 2..6 {
                let i = (y * 8 + x) * 4;
                page[i..i + 4].copy_from_slice(&CLEAR);
            }
        }
        let video = frame(4, 2, |x, y| [x as u8 * 10, y as u8 * 10, 200, 255]);
        let rect = Rect {
            x: 2,
            y: 1,
            width: 4,
            height: 2,
        };
        let mut out = Vec::new();
        compose(&page, 8, 4, &[layer(Some(&video), rect)], &mut out);
        // Same size: each pixel exactly.
        for y in 0..2 {
            for x in 0..4 {
                assert_eq!(at(&out, 8, x + 2, y + 1), at(&video.bgra, 4, x, y));
            }
        }
        // Outside the hole the page is unchanged.
        assert_eq!(at(&out, 8, 0, 0), [10, 20, 30, 255]);
        assert_eq!(at(&out, 8, 7, 3), [10, 20, 30, 255]);
    }

    #[test]
    fn controls_over_the_video_blend_with_it() {
        // Half-covered: premultiplied 50% white over the video.
        let page = solid(2, 2, [128, 128, 128, 128]);
        let video = frame(2, 2, |_, _| RED);
        let mut out = Vec::new();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };
        compose(&page, 2, 2, &[layer(Some(&video), rect)], &mut out);
        assert_eq!(at(&out, 2, 0, 0), [128, 128, 255, 255]);
        // An opaque control hides it.
        let page = solid(2, 2, [1, 2, 3, 255]);
        compose(&page, 2, 2, &[layer(Some(&video), rect)], &mut out);
        assert_eq!(at(&out, 2, 1, 1), [1, 2, 3, 255]);
    }

    #[test]
    fn a_wide_video_is_letterboxed_with_the_elements_background() {
        let page = solid(4, 4, CLEAR);
        let video = frame(4, 2, |_, _| RED);
        let mut out = Vec::new();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        };
        compose(&page, 4, 4, &[layer(Some(&video), rect)], &mut out);
        for x in 0..4 {
            assert_eq!(at(&out, 4, x, 0), [0, 0, 0, 255], "top bar");
            assert_eq!(at(&out, 4, x, 1), RED);
            assert_eq!(at(&out, 4, x, 2), RED);
            assert_eq!(at(&out, 4, x, 3), [0, 0, 0, 255], "bottom bar");
        }
        // The CSS default background leaves the bars clear.
        let clear = Layer {
            background: CLEAR,
            ..layer(Some(&video), rect)
        };
        compose(&page, 4, 4, &[clear], &mut out);
        assert_eq!(at(&out, 4, 0, 0), CLEAR);
    }

    #[test]
    fn cover_fills_the_box_and_cuts_the_sides() {
        let page = solid(2, 2, CLEAR);
        // Left half blue, right half red, 4 by 2; into 2 by 2 it keeps the middle.
        let video = frame(4, 2, |x, _| if x < 2 { [255, 0, 0, 255] } else { RED });
        let mut out = Vec::new();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };
        let cover = Layer {
            fit: Fit::Cover,
            ..layer(Some(&video), rect)
        };
        compose(&page, 2, 2, &[cover], &mut out);
        assert_eq!(at(&out, 2, 0, 0), [255, 0, 0, 255]);
        assert_eq!(at(&out, 2, 1, 0), RED);
    }

    #[test]
    fn a_smaller_picture_is_scaled_up_smoothly() {
        let page = solid(4, 1, CLEAR);
        let video = frame(2, 1, |x, _| [0, 0, if x == 0 { 0 } else { 200 }, 255]);
        let mut out = Vec::new();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 1,
        };
        let stretched = Layer {
            fit: Fit::Fill,
            ..layer(Some(&video), rect)
        };
        compose(&page, 4, 1, &[stretched], &mut out);
        let reds: Vec<u8> = (0..4).map(|x| at(&out, 4, x, 0)[2]).collect();
        assert_eq!(reds, [0, 50, 150, 200]);
    }

    #[test]
    fn a_box_past_the_edges_is_cut_to_the_picture() {
        let page = solid(4, 4, CLEAR);
        let video = frame(4, 4, |_, _| RED);
        let mut out = Vec::new();
        let rect = Rect {
            x: -2,
            y: 2,
            width: 4,
            height: 4,
        };
        compose(&page, 4, 4, &[layer(Some(&video), rect)], &mut out);
        assert_eq!(at(&out, 4, 0, 2), RED);
        assert_eq!(at(&out, 4, 1, 3), RED);
        assert_eq!(at(&out, 4, 2, 2), CLEAR);
        assert_eq!(at(&out, 4, 0, 1), CLEAR);
        // Entirely outside: nothing changes, nothing panics.
        let away = Rect {
            x: 100,
            y: -100,
            width: 4,
            height: 4,
        };
        compose(&page, 4, 4, &[layer(Some(&video), away)], &mut out);
        assert_eq!(out, page);
    }

    #[test]
    fn before_the_first_picture_the_background_shows() {
        let page = solid(2, 2, CLEAR);
        let mut out = Vec::new();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };
        compose(&page, 2, 2, &[layer(None, rect)], &mut out);
        assert_eq!(out, solid(2, 2, [0, 0, 0, 255]));
    }

    #[test]
    fn a_short_page_gives_nothing() {
        let mut out = vec![1, 2, 3];
        compose(&[0; 8], 2, 2, &[], &mut out);
        assert!(out.is_empty());
    }
}
