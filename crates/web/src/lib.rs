//! IRCord's own web engine, for embedded players: V8 for script, html5ever
//! into its own document tree, an event loop, the network through reqwest,
//! and bindings generated from WebIDL. No GPUI: the app runs it in a child
//! process (`ircord --web-engine`, [`child`]), speaking [`protocol`], whose
//! home is `ircord_platform::web_engine` so the app reads the same bytes
//! without V8; the app shows the page in `features::link_cards`.
//!
//! The page is laid out and painted by Blitz (`ircord-web-render`, through
//! [`render::blitz`]). In the engine the app starts (`Config::video`), a
//! page's `<video>` and `<audio>` play through the system's player
//! (`ircord-web-media`, through [`video`]), with a `<video>`'s picture under
//! the page's; otherwise they run in the media shell of [`media`], which
//! decodes nothing.
//!
//! It shows YouTube's embed page and nothing else, also where a redirect
//! would lead (`Config::allow`), names itself honestly
//! ([`net::user_agent`]) and says it is embedded in IRCord
//! ([`net::EMBEDDER`]), on every hop. It injects nothing and filters
//! nothing on purpose; what it cannot run yet (frame documents with a
//! `src`, module scripts) is listed in the page's diagnostics. When it
//! cannot play honestly it asks the app for the link card
//! (`FromEngine::Fallback`), never for a workaround.

pub mod base64;
pub mod bindings;
pub mod child;
pub mod clone;
pub mod css;
pub mod dom;
pub mod events;
pub mod fetch;
pub mod host;
pub mod html;
pub mod input;
pub mod js;
pub mod media;
pub mod media_query;
pub mod net;
pub mod page;
pub mod render;
pub mod selector;
pub mod ump;
pub mod video;

pub use ircord_platform::web_engine::protocol;
pub use page::{Config, Page};
