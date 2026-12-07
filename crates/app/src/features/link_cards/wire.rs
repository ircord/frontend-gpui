//! The picture and input protocol between the app and its web engine, a
//! child process (`ircord --web-engine`) that runs a provider's player and
//! paints it to BGRA pictures.
//!
//! The app writes [`ToEngine`] messages to the engine's standard input and
//! reads [`FromEngine`] messages from its standard output. Each message is
//! one frame:
//!
//! ```text
//! u32 length (little-endian) of what follows
//! u8  tag
//! …   the fields in order: integers little-endian, f32 as IEEE bits,
//!     bool as one byte, a string as u32 length + UTF-8, a picture's
//!     pixels as width × height × 4 bytes (B, G, R, A)
//! ```
//!
//! Sizes and positions are CSS pixels of the page; `scale` is device
//! pixels per CSS pixel, so a picture is `width × scale` by
//! `height × scale`. Nothing here depends on GPUI, so the engine side can
//! share it.

use std::io::{self, Read, Write};

/// The protocol's version, sent by the engine in [`FromEngine::Ready`].
pub const VERSION: u32 = 1;

/// No frame is larger: a 4K picture fits, a corrupt length does not
/// allocate gigabytes.
pub const MAX_FRAME: usize = 64 * 1024 * 1024;

/// Keys held with a pointer or key event, one bit each.
pub mod modifiers {
    pub const SHIFT: u8 = 1;
    pub const CONTROL: u8 = 2;
    pub const ALT: u8 = 4;
    /// Command on macOS, the Windows key elsewhere.
    pub const META: u8 = 8;
}

/// What a pointer did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Move = 0,
    Down = 1,
    Up = 2,
    /// It left the page.
    Leave = 3,
}

/// A mouse button, numbered as the DOM's `MouseEvent.button`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Main = 0,
    Middle = 1,
    Secondary = 2,
}

/// What the page's player is doing, as the engine sees its media element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PageState {
    /// Loading the page or the player.
    #[default]
    Loading = 0,
    /// Loaded; nothing plays.
    Idle = 1,
    Playing = 2,
    Paused = 3,
    Ended = 4,
}

/// The pointer's shape over the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Cursor {
    #[default]
    Default = 0,
    Pointer = 1,
    Text = 2,
}

/// The app to the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum ToEngine {
    /// Load the player at `url`, laid out at `width` by `height`. Sent once,
    /// first.
    Load {
        url: String,
        width: u32,
        height: u32,
        scale: f32,
    },
    /// The page's box or the screen's scale changed.
    Resize { width: u32, height: u32, scale: f32 },
    /// A pointer event at `x`, `y` in the page.
    Pointer {
        kind: Pointer,
        x: f32,
        y: f32,
        button: Button,
        modifiers: u8,
        /// The click count of a press (1, 2 for a double click), else 0.
        clicks: u8,
    },
    /// A wheel or trackpad scroll at `x`, `y`, in CSS pixels.
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        modifiers: u8,
    },
    /// A key, while the page has the keyboard. `key` is GPUI's name for it
    /// (`space`, `left`, `k`); `text` what it types, if anything.
    Key {
        down: bool,
        key: String,
        text: Option<String>,
        modifiers: u8,
        repeat: bool,
    },
    /// The page gained or lost the keyboard.
    Focus(bool),
    /// The page went off screen (stop painting) or came back.
    Visible(bool),
    /// Pause whatever plays, as the person pausing it would.
    Pause,
    /// Shut down; the app closes the pipe after this.
    Close,
}

/// A picture of the whole page.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Goes up by one with every new picture.
    pub serial: u64,
    /// Device pixels.
    pub width: u32,
    pub height: u32,
    /// `width × height × 4` bytes, B, G, R, A.
    pub bgra: Vec<u8>,
}

