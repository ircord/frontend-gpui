//! The picture behind the conversation: snowy hills and firs under a
//! starry sky on Christmas Eve, the same hills in daylight in the morning.
//! It is painted here, pixel by pixel, from the scheme's own colours;
//! nothing is read from a file or the network.
//!
//! Text is drawn straight on it, with no cover between (the backdrop's dim
//! is 0), so every colour in it is one the scheme's text reads on: at the
//! top it is the conversation's own background, and nothing in it strays
//! further from that than [`readable`] allows. The tests hold every pixel
//! of a quarter-size copy to it.

use ircord_client::christmas;
use ircord_client::store::appearance::{Mode, Tokens, contrast, mix, scheme_tokens};

/// The picture's size. The window scales it to cover the conversation.
pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1200;

/// Whether the scheme's text reads on `color` as it must on a picture: the
/// floors `store::appearance` holds a personal theme's background to.
pub fn readable(tokens: &Tokens, color: u32) -> bool {
    contrast(tokens.text, color) >= 4.5
        && contrast(tokens.body, color) >= 4.5
        && contrast(tokens.muted, color) >= 3.
}

/// The colours of one scene, back to front.
struct Scene {
    /// The top of the sky: the conversation's background.
    sky: u32,
    /// The sky at the horizon.
    horizon: u32,
    /// Snow on the far, middle and near hill.
    hills: [u32; 3],
    /// The firs standing on each hill.
    firs: [u32; 3],
    /// The snow lying on them.
    caps: [u32; 3],
    /// Stars by night, drifting flakes by day.
    specks: u32,
    /// The star over the far hill; none by day.
    star: Option<u32>,
}

fn scene(mode: Mode) -> Scene {
    let main = scheme_tokens(christmas::scheme(mode), None).main;
    match mode {
        Mode::Dark => Scene {
            sky: main,
            horizon: mix(main, 0x2c6258, 0.42),
            hills: [0x1b3833, 0x21433c, 0x284e45],
            firs: [0x122a25, 0x0d201b, 0x081511],
            caps: [0x294843, 0x30534b, 0x385e54],
            specks: 0x4c5d56,
            star: Some(0x56604f),
        },
        Mode::Light => Scene {
            sky: main,
            horizon: 0xe6eef1,
            hills: [0xe2eaed, 0xebf1f2, 0xf5f9f8],
            firs: [0xcbd9d5, 0xc0d0ca, 0xb8cac2],
            caps: [0xf4f8f8, 0xf9fbfb, 0xfdfefe],
            specks: 0xdde7eb,
            star: None,
        },
    }
}

/// The colour of a falling flake ([`snow`](super::snow)) in `mode`. It
/// falls behind the text, so it is held to [`readable`] too.
pub fn flake(mode: Mode) -> u32 {
    match mode {
        Mode::Dark => 0x4e5f58,
        Mode::Light => 0xb3c5cf,
    }
}

