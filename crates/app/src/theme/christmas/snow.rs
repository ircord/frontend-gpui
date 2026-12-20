//! A flurry of snow behind the conversation: a few dozen flakes set out
//! over a few seconds, fall once and are gone. It does not snow all day. A
//! flurry starts when the look comes on, when the window comes forward and
//! when another conversation is opened ([`flurry`]).
//!
//! Where a flake is depends only on the time since its flurry began
//! ([`flakes`]), so the motion is tested without a window. Frames are asked
//! for only while a flake is in the air and the window is active; between
//! flurries nothing runs at all. With reduced motion it does not snow.

use std::time::{Duration, Instant};

use gpui_kit::*;
use ircord_client::store::appearance::Mode;

use super::picture::{chance, flake};

/// The flakes of one flurry.
const FLAKES: u32 = 40;
/// They set out over this many seconds.
const SETTING_OUT: f32 = 7.;
/// The slowest flake's fall, in pixels a second; the fastest is twice it.
const SLOWEST: f32 = 42.;
/// How far above the top and below the bottom a flake is still drawn.
const MARGIN: f32 = 8.;
/// At most this many flurries overlap.
const AT_ONCE: usize = 2;
/// A new flurry waits until the last one is this old.
const APART: Duration = Duration::from_secs(4);

/// One flake in the air.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flake {
    pub x: f32,
    pub y: f32,
    /// Its diameter.
    pub size: f32,
    /// How solid it is, 0 to 1.
    pub solid: f32,
}

/// The flakes in the air `elapsed` seconds into a flurry over an area
/// `width` by `height`.
pub fn flakes(elapsed: f32, width: f32, height: f32) -> Vec<Flake> {
    (0..FLAKES)
        .filter_map(|n| {
            let of = |k: u32| chance(7000 + n * 8 + k);
            let aloft = elapsed - of(0) * SETTING_OUT;
            if aloft < 0. {
                return None;
            }
            // Larger flakes are nearer: they fall faster and show more.
            let near = of(1);
            let y = -MARGIN + aloft * SLOWEST * (1. + near);
            if y > height + MARGIN {
                return None;
            }
            let sway = (aloft * (0.9 + of(2) * 1.1) + of(3) * 6.3).sin() * (5. + of(4) * 11.);
            Some(Flake {
                x: of(5) * width + sway + aloft * 7.,
                y,
                size: 3. + near * 3.5,
                solid: 0.6 + near * 0.4,
            })
        })
        .collect()
}

/// How long a flurry lasts over an area `height` tall, in seconds: until
/// the last, slowest flake is past the bottom.
pub fn lasts(height: f32) -> f32 {
    SETTING_OUT + (height + 2. * MARGIN) / SLOWEST
}

#[derive(Default)]
struct Flurries {
    started: Vec<Instant>,
    /// Frames with flakes painted, for the tests.
    painted: usize,
}

impl Global for Flurries {}

/// Let it snow for a while, when the look is on and motion is not reduced.
pub fn flurry(cx: &mut App) {
    let theme = crate::theme::settled(cx);
    if !theme.christmas || theme.reduced_motion {
        return;
    }
    let flurries = cx.default_global::<Flurries>();
    let now = Instant::now();
    if flurries
        .started
        .last()
        .is_some_and(|last| now.duration_since(*last) < APART)
    {
        return;
    }
    if flurries.started.len() >= AT_ONCE {
        flurries.started.remove(0);
    }
    flurries.started.push(now);
    cx.refresh_windows();
}

/// Whether a flurry is under way.
pub fn snowing(cx: &App) -> bool {
    cx.try_global::<Flurries>()
        .is_some_and(|f| !f.started.is_empty())
}

/// Frames drawn with flakes in them so far; the tests read it.
pub fn painted(cx: &App) -> usize {
    cx.try_global::<Flurries>().map_or(0, |f| f.painted)
}

/// The snow over its parent, which should clip it; `None` when it is not
/// snowing. Put it behind what is read.
pub fn layer(cx: &App) -> Option<impl IntoElement + use<>> {
    let theme = crate::theme::get(cx);
    if !theme.christmas || theme.reduced_motion || !snowing(cx) {
        return None;
    }
    let mode = if theme.dark { Mode::Dark } else { Mode::Light };
    let color = crate::theme::hex(flake(mode));
    Some(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                // A window nobody looks at has no snow and asks for no frame;
                // coming forward starts a flurry of its own.
                if !window.is_window_active() {
                    cx.default_global::<Flurries>().started.clear();
                    return;
                }
                let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let now = Instant::now();
                let flurries = cx.default_global::<Flurries>();
                flurries
                    .started
                    .retain(|start| now.duration_since(*start).as_secs_f32() < lasts(height));
                if flurries.started.is_empty() {
                    return;
                }
                flurries.painted += 1;
                for start in &flurries.started {
                    for flake in flakes(now.duration_since(*start).as_secs_f32(), width, height) {
                        let origin = point(
                            bounds.origin.x + px(flake.x - flake.size / 2.),
                            bounds.origin.y + px(flake.y - flake.size / 2.),
                        );
                        let quad = Bounds::new(origin, size(px(flake.size), px(flake.size)));
                        window.paint_quad(
                            fill(quad, color.opacity(flake.solid)).corner_radii(px(flake.size)),
                        );
                    }
                }
                window.request_animation_frame();
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn a_flurry_begins_empty_fills_and_ends() {
        let (width, height) = (900., 700.);
        assert!(
            flakes(0., width, height).len() <= 1,
            "they set out one by one"
        );
        let most = (0..60)
            .map(|s| flakes(s as f32 * 0.5, width, height).len())
            .max()
            .unwrap();
        assert!(
            most > FLAKES as usize / 2,
            "most are in the air at once: {most}"
        );
        assert!(
            flakes(lasts(height), width, height).is_empty(),
            "all landed"
        );
        assert!(
            !flakes(lasts(height) * 0.7, width, height).is_empty(),
            "the slow ones are still falling well after the last set out"
        );
        // A taller area takes longer; none is endless.
        assert!(lasts(1400.) > lasts(700.));
        assert!(lasts(2160.) < 70.);
    }

    #[::core::prelude::v1::test]
    fn flakes_fall_and_stay_near_the_area() {
        let (width, height) = (900., 700.);
        // All have set out and, over an area this tall, none has landed.
        let before = flakes(8., width, 4000.);
        let after = flakes(8.5, width, 4000.);
        assert_eq!(before.len(), FLAKES as usize);
        for (a, b) in before.iter().zip(&after) {
            assert!(b.y > a.y, "down, never up");
            assert_eq!(a.size, b.size);
        }
        for step in 0..120 {
            for flake in flakes(step as f32 * 0.25, width, height) {
                assert!(flake.y >= -MARGIN && flake.y <= height + MARGIN);
                assert!((3. ..=6.5).contains(&flake.size));
                assert!((0.6..=1.).contains(&flake.solid));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn the_same_moment_is_the_same_picture() {
        assert_eq!(flakes(5.25, 800., 600.), flakes(5.25, 800., 600.));
    }
}