/// The engine to the app.
#[derive(Clone, Debug, PartialEq)]
pub enum FromEngine {
    /// The engine started; `engine` is the name it gives sites (its
    /// User-Agent product, such as `IRCordEngine/0.1`).
    Ready {
        version: u32,
        engine: String,
    },
    Picture(Picture),
    State(PageState),
    /// The provider's stream-protection status: 1 is fine, anything else
    /// means the provider does not trust the engine, and the app shows the
    /// card that opens the browser instead.
    Protection(u8),
    /// The engine cannot run this player; the app shows the card instead.
    Failed(String),
    /// The page asked to open a link: the app opens it in the browser.
    OpenUrl(String),
    Cursor(Cursor),
}

/// A message the protocol carries in one direction.
pub trait Message: Sized {
    fn encode(&self, out: &mut Vec<u8>);
    fn decode(tag: u8, body: &mut Body<'_>) -> io::Result<Self>;
}

/// Write `message` as one frame.
pub fn write<M: Message>(w: &mut impl Write, message: &M) -> io::Result<()> {
    let mut frame = vec![0; 4];
    message.encode(&mut frame);
    let len = u32::try_from(frame.len() - 4).map_err(|_| invalid("frame too large"))?;
    frame[..4].copy_from_slice(&len.to_le_bytes());
    w.write_all(&frame)?;
    w.flush()
}

/// Read one frame; `None` at a clean end of the stream (between frames).
pub fn read<M: Message>(r: &mut impl Read) -> io::Result<Option<M>> {
    let mut len = [0; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 {
        return Err(invalid("empty frame"));
    }
    if len > MAX_FRAME {
        return Err(invalid("frame too large"));
    }
    let mut frame = vec![0; len];
    r.read_exact(&mut frame)?;
    let mut body = Body(&frame[1..]);
    let message = M::decode(frame[0], &mut body)?;
    if !body.0.is_empty() {
        return Err(invalid("trailing bytes"));
    }
    Ok(Some(message))
}

fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// What is left of a frame being decoded.
pub struct Body<'a>(&'a [u8]);

impl Body<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(invalid("frame too short"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn bool(&mut self) -> io::Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("bad bool")),
        }
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> io::Result<f32> {
        let v = f32::from_bits(self.u32()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(invalid("not a number"))
        }
    }
    fn string(&mut self) -> io::Result<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| invalid("bad UTF-8"))
    }
    fn option_string(&mut self) -> io::Result<Option<String>> {
        Ok(if self.bool()? {
            Some(self.string()?)
        } else {
            None
        })
    }
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_f32(out: &mut Vec<u8>, v: f32) {
    put_u32(out, v.to_bits());
}
fn put_string(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

impl Pointer {
    fn from(v: u8) -> io::Result<Self> {
        Ok(match v {
            0 => Self::Move,
            1 => Self::Down,
            2 => Self::Up,
            3 => Self::Leave,
            _ => return Err(invalid("bad pointer kind")),
        })
    }
}

impl Button {
    fn from(v: u8) -> io::Result<Self> {
        Ok(match v {
            0 => Self::Main,
            1 => Self::Middle,
            2 => Self::Secondary,
            _ => return Err(invalid("bad button")),
        })
    }
}

impl PageState {
    fn from(v: u8) -> io::Result<Self> {
        Ok(match v {
            0 => Self::Loading,
            1 => Self::Idle,
            2 => Self::Playing,
            3 => Self::Paused,
            4 => Self::Ended,
            _ => return Err(invalid("bad state")),
        })
    }
}

impl Cursor {
    /// An unknown shape is the default one: a newer engine may know more.
    fn from(v: u8) -> Self {
        match v {
            1 => Self::Pointer,
            2 => Self::Text,
            _ => Self::Default,
        }
    }
}

impl Message for ToEngine {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Self::Load {
                url,
                width,
                height,
                scale,
            } => {
                out.push(1);
                put_string(out, url);
                put_u32(out, *width);
                put_u32(out, *height);
                put_f32(out, *scale);
            }
            Self::Resize {
                width,
                height,
                scale,
            } => {
                out.push(2);
                put_u32(out, *width);
                put_u32(out, *height);
                put_f32(out, *scale);
            }
            Self::Pointer {
                kind,
                x,
                y,
                button,
                modifiers,
                clicks,
            } => {
                out.push(3);
                out.push(*kind as u8);
                put_f32(out, *x);
                put_f32(out, *y);
                out.push(*button as u8);
                out.push(*modifiers);
                out.push(*clicks);
            }
            Self::Wheel {
                x,
                y,
                dx,
                dy,
                modifiers,
            } => {
                out.push(4);
                put_f32(out, *x);
                put_f32(out, *y);
                put_f32(out, *dx);
                put_f32(out, *dy);
                out.push(*modifiers);
            }
            Self::Key {
                down,
                key,
                text,
                modifiers,
                repeat,
            } => {
                out.push(5);
                out.push(*down as u8);
                put_string(out, key);
                match text {
                    Some(text) => {
                        out.push(1);
                        put_string(out, text);
                    }
                    None => out.push(0),
                }
                out.push(*modifiers);
                out.push(*repeat as u8);
            }
            Self::Focus(on) => {
                out.push(6);
                out.push(*on as u8);
            }
            Self::Visible(on) => {
                out.push(7);
                out.push(*on as u8);
            }
            Self::Pause => out.push(8),
            Self::Close => out.push(9),
        }
    }

    fn decode(tag: u8, b: &mut Body<'_>) -> io::Result<Self> {
        Ok(match tag {
            1 => Self::Load {
                url: b.string()?,
                width: b.u32()?,
                height: b.u32()?,
                scale: b.f32()?,
            },
            2 => Self::Resize {
                width: b.u32()?,
                height: b.u32()?,
                scale: b.f32()?,
            },
            3 => Self::Pointer {
                kind: Pointer::from(b.u8()?)?,
                x: b.f32()?,
                y: b.f32()?,
                button: Button::from(b.u8()?)?,
                modifiers: b.u8()?,
                clicks: b.u8()?,
            },
            4 => Self::Wheel {
                x: b.f32()?,
                y: b.f32()?,
                dx: b.f32()?,
                dy: b.f32()?,
                modifiers: b.u8()?,
            },
            5 => Self::Key {
                down: b.bool()?,
                key: b.string()?,
                text: b.option_string()?,
                modifiers: b.u8()?,
                repeat: b.bool()?,
            },
            6 => Self::Focus(b.bool()?),
            7 => Self::Visible(b.bool()?),
            8 => Self::Pause,
            9 => Self::Close,
            _ => return Err(invalid("unknown message")),
        })
    }
}

