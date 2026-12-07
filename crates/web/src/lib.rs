//! IRCord's own web engine, for embedded players: V8 for script, html5ever
//! into its own document tree, an event loop, the network through reqwest,
//! and bindings generated from WebIDL. No GPUI: the app runs it in a child
//! process (`ircord --web-engine`, [`child`]) and is meant to show the
//! pictures it sends ([`protocol`]); that side of the app is still to come.
//!
//! It shows YouTube's embed page and nothing else, also where a redirect
//! would lead (`Config::allow`), names itself honestly
//! ([`net::user_agent`]) and says it is embedded in IRCord
//! ([`net::EMBEDDER`]), on every hop. It injects nothing and filters
//! nothing on purpose; what it cannot run yet (frame documents with a
//! `src`, module scripts) is listed in the page's diagnostics. When it
//! cannot play honestly it asks the app for the link card
//! (`FromEngine::Fallback`), never for a workaround.

pub mod bindings;
pub mod child;
pub mod dom;
pub mod events;
pub mod host;
pub mod html;
pub mod input;
pub mod js;
pub mod net;
pub mod page;
pub mod protocol;
pub mod render;
pub mod ump;

pub use page::{Config, Page};