/// A number in `0..1` that depends only on `n`: the scene is the same
/// every time it is painted.
pub(super) fn chance(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

struct Canvas {
    width: u32,
    height: u32,
    /// RGB, row by row.
    pixels: Vec<[f32; 3]>,
}

fn rgb(color: u32) -> [f32; 3] {
    [
        ((color >> 16) & 0xff) as f32,
        ((color >> 8) & 0xff) as f32,
        (color & 0xff) as f32,
    ]
}

impl Canvas {
    /// Lay `color` over the pixel at `amount`, 0 to 1.
    fn cover(&mut self, x: i32, y: i32, color: [f32; 3], amount: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || amount <= 0. {
            return;
        }
        let pixel = &mut self.pixels[(y as u32 * self.width + x as u32) as usize];
        let amount = amount.min(1.);
        for (channel, value) in pixel.iter_mut().zip(color) {
            *channel += (value - *channel) * amount;
        }
    }

    /// A soft-edged dot.
    fn dot(&mut self, cx: f32, cy: f32, radius: f32, color: [f32; 3], amount: f32) {
        let reach = radius.ceil() as i32 + 1;
        for y in (cy as i32 - reach)..=(cy as i32 + reach) {
            for x in (cx as i32 - reach)..=(cx as i32 + reach) {
                let distance = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                self.cover(
                    x,
                    y,
                    color,
                    (radius + 0.5 - distance).clamp(0., 1.) * amount,
                );
            }
        }
    }

    /// A triangle with a level base: its tip at `(tip_x, top)`, `half` wide
    /// each side at `bottom`. Only the part left of `tip_x + limit * width`
    /// at each height is drawn when `limit` is under 1 (snow lies on the
    /// side the light comes from).
    #[allow(clippy::too_many_arguments)]
    fn triangle(
        &mut self,
        tip_x: f32,
        top: f32,
        bottom: f32,
        half: f32,
        limit: f32,
        color: [f32; 3],
        amount: f32,
    ) {
        if bottom <= top {
            return;
        }
        for y in (top.floor() as i32)..=(bottom.ceil() as i32) {
            let centre = y as f32 + 0.5;
            let rows =
                ((centre - top + 0.5).clamp(0., 1.)) * ((bottom - centre + 0.5).clamp(0., 1.));
            let width = half * ((centre - top) / (bottom - top)).clamp(0., 1.);
            let right = tip_x + width * limit;
            for x in ((tip_x - width).floor() as i32 - 1)..=(right.ceil() as i32 + 1) {
                let at = x as f32 + 0.5;
                let left_edge = (at - (tip_x - width) + 0.5).clamp(0., 1.);
                let right_edge = (right - at + 0.5).clamp(0., 1.);
                self.cover(x, y, color, rows * left_edge * right_edge * amount);
            }
        }
    }

    /// A fir `height` tall standing at `(x, foot)`, with snow on its tiers.
    fn fir(&mut self, x: f32, foot: f32, height: f32, fir: [f32; 3], cap: [f32; 3]) {
        let top = foot - height;
        let trunk = height * 0.035;
        for y in ((foot - height * 0.1) as i32)..=(foot as i32) {
            for dx in (-trunk.ceil() as i32)..=(trunk.ceil() as i32) {
                let edge = (trunk + 0.5 - (dx as f32).abs()).clamp(0., 1.);
                self.cover(x as i32 + dx, y, fir, edge);
            }
        }
        // Tiers from the bottom up, each over the one below.
        const TIERS: [(f32, f32, f32); 4] = [
            (0.50, 0.93, 0.30),
            (0.30, 0.72, 0.235),
            (0.13, 0.50, 0.17),
            (0.0, 0.29, 0.105),
        ];
        for (from, to, half) in TIERS {
            let (tier_top, tier_bottom) = (top + height * from, top + height * to);
            let half = height * half;
            self.triangle(x, tier_top, tier_bottom, half, 1., fir, 1.);
            // Snow on the upper part, heavier towards the light.
            let lying = tier_top + (tier_bottom - tier_top) * 0.58;
            self.triangle(x, tier_top, lying, half * 0.58, 0.45, cap, 0.9);
        }
    }
}

/// How far down the picture a hill's ridge is at `x`, both as fractions.
fn ridge(layer: usize, x: f32) -> f32 {
    const HILLS: [(f32, f32, [f32; 3], [f32; 3]); 3] = [
        (0.700, 0.030, [5.1, 11.3, 23.0], [0.6, 2.1, 4.0]),
        (0.775, 0.034, [3.7, 8.9, 19.0], [3.4, 0.4, 1.3]),
        (0.865, 0.030, [2.6, 7.3, 15.0], [5.2, 4.4, 2.2]),
    ];
    let (base, swell, waves, phases) = HILLS[layer];
    let wave = |n: usize, weight: f32| (x * waves[n] + phases[n]).sin() * weight;
    base + swell * (wave(0, 0.62) + wave(1, 0.28) + wave(2, 0.10))
}

/// The scene for `mode`, as RGBA.
pub fn paint(mode: Mode) -> image::RgbaImage {
    paint_sized(mode, WIDTH, HEIGHT)
}

fn paint_sized(mode: Mode, width: u32, height: u32) -> image::RgbaImage {
    let scene = scene(mode);
    let (w, h) = (width as f32, height as f32);
    // Everything is sized against the height, so a smaller picture is the
    // same scene.
    let unit = h / HEIGHT as f32;
    let (sky, horizon) = (rgb(scene.sky), rgb(scene.horizon));
    let mut canvas = Canvas {
        width,
        height,
        pixels: (0..width * height)
            .map(|i| {
                // The sky keeps the background's colour far down, then
                // lightens towards the horizon.
                let t = ((i / width) as f32 / h - 0.28) / 0.44;
                let t = t.clamp(0., 1.);
                let t = t * t * (3. - 2. * t);
                [0, 1, 2].map(|c| sky[c] + (horizon[c] - sky[c]) * t)
            })
            .collect(),
    };

    let specks = rgb(scene.specks);
    for n in 0..150 {
        let x = chance(n * 3 + 1) * w;
        let y = chance(n * 3 + 2) * h * 0.66;
        let size = chance(n * 3 + 3);
        canvas.dot(x, y, (0.7 + size * 1.3) * unit, specks, 0.35 + size * 0.65);
    }
    if let Some(star) = scene.star {
        // One star with four long points, over the far hill.
        let (x, y) = (w * 0.71, h * 0.27);
        let star = rgb(star);
        canvas.dot(x, y, 2.6 * unit, star, 1.);
        let reach = (30. * unit) as i32;
        for step in 1..=reach {
            let fade = (1. - step as f32 / reach as f32).powi(2);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let long = if dy == 0 { 1. } else { 1.5 };
                let (px, py) = (
                    x + dx as f32 * step as f32,
                    y + dy as f32 * step as f32 * long,
                );
                canvas.dot(px, py, 0.8 * unit, star, fade);
            }
        }
    }

    // How many firs stand on each hill and how tall they are, far to near.
    const FIRS: [(u32, f32, f32); 3] = [(34, 34., 40.), (17, 74., 70.), (7, 170., 120.)];
    for (layer, (count, least, spread)) in FIRS.into_iter().enumerate() {
        let snow = rgb(scene.hills[layer]);
        for x in 0..width {
            let top = ridge(layer, x as f32 / w) * h;
            for y in (top.floor() as i32)..height as i32 {
                canvas.cover(x as i32, y, snow, y as f32 + 1. - top);
            }
        }
        let (fir, cap) = (rgb(scene.firs[layer]), rgb(scene.caps[layer]));
        let seed = 1000 * (layer as u32 + 1);
        for n in 0..count {
            // The near firs frame the scene: they keep to its sides.
            let mut at = chance(seed + n * 2);
            if layer == 2 {
                at = if n % 2 == 0 {
                    at * 0.24
                } else {
                    1. - at * 0.24
                };
            } else if layer == 1 {
                at = if n % 2 == 0 {
                    at * 0.42
                } else {
                    1. - at * 0.40
                };
            }
            let tall = (least + chance(seed + n * 2 + 1) * spread) * unit;
            let foot = ridge(layer, at) * h + tall * 0.06;
            canvas.fir(at * w, foot, tall, fir, cap);
        }
    }

    image::RgbaImage::from_fn(width, height, |x, y| {
        let [r, g, b] = canvas.pixels[(y * width + x) as usize].map(|c| c.round() as u8);
        image::Rgba([r, g, b, 255])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ircord_client::contract::ThemeBackground;
    use ircord_client::store::appearance::{background_floors, measure_tones};

    fn colour(pixel: &image::Rgba<u8>) -> u32 {
        (u32::from(pixel[0]) << 16) | (u32::from(pixel[1]) << 8) | u32::from(pixel[2])
    }

    /// A quarter-size picture: the same scene, quick to paint unoptimised.
    fn small(mode: Mode) -> image::RgbaImage {
        paint_sized(mode, WIDTH / 4, HEIGHT / 4)
    }

    #[test]
    fn text_reads_on_every_pixel_of_the_picture() {
        for mode in [Mode::Dark, Mode::Light] {
            let tokens = scheme_tokens(christmas::scheme(mode), None);
            let picture = small(mode);
            let mut seen = std::collections::HashSet::new();
            for pixel in picture.pixels() {
                let colour = colour(pixel);
                if seen.insert(colour) {
                    assert!(
                        readable(&tokens, colour),
                        "{mode:?}: {colour:06x}: text {:.2}, body {:.2}, muted {:.2}",
                        contrast(tokens.text, colour),
                        contrast(tokens.body, colour),
                        contrast(tokens.muted, colour),
                    );
                }
            }
            assert!(seen.len() > 50, "{mode:?}: a picture, not a flat colour");
            assert!(readable(&tokens, flake(mode)), "{mode:?}: a falling flake");
            assert!(
                contrast(flake(mode), tokens.main) >= 1.25,
                "{mode:?}: a flake shows"
            );
        }
    }

    #[test]
    fn the_picture_needs_no_cover_by_the_floors_a_personal_theme_is_held_to() {
        for mode in [Mode::Dark, Mode::Light] {
            let tokens = scheme_tokens(christmas::scheme(mode), None);
            let shrunk = image::imageops::resize(
                &small(mode),
                24,
                24,
                image::imageops::FilterType::Triangle,
            );
            let tones = measure_tones(shrunk.as_raw()).expect("an opaque picture");
            let background = ThemeBackground {
                tones: Some(tones.to_vec()),
                ..Default::default()
            };
            let (dim, _) = background_floors(&tokens, &background);
            assert_eq!(dim, 0, "{mode:?}: the lowest dim that keeps text readable");
            let drawn = christmas::compile(&Default::default(), mode, false)
                .backdrop
                .unwrap();
            assert!(drawn.dim * 100. >= dim as f32);
        }
    }

    #[test]
    fn the_picture_starts_as_the_conversations_background() {
        for mode in [Mode::Dark, Mode::Light] {
            let main = scheme_tokens(christmas::scheme(mode), None).main;
            let picture = small(mode);
            // The top edge, away from any star.
            let top: Vec<u32> = (0..picture.width())
                .map(|x| colour(picture.get_pixel(x, 0)))
                .collect();
            let same = top.iter().filter(|c| **c == main).count();
            assert!(
                same * 10 > top.len() * 9,
                "{mode:?}: {same} of {}",
                top.len()
            );
            // And it is the same picture every time.
            assert_eq!(picture, small(mode));
        }
    }

    #[test]
    fn there_is_a_scene_at_the_bottom() {
        for mode in [Mode::Dark, Mode::Light] {
            let picture = small(mode);
            let scene = scene(mode);
            let row = picture.height() - 2;
            let near = (0..picture.width())
                .filter(|x| colour(picture.get_pixel(*x, row)) == scene.hills[2])
                .count();
            assert!(
                near > picture.width() as usize / 2,
                "{mode:?}: the near hill"
            );
        }
    }
}