impl Message for FromEngine {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Self::Ready { version, engine } => {
                out.push(1);
                put_u32(out, *version);
                put_string(out, engine);
            }
            Self::Picture(p) => {
                out.push(2);
                out.extend_from_slice(&p.serial.to_le_bytes());
                put_u32(out, p.width);
                put_u32(out, p.height);
                out.extend_from_slice(&p.bgra);
            }
            Self::State(s) => {
                out.push(3);
                out.push(*s as u8);
            }
            Self::Protection(status) => {
                out.push(4);
                out.push(*status);
            }
            Self::Failed(why) => {
                out.push(5);
                put_string(out, why);
            }
            Self::OpenUrl(url) => {
                out.push(6);
                put_string(out, url);
            }
            Self::Cursor(c) => {
                out.push(7);
                out.push(*c as u8);
            }
        }
    }

    fn decode(tag: u8, b: &mut Body<'_>) -> io::Result<Self> {
        Ok(match tag {
            1 => Self::Ready {
                version: b.u32()?,
                engine: b.string()?,
            },
            2 => {
                let serial = b.u64()?;
                let (width, height) = (b.u32()?, b.u32()?);
                let n = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(4))
                    .filter(|n| *n <= MAX_FRAME)
                    .ok_or_else(|| invalid("picture too large"))?;
                Self::Picture(Picture {
                    serial,
                    width,
                    height,
                    bgra: b.take(n)?.to_vec(),
                })
            }
            3 => Self::State(PageState::from(b.u8()?)?),
            4 => Self::Protection(b.u8()?),
            5 => Self::Failed(b.string()?),
            6 => Self::OpenUrl(b.string()?),
            7 => Self::Cursor(Cursor::from(b.u8()?)),
            _ => return Err(invalid("unknown message")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round<M: Message + PartialEq + std::fmt::Debug + Clone>(messages: &[M]) {
        let mut bytes = Vec::new();
        for m in messages {
            write(&mut bytes, m).unwrap();
        }
        let mut r = bytes.as_slice();
        for m in messages {
            assert_eq!(read::<M>(&mut r).unwrap().as_ref(), Some(m));
        }
        assert_eq!(read::<M>(&mut r).unwrap(), None, "a clean end");
    }

    #[test]
    fn every_message_to_the_engine_reads_back() {
        round(&[
            ToEngine::Load {
                url: "https://www.youtube.com/embed/x?é".into(),
                width: 480,
                height: 270,
                scale: 1.5,
            },
            ToEngine::Resize {
                width: 1,
                height: 2,
                scale: 2.0,
            },
            ToEngine::Pointer {
                kind: Pointer::Down,
                x: 10.5,
                y: -3.0,
                button: Button::Secondary,
                modifiers: modifiers::SHIFT | modifiers::META,
                clicks: 2,
            },
            ToEngine::Wheel {
                x: 1.0,
                y: 2.0,
                dx: 0.0,
                dy: -120.0,
                modifiers: 0,
            },
            ToEngine::Key {
                down: true,
                key: "k".into(),
                text: Some("k".into()),
                modifiers: 0,
                repeat: false,
            },
            ToEngine::Key {
                down: false,
                key: "left".into(),
                text: None,
                modifiers: modifiers::CONTROL,
                repeat: true,
            },
            ToEngine::Focus(true),
            ToEngine::Visible(false),
            ToEngine::Pause,
            ToEngine::Close,
        ]);
    }

    #[test]
    fn every_message_from_the_engine_reads_back() {
        round(&[
            FromEngine::Ready {
                version: VERSION,
                engine: "IRCordEngine/0.1".into(),
            },
            FromEngine::Picture(Picture {
                serial: 7,
                width: 2,
                height: 1,
                bgra: vec![1, 2, 3, 4, 5, 6, 7, 8],
            }),
            FromEngine::State(PageState::Ended),
            FromEngine::Protection(2),
            FromEngine::Failed("no".into()),
            FromEngine::OpenUrl("https://www.youtube.com/watch?v=x".into()),
            FromEngine::Cursor(Cursor::Pointer),
        ]);
    }

    #[test]
    fn broken_frames_are_errors_not_messages() {
        // Cut off inside a frame.
        let mut bytes = Vec::new();
        write(&mut bytes, &FromEngine::Failed("why".into())).unwrap();
        bytes.pop();
        assert!(read::<FromEngine>(&mut bytes.as_slice()).is_err());
        // An unknown tag, an empty frame, a length past the limit.
        for frame in [
            vec![1, 0, 0, 0, 99],
            vec![0, 0, 0, 0],
            ((MAX_FRAME as u32) + 1).to_le_bytes().to_vec(),
        ] {
            assert!(read::<FromEngine>(&mut frame.as_slice()).is_err());
        }
        // A picture whose pixels are not all there.
        let mut short = Vec::new();
        write(
            &mut short,
            &FromEngine::Picture(Picture {
                serial: 1,
                width: 2,
                height: 2,
                bgra: vec![0; 4],
            }),
        )
        .unwrap();
        assert!(read::<FromEngine>(&mut short.as_slice()).is_err());
        // A position that is not a number.
        let mut nan = Vec::new();
        write(
            &mut nan,
            &ToEngine::Resize {
                width: 1,
                height: 1,
                scale: f32::NAN,
            },
        )
        .unwrap();
        assert!(read::<ToEngine>(&mut nan.as_slice()).is_err());
    }

    #[test]
    fn an_unknown_cursor_is_the_default() {
        let frame = [2, 0, 0, 0, 7, 42];
        assert_eq!(
            read::<FromEngine>(&mut frame.as_slice()).unwrap(),
            Some(FromEngine::Cursor(Cursor::Default))
        );
    }
}
