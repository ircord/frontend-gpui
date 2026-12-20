//! A string of lights along the top edge of the workspace card: a thin
//! wire hanging in shallow loops from pin to pin, with a small coloured
//! bulb every few fingers. It is drawn, not laid out, and takes no pointer:
//! the header under it works as before. Nothing in it moves.

use gpui_kit::*;

use crate::theme::{Theme, hex};

/// The room the string takes at the top of the card.
pub const HEIGHT: f32 = 16.;
/// From pin to pin.
const SPAN: f32 = 68.;
/// How far the wire hangs at the middle of a span.
const SAG: f32 = 5.;
/// The wire's height at a pin.
const PIN: f32 = 1.5;
/// Bulbs to a span.
const BULBS: u32 = 2;
const BULB: f32 = 5.;
const GLOW: f32 = 13.;

/// The bulbs' colours in order, by night and by day.
const NIGHT: [u32; 4] = [0xf0625a, 0xf5c95c, 0x58c48e, 0x74b3ec];
const DAY: [u32; 4] = [0xd4403c, 0xdb9d1c, 0x2e9a68, 0x3d86c9];

/// How far the wire hangs `x` along the string.
fn hang(x: f32) -> f32 {
    let along = (x / SPAN).fract();
    PIN + SAG * 4. * along * (1. - along)
}

/// Where the bulbs of a string `width` long are: x along it, y of the
/// bulb's middle, and which colour.
pub fn bulbs(width: f32) -> Vec<(f32, f32, usize)> {
    let step = SPAN / BULBS as f32;
    let count = (width / step).floor() as usize;
    (0..count)
        .map(|n| {
            let x = step * (n as f32 + 0.5);
            (x, hang(x) + BULB / 2. + 1., n % NIGHT.len())
        })
        .collect()
}

/// How many bulbs the last frame drew, for the tests.
#[derive(Default)]
struct Drawn(usize);

impl Global for Drawn {}

/// Take the count of bulbs drawn since it was last taken.
pub fn take_drawn(cx: &mut App) -> usize {
    std::mem::take(&mut cx.default_global::<Drawn>().0)
}

/// The string over the top of its parent, when the look is on.
pub fn string(theme: &Theme) -> Option<impl IntoElement + use<>> {
    if !theme.christmas {
        return None;
    }
    let colours = if theme.dark { NIGHT } else { DAY };
    let wire = theme.faint.opacity(if theme.dark { 0.55 } else { 0.7 });
    let glow = if theme.dark { 0.20 } else { 0.14 };
    // Clear of the card's rounded corners.
    let inset = f32::from(theme.radius_large) + 4.;
    Some(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let width = f32::from(bounds.size.width) - 2. * inset;
                if width < SPAN {
                    return;
                }
                let top = bounds.origin.y;
                // The wire as one thin filled band: along its top, back
                // along its bottom.
                let length = (width / SPAN).floor() * SPAN;
                // Whole spans only, in the middle of the edge.
                let left = bounds.origin.x + px(inset + (width - length) / 2.);
                let steps = (length / 4.).ceil() as usize;
                let at = |n: usize, thick: f32| {
                    let x = length * n as f32 / steps as f32;
                    // The last point is a pin, not the start of a span.
                    let y = if n == steps { PIN } else { hang(x) };
                    point(left + px(x), top + px(y + thick))
                };
                let mut path = PathBuilder::fill();
                path.move_to(at(0, 0.));
                for n in 1..=steps {
                    path.line_to(at(n, 0.));
                }
                for n in (0..=steps).rev() {
                    path.line_to(at(n, 1.));
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, wire);
                }
                let hung = bulbs(length);
                cx.default_global::<Drawn>().0 += hung.len();
                for (x, y, colour) in hung {
                    let colour = hex(colours[colour]);
                    let disc = |across: f32| {
                        Bounds::new(
                            point(left + px(x - across / 2.), top + px(y - across / 2.)),
                            size(px(across), px(across)),
                        )
                    };
                    window
                        .paint_quad(fill(disc(GLOW), colour.opacity(glow)).corner_radii(px(GLOW)));
                    window.paint_quad(fill(disc(BULB), colour).corner_radii(px(BULB)));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(px(HEIGHT)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn the_wire_hangs_from_pin_to_pin() {
        assert_eq!(hang(0.), PIN);
        assert!((hang(SPAN / 2.) - (PIN + SAG)).abs() < 0.001);
        assert!((hang(SPAN * 3.) - PIN).abs() < 0.01);
        assert!(hang(SPAN * 0.25) < hang(SPAN * 0.5));
    }

    #[::core::prelude::v1::test]
    fn bulbs_fill_the_string_and_stay_in_its_room() {
        let all = bulbs(SPAN * 5.);
        assert_eq!(all.len(), 10);
        for (x, y, colour) in &all {
            assert!(*x > 0. && *x < SPAN * 5.);
            assert!(y + GLOW / 2. <= HEIGHT, "the glow fits: {y}");
            assert!(y - GLOW / 2. >= -3.);
            assert!(*colour < NIGHT.len());
        }
        // Neighbours differ in colour.
        assert!(all.windows(2).all(|pair| pair[0].2 != pair[1].2));
        assert!(bulbs(10.).is_empty());
    }
}
