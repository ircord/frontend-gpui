//! The web engine's `<video>`, for the path without Media Source Extensions:
//! the page sets `video.src` to an ordinary progressive file (YouTube's 360p
//! H.264 MP4), and the system's own player plays it through
//! `ircord_platform::video` (the `ircord-video` GStreamer helper on Linux,
//! `AVPlayer` on macOS, `MediaPlayer` on Windows).
//!
//! - [`MediaElement`] is what the page's `HTMLMediaElement` binding calls:
//!   `src`, `load()`, `play()`, `pause()`, `currentTime`, volume, rate, and
//!   the attributes it reads back. [`MediaElement::tick`] polls the player
//!   and returns, in order, the events to fire at the element and the
//!   `play()` promises to settle, as a browser would queue them.
//! - The request for the video is made by the player, with the headers the
//!   page's engine gives it through [`Requests`]: its own name, the page as
//!   referrer and its cookies for the address. A redirect is followed here,
//!   with the headers for the new address, so a cookie never goes to an
//!   address it was not chosen for. Only the Linux player sends headers; on
//!   Windows and macOS a request with any is refused, and the page falls
//!   back as for a source it cannot play.
//! - [`compose`] puts the video picture under the page picture, which shows
//!   it through the transparent hole `ircord-web-render` cuts for a
//!   `<video>` given to its `Page::attach_media`; [`MediaElement::video_width`]
//!   and `video_height` are what its `Page::set_media_size` sizes it by.
//!
//! - [`mse`] is Media Source Extensions for the adaptive path: the byte
//!   stream formats (fragmented MP4, WebM), the source buffers' algorithms
//!   and the hand-over of their frames to a decoder.
//!
//! Nothing here knows GPUI, a JavaScript engine or the page's layout. The
//! engine (`ircord-web`) uses it in its `video` module, which its
//! `HTMLMediaElement` binding calls when the page has a player (the engine
//! the app starts): one [`MediaElement`] per element the page sets up,
//! [`Requests`] from its network (its User-Agent, the document as referrer,
//! the jar's cookies for the address, `HttpOnly` ones included), ticked by
//! its event loop, and the picture it sends the app is [`compose`]'s.
mod can_play;
pub mod compose;
mod element;
pub mod mse;

pub use can_play::{CanPlay, can_play_type};
pub use compose::{Fit, Layer, Rect, compose};
pub use element::{
    Event, MediaElement, MediaError, MediaErrorCode, NetworkState, Opener, ReadyState, Rejection,
    Requests, System, Task,
};
pub use ircord_platform::video::{Frame, Headers, State, Video};
pub use url;
