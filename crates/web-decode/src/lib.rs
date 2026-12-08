//! The web engine's own decoders, for Media Source Extensions: what a page
//! appends to its source buffers is decoded here, on the processor, the same
//! way on every system, and played with picture and sound in step.
//!
//! Nothing uses it yet: the source buffers that feed it (stream C1 of
//! ircord/issues#246) are written alongside, and `crates/web` still answers
//! `isTypeSupported` with its own `media::is_type_supported` (H.264 for the
//! counting shell), which they replace with [`supports`].
//!
//! - [`support`] says which types the engine is to take (`isTypeSupported`):
//!   AV1, VP9, Opus and AAC-LC, up to 1080p at 30 frames, 8-bit, standard
//!   dynamic range, stereo. YouTube's player offers this engine H.264, VP9
//!   and AV1 video and AAC and Opus sound; told this, it picks AV1 and Opus,
//!   or VP9 where its AV1 is HDR only.
//! - [`Player`] takes the tracks ([`Track`]) and coded frames ([`Sample`])
//!   of the source buffers and is to be driven by the media element as
//!   `ircord_platform::video::Video`, the face of the system's player for a
//!   plain URL: play, pause, seek, volume, the position, and BGRA pictures
//!   at the size asked for, which `ircord-web-media`'s `compose` puts under
//!   the page.
//! - The decoders are Rust: AV1 is rav1d (dav1d's port), VP9 `rusty_vp9`,
//!   Opus `opus-pure`, AAC Symphonia's. None of them links anything from the
//!   system or compiles C, so the three systems decode with the same code,
//!   the one tested here. Sound goes out through `ircord_platform::audio`
//!   (rodio, on each system's sound interface).
//!
//! Nothing here knows GPUI, a JavaScript engine or a container format: the
//! source buffers parse MP4 and WebM (see [`track`] for what this crate
//! expects of them). Nothing is written to disk.

mod aac;
mod av1;
#[cfg(test)]
mod bench;
mod codec;
mod opus;
pub mod picture;
mod player;
pub mod support;
#[cfg(test)]
mod testdata;
pub mod track;
mod vp9;

pub use player::{Kind, Need, Player, Sound};
pub use support::supports;
pub use track::{Codec, Sample, Track};
