//! `<video>` in the page: a hole the video's own picture shows through.
//!
//! The page picture is drawn over the video picture. An attached media
//! element paints as a transparent cut-out at its place in paint order, so
//! everything the page draws behind it (the player's black background) is
//! removed there and everything drawn after it (the controls) stays.

use std::sync::{Arc, Mutex};

use anyrender::RenderContext;
use anyrender::{PaintScene, Scene};
use blitz_dom::node::ComputedStyles;
use blitz_dom::{IntrinsicSizes, NodeId, Widget};
use kurbo::{Affine, Rect as KurboRect};
use peniko::{BlendMode, Color, Compose, Fill, Mix};

use crate::Rect;

/// Where a video picture goes, in CSS pixels relative to the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaLayer {
    pub node: NodeId,
    /// The element's border box.
    pub rect: Rect,
    /// The part of `rect` not clipped by an ancestor or the viewport.
    pub visible: Rect,
}

/// Shared between the page and the widget: the video's natural size.
pub(crate) type NaturalSize = Arc<Mutex<Option<(f32, f32)>>>;

pub(crate) struct MediaHole {
    pub(crate) size: NaturalSize,
}

impl Widget for MediaHole {
    fn intrinsic_sizes(&self) -> IntrinsicSizes {
        let size = *self.size.lock().unwrap_or_else(|e| e.into_inner());
        match size {
            Some((width, height)) if width > 0.0 && height > 0.0 => IntrinsicSizes {
                width: Some(width),
                height: Some(height),
                ratio: Some(width / height),
            },
            // No metadata yet: no natural size, so the element takes HTML's
            // default object size (300x150) where CSS leaves it open.
            _ => IntrinsicSizes::default(),
        }
    }

    fn paint(
        &mut self,
        _render_ctx: &mut dyn RenderContext,
        _styles: &ComputedStyles,
        width: u32,
        height: u32,
        _scale: f64,
    ) -> Scene {
        let mut scene = Scene::new();
        let rect = KurboRect::new(0.0, 0.0, width as f64, height as f64);
        scene.push_layer(
            Fill::NonZero,
            BlendMode::new(Mix::Normal, Compose::Clear),
            1.0,
            Affine::IDENTITY,
            &rect,
            None,
            None,
        );
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::BLACK,
            None,
            &rect,
            Default::default(),
        );
        scene.pop_layer();
        scene
    }
}
