//! Where layout and painting plug in.
//!
//! The engine core keeps the document; a [`Renderer`] keeps whatever layout
//! tree it needs, fed by the mutation log (`Dom::take_mutations`), and paints
//! it to a BGRA picture the app shows. The core uses it for three things:
//! a picture after each rendering opportunity, the node under the pointer,
//! and the geometry scripts ask for. Until a real renderer is plugged in,
//! [`NoRenderer`] draws nothing and every box is empty.

use crate::dom::{Dom, Mutation, NodeId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Device pixels.
    pub width: u32,
    pub height: u32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 640,
            height: 360,
            scale: 1.0,
        }
    }
}

/// A box in CSS pixels, relative to the viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, blue, green, red, alpha, premultiplied.
    pub bgra: Vec<u8>,
}

pub trait Renderer {
    fn set_viewport(&mut self, viewport: Viewport);
    /// The document changed by `mutations` since the last call; `document`
    /// is the top document.
    fn update(&mut self, dom: &Dom, document: NodeId, mutations: &[Mutation]);
    /// Paint, if anything changed since the last picture.
    fn paint(&mut self, dom: &Dom) -> Option<Picture>;
    /// The node at a point in CSS pixels.
    fn hit_test(&self, dom: &Dom, x: f32, y: f32) -> Option<NodeId>;
    /// The node's border box, for `getBoundingClientRect` and friends.
    fn border_box(&self, dom: &Dom, node: NodeId) -> Option<Rect>;
    /// Whether a media query list matches, answered as the page's own
    /// `@media` rules are, so `matchMedia` and the styles agree. `None`
    /// leaves it to the engine's own evaluator ([`crate::media_query`]).
    fn match_media(&mut self, _query: &str) -> Option<bool> {
        None
    }
}

pub struct NoRenderer;

impl Renderer for NoRenderer {
    fn set_viewport(&mut self, _viewport: Viewport) {}
    fn update(&mut self, _dom: &Dom, _document: NodeId, _mutations: &[Mutation]) {}
    fn paint(&mut self, _dom: &Dom) -> Option<Picture> {
        None
    }
    fn hit_test(&self, _dom: &Dom, _x: f32, _y: f32) -> Option<NodeId> {
        None
    }
    fn border_box(&self, _dom: &Dom, _node: NodeId) -> Option<Rect> {
        None
    }
}
