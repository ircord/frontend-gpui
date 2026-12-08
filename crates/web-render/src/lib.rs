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
//! - **The DOM.** The engine core (`ircord-web`) keeps its own document and
//!   reports every change in its mutation log; its
//!   `render::blitz::BlitzRenderer` implements the core's `render::Renderer`
//!   with a [`Page`] and replays those changes through the node methods
//!   ([`Page::create_element`], [`Page::create_text`],
//!   [`Page::create_comment`], [`Page::append_child`],
//!   [`Page::insert_before`], [`Page::remove`], [`Page::drop_node`],
//!   [`Page::set_qualified_attribute`], [`Page::set_text`]) and keeps a map
//!   between the core's node IDs and [`NodeId`]s.
//!   `Renderer::border_box` is [`Page::bounding_client_rect`] and
//!   `Renderer::hit_test` is [`Page::element_from_point`].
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
//! What Blitz leaves out and this crate adds, without changing the page's
//! DOM or stylesheets:
//!
//! - inline SVG painted with the page's CSS (`svg.rs`), and the bounds of
//!   what each element inside it draws;
//! - `-webkit-line-clamp`, as user-agent `max-height` rules (`clamp.rs`);
//! - client rects through CSS transforms, and without a scroll container's
//!   own scroll (`Page::client_rects`);
//! - `box-sizing: border-box` for buttons, as in every browser's user-agent
//!   sheet;
//! - `matchMedia` (`media_query.rs`);
//! - the cut-out for video (`media.rs`).

mod clamp;
mod geometry;
mod media;
mod media_query;
mod page;
mod picture;
mod resources;
mod svg;

pub use blitz_dom::{CssRuleInfo, CssomError, NodeId, QualName};
pub use blitz_traits::shell::ColorScheme;
pub use geometry::{ClientBox, OffsetBox, Rect, ResizeEntry, ScrollBox};
pub use media::MediaLayer;
pub use page::{Page, PageConfig};
pub use picture::{Damage, Picture};
pub use resources::{ResourceId, ResourceRequest, ResourceResponse};
