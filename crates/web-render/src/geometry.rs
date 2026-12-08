//! The geometry scripts read, in CSS pixels.

use blitz_dom::{BoundingRect, NodeId};

/// A rectangle in CSS pixels. Client rects are relative to the viewport,
/// as `getBoundingClientRect` returns them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }
}

impl From<BoundingRect> for Rect {
    fn from(rect: BoundingRect) -> Self {
        Rect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }
}

/// `offsetLeft`, `offsetTop`, `offsetWidth`, `offsetHeight` and
/// `offsetParent`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetBox {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub parent: Option<NodeId>,
}

/// `clientLeft`, `clientTop`, `clientWidth` and `clientHeight`: the border
/// widths, and the padding box without scrollbars.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClientBox {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// `scrollLeft`, `scrollTop`, `scrollWidth` and `scrollHeight`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollBox {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// One ResizeObserver observation: an observed element's size changed (or
/// was seen for the first time) in the last [`crate::Page::update`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResizeEntry {
    pub node: NodeId,
    pub border_box_width: f64,
    pub border_box_height: f64,
    pub content_box_width: f64,
    pub content_box_height: f64,
}
