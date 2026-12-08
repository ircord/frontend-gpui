//! Where layout and painting plug in.
//!
//! The engine core keeps the document; a [`Renderer`] keeps whatever layout
//! tree it needs, fed by the mutation log (`Dom::take_mutations`), and paints
//! it to a BGRA picture the app shows. The core uses it for a picture after
//! each rendering opportunity, the node under the pointer, the geometry
//! scripts ask for, the resources the page's style needs fetched, and where
//! each `<video>`'s picture goes. The engine's renderer is
//! [`blitz::BlitzRenderer`], over `ircord-web-render`.

pub mod blitz;

use url::Url;

use crate::dom::{Dom, Mutation, NodeId};
use crate::protocol::Cursor;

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

#[derive(Clone, Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, blue, green, red, alpha, premultiplied.
    pub bgra: Vec<u8>,
}

/// A stylesheet, font or picture the renderer needs; the engine fetches it
/// with its own network (cookies, `Referer`, honest `User-Agent`) and
/// answers with [`Renderer::finish_resource`].
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceRequest {
    pub id: u64,
    pub url: Url,
}

/// A fetched resource.
#[derive(Clone, Debug)]
pub struct Resource {
    /// After redirects.
    pub url: Url,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// Where a `<video>`'s picture goes under the page picture, in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaLayer {
    pub node: NodeId,
    /// The element's border box.
    pub rect: Rect,
    /// The part of `rect` no ancestor or the viewport clips.
    pub visible: Rect,
    /// What shows around the picture, premultiplied BGRA: the element's
    /// own background, black where it has none (what is behind a player).
    pub background: [u8; 4],
    /// How the picture fits the box: the element's `object-fit`.
    pub fit: ircord_web_media::Fit,
}

pub trait Renderer {
    fn set_viewport(&mut self, viewport: Viewport);
    /// The document changed by `mutations` since the last call; `document`
    /// is the top document.
    fn update(&mut self, dom: &Dom, document: NodeId, mutations: &[Mutation]);
    /// Paint, if anything changed since the last picture. Every `<video>`
    /// is left as a transparent cut-out, for its picture to go under it
    /// ([`Renderer::media_layers`]).
    fn paint(&mut self, dom: &Dom) -> Option<Picture>;
    /// The node at a point in CSS pixels.
    fn hit_test(&self, dom: &Dom, x: f32, y: f32) -> Option<NodeId>;
    /// The node's border box, for `getBoundingClientRect` and friends.
    fn border_box(&self, dom: &Dom, node: NodeId) -> Option<Rect>;
    /// Something will change at the next update without a mutation: a
    /// resource arrived, a transition or animation runs, the pointer moved.
    fn needs_frame(&self) -> bool {
        false
    }
    /// The resources asked for since the last call.
    fn take_resource_requests(&mut self) -> Vec<ResourceRequest> {
        Vec::new()
    }
    fn finish_resource(&mut self, _id: u64, _result: Result<Resource, String>) {}
    /// The pointer is at (x, y) in CSS pixels, or left the page: `:hover`.
    fn set_pointer(&mut self, _at: Option<(f32, f32)>) {}
    /// The cursor the page's style asks for at (x, y).
    fn cursor_at(&self, _x: f32, _y: f32) -> Cursor {
        Cursor::Default
    }
    /// A `<video>`'s natural size, once known, which CSS sizes it by.
    fn set_media_size(&mut self, _node: NodeId, _width: u32, _height: u32) {}
    /// Where each shown `<video>` is, current after the last update.
    fn media_layers(&self) -> Vec<MediaLayer> {
        Vec::new()
    }
    /// Whether a media query list matches, answered as the page's own
    /// `@media` rules are, so `matchMedia` and the styles agree. `None`
    /// leaves it to the engine's own evaluator ([`crate::media_query`]).
    fn match_media(&mut self, _query: &str) -> Option<bool> {
        None
    }
}
