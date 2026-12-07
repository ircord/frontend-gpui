//! Layout and paint for the app's own web engine.
//!
//! A [`Page`] holds one document: its DOM, styled by Stylo and laid out by
//! Blitz (Taffy for boxes, Parley for text), and painted on the CPU by
//! `vello_cpu` into a premultiplied BGRA [`Picture`]. Each paint reports the
//! rectangles that changed, so a picture can be sent on in parts.
//!
//! This crate runs no script and opens no connection. The engine around it
//! drives it:
//!
//! - **The DOM.** Bindings build and change the tree through [`Page`]'s node
//!   methods, which are the one copy of the document; nodes are [`NodeId`]s.
//! - **Resources.** Stylesheets, fonts and pictures the page refers to come out
//!   of [`Page::take_resource_requests`]; the engine fetches them (with its own
//!   cookies, `Referer` and `User-Agent`) and hands the bytes back with
//!   [`Page::finish_resource`].
//! - **Frames.** [`Page::update`] restyles and lays out, [`Page::paint`]
//!   draws. Geometry scripts read ([`Page::bounding_client_rect`],
//!   [`Page::offset`], [`Page::client_box`], [`Page::scroll_box`],
//!   ResizeObserver entries) is current after [`Page::update`].
//! - **Media.** A `<video>` given to [`Page::attach_media`] is cut out of the
//!   picture, so the video's own picture can be drawn underneath it;
//!   [`Page::media_layers`] says where.
//!
//! What Blitz leaves out and this crate adds: inline SVG styled by CSS
//! ([`svg`]), `-webkit-line-clamp` ([`clamp`]), `matchMedia`, and the
//! cut-out for video.

mod clamp;
mod geometry;
mod media;
mod media_query;
mod page;
mod picture;
mod resources;
mod svg;

pub use blitz_dom::{CssRuleInfo, CssomError, NodeId};
pub use blitz_traits::shell::ColorScheme;
pub use geometry::{ClientBox, OffsetBox, Rect, ResizeEntry, ScrollBox};
pub use media::MediaLayer;
pub use page::{Page, PageConfig};
pub use picture::{Damage, Picture};
pub use resources::{ResourceId, ResourceRequest, ResourceResponse};
