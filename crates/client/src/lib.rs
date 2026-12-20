//! The IRCord client core, with no GPUI in it, so everything except drawing
//! is tested without a window.
//!
//! - [`address`]: server address rules.
//! - [`commands`]: slash commands, their arguments and autocomplete.
//! - [`config`]: the files kept between launches.
//! - [`copy_log`]: what copying a stretch of the timeline writes.
//! - [`credentials`]: the sign-in, in the operating system's credential store.
//! - [`browser_sign_in`]: signing in through the system browser (passkeys).
//! - [`e2ee`]: end-to-end encrypted direct messages (experimental).
//! - [`api`]: HTTP commands, one file per area of the contract.
//! - [`events`] and [`socket`]: the event socket with resume, replay and resync.
//! - [`store`]: the workspace and its pure `apply(event)`, with one sub-state
//!   file per feature.
//! - [`format`]: IRC formatting codes and links.
//! - [`client`]: the handle the app holds, with the generic `call`, and
//!   [`documents`]: the server's revisioned documents.
//! - [`features`] and [`irc`]: what a network allows, channel ranks.
//! - [`ircoid`]: the rules of the game behind About's logo.
//! - [`christmas`]: the look of the first day of Christmas, and when it is on.
//! - [`channel_modes`]: channel modes, list masks and the mask builder.
//! - [`search_filter`]: message search filters, recent searches and where
//!   results come from.
//! - [`voice`]: voice rooms and the call's rules, and the media layer's
//!   interface (`ircord-call` implements it).
//! - [`testing`] (feature `test-support`): a canned server and fixtures.

pub mod address;
pub mod api;
pub mod browser_sign_in;
pub mod channel_modes;
pub mod christmas;
pub mod client;
pub mod commands;
pub mod config;
pub mod copy_log;
pub mod credentials;
pub mod documents;
pub mod e2ee;
pub mod emoticons;
pub mod events;
pub mod features;
pub mod format;
pub mod irc;
pub mod ircoid;
pub mod search_filter;
pub mod socket;
pub mod store;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod voice;

pub use address::ServerAddress;
pub use client::Client;
pub use ircord_contract as contract;
