//! What the app and its engine process (`ircord --web-engine`) say to each
//! other over the child's stdin and stdout.
//!
//! This is the web engine's own protocol (`crates/web`), kept here, without
//! GPUI or V8, so the app and the engine read and write the same bytes.
//!
//! Every message is one frame: a tag byte, a `u32` length (little endian)
//! and that many bytes, so a reader skips tags it does not know. Numbers
//! are little endian; strings are UTF-8 with a `u32` length before them.
//!
//! In (app to engine):
//!
//! | Tag | Message | Payload |
//! | --- | --- | --- |
//! | `L` | load | string URL |
//! | `V` | viewport | u32 width, u32 height (device pixels), f32 scale |
//! | `P` | pointer | u8 kind (0 move, 1 down, 2 up, 3 leave), f32 x, f32 y (CSS pixels), u8 button, u8 buttons, u8 modifiers |
//! | `W` | wheel | f32 x, f32 y, f32 dx, f32 dy, u8 modifiers |
//! | `K` | key | u8 kind (0 down, 1 up), u8 modifiers, u8 repeat, string key, string code |
//! | `T` | text typed | string |
//! | `F` | focus | u8 (0 lost, 1 gained) |
//! | `S` | shown | u8 (0 hidden, 1 visible) |
//! | `Q` | quit | none |
//!
//! Out (engine to app):
//!
//! | Tag | Message | Payload |
//! | --- | --- | --- |
//! | `R` | ready | string engine version |
//! | `F` | picture | u32 width, u32 height, then width×height×4 bytes of BGRA |
//! | `P` | protection status | u32, as YouTube's media answers carry it (1 fine) |
//! | `B` | fall back | string reason: show the link card instead |
//! | `O` | open in the browser | string URL |
//! | `C` | cursor | u8 (0 default, 1 pointer, 2 text) |
//!
//! Modifiers are bits: 1 shift, 2 control, 4 alt, 8 meta. `button` is the
//! DOM's `MouseEvent.button` (0 main, 1 middle, 2 secondary), `buttons` its
//! `MouseEvent.buttons` (1 main, 2 secondary, 4 middle); `key` and `code`
//! are the DOM's `KeyboardEvent.key` and `.code`.
//!
//! The app sends `L` first, then `V`. `S` 0 means the page is off screen:
//! the engine pauses what plays and may stop painting until `S` 1. The
//! engine exits when its standard input ends, with or without `Q`: the app
//! may close without saying goodbye.

use std::io::{self, Read, Write};

pub const SHIFT: u8 = 1;
pub const CONTROL: u8 = 2;
pub const ALT: u8 = 4;
pub const META: u8 = 8;

/// The largest frame either side accepts (a 4K picture and change).
const MAX_FRAME: u32 = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    Move,
    Down,
    Up,
    Leave,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub kind: PointerKind,
    pub x: f32,
    pub y: f32,
    pub button: u8,
    pub buttons: u8,
    pub modifiers: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub modifiers: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub down: bool,
    pub modifiers: u8,
    pub repeat: bool,
    pub key: String,
    pub code: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ToEngine {
    Load(String),
    Viewport { width: u32, height: u32, scale: f32 },
    Pointer(Pointer),
    Wheel(Wheel),
    Key(Key),
    Text(String),
    Focus(bool),
    Shown(bool),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Default,
    Pointer,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FromEngine {
    Ready(String),
    Picture {
        width: u32,
        height: u32,
        bgra: Vec<u8>,
    },
    Protection(u32),
    Fallback(String),
    Open(String),
    Cursor(Cursor),
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn f32(&mut self, v: f32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn str(&mut self, s: &str) -> &mut Self {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
        self
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "short message"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn str(&mut self) -> io::Result<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8"))
    }
}

fn write_frame(w: &mut impl Write, tag: u8, payload: &[u8]) -> io::Result<()> {
    let mut head = [0u8; 5];
    head[0] = tag;
    head[1..].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    w.write_all(&head)?;
    w.write_all(payload)?;
    w.flush()
}

/// One frame, or `None` at the end of the stream.
fn read_frame(r: &mut impl Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 5];
    match r.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(head[1..].try_into().unwrap());
    if len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload)?;
    Ok(Some((head[0], payload)))
}

impl ToEngine {
    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        let mut p = Writer(Vec::new());
        let tag = match self {
            ToEngine::Load(url) => {
                p.str(url);
                b'L'
            }
            ToEngine::Viewport {
                width,
                height,
                scale,
            } => {
                p.u32(*width).u32(*height).f32(*scale);
                b'V'
            }
            ToEngine::Pointer(e) => {
                let kind = match e.kind {
                    PointerKind::Move => 0,
                    PointerKind::Down => 1,
                    PointerKind::Up => 2,
                    PointerKind::Leave => 3,
                };
                p.u8(kind)
                    .f32(e.x)
                    .f32(e.y)
                    .u8(e.button)
                    .u8(e.buttons)
                    .u8(e.modifiers);
                b'P'
            }
            ToEngine::Wheel(e) => {
                p.f32(e.x).f32(e.y).f32(e.dx).f32(e.dy).u8(e.modifiers);
                b'W'
            }
            ToEngine::Key(k) => {
                p.u8(if k.down { 0 } else { 1 })
                    .u8(k.modifiers)
                    .u8(k.repeat as u8)
                    .str(&k.key)
                    .str(&k.code);
                b'K'
            }
            ToEngine::Text(t) => {
                p.str(t);
                b'T'
            }
            ToEngine::Focus(f) => {
                p.u8(*f as u8);
                b'F'
            }
            ToEngine::Shown(s) => {
                p.u8(*s as u8);
                b'S'
            }
            ToEngine::Quit => b'Q',
        };
        write_frame(w, tag, &p.0)
    }

    /// The next message; `None` at the end of input. Unknown tags are
    /// skipped.
    pub fn read(r: &mut impl Read) -> io::Result<Option<Self>> {
        loop {
            let Some((tag, payload)) = read_frame(r)? else {
                return Ok(None);
            };
            let mut p = Reader(&payload);
            let msg = match tag {
                b'L' => ToEngine::Load(p.str()?),
                b'V' => ToEngine::Viewport {
                    width: p.u32()?,
                    height: p.u32()?,
                    scale: p.f32()?,
                },
                b'P' => {
                    let kind = match p.u8()? {
                        0 => PointerKind::Move,
                        1 => PointerKind::Down,
                        2 => PointerKind::Up,
                        _ => PointerKind::Leave,
                    };
                    ToEngine::Pointer(Pointer {
                        kind,
                        x: p.f32()?,
                        y: p.f32()?,
                        button: p.u8()?,
                        buttons: p.u8()?,
                        modifiers: p.u8()?,
                    })
                }
                b'W' => ToEngine::Wheel(Wheel {
                    x: p.f32()?,
                    y: p.f32()?,
                    dx: p.f32()?,
                    dy: p.f32()?,
                    modifiers: p.u8()?,
                }),
                b'K' => ToEngine::Key(Key {
                    down: p.u8()? == 0,
                    modifiers: p.u8()?,
                    repeat: p.u8()? != 0,
                    key: p.str()?,
                    code: p.str()?,
                }),
                b'T' => ToEngine::Text(p.str()?),
                b'F' => ToEngine::Focus(p.u8()? != 0),
                b'S' => ToEngine::Shown(p.u8()? != 0),
                b'Q' => ToEngine::Quit,
                _ => continue,
            };
            return Ok(Some(msg));
        }
    }
}

impl FromEngine {
    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        let mut p = Writer(Vec::new());
        let tag = match self {
            FromEngine::Ready(v) => {
                p.str(v);
                b'R'
            }
            FromEngine::Picture {
                width,
                height,
                bgra,
            } => {
                p.u32(*width).u32(*height);
                p.0.extend_from_slice(bgra);
                b'F'
            }
            FromEngine::Protection(s) => {
                p.u32(*s);
                b'P'
            }
            FromEngine::Fallback(r) => {
                p.str(r);
                b'B'
            }
            FromEngine::Open(u) => {
                p.str(u);
                b'O'
            }
            FromEngine::Cursor(c) => {
                p.u8(match c {
                    Cursor::Default => 0,
                    Cursor::Pointer => 1,
                    Cursor::Text => 2,
                });
                b'C'
            }
        };
        write_frame(w, tag, &p.0)
    }

    pub fn read(r: &mut impl Read) -> io::Result<Option<Self>> {
        loop {
            let Some((tag, payload)) = read_frame(r)? else {
                return Ok(None);
            };
            let mut p = Reader(&payload);
            let msg = match tag {
                b'R' => FromEngine::Ready(p.str()?),
                b'F' => {
                    let width = p.u32()?;
                    let height = p.u32()?;
                    let n = (width as usize) * (height as usize) * 4;
                    FromEngine::Picture {
                        width,
                        height,
                        bgra: p.take(n)?.to_vec(),
                    }
                }
                b'P' => FromEngine::Protection(p.u32()?),
                b'B' => FromEngine::Fallback(p.str()?),
                b'O' => FromEngine::Open(p.str()?),
                b'C' => FromEngine::Cursor(match p.u8()? {
                    1 => Cursor::Pointer,
                    2 => Cursor::Text,
                    _ => Cursor::Default,
                }),
                _ => continue,
            };
            return Ok(Some(msg));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_survives_the_trip() {
        let to = vec![
            ToEngine::Load("https://www.youtube.com/embed/x".into()),
            ToEngine::Viewport {
                width: 640,
                height: 360,
                scale: 2.0,
            },
            ToEngine::Pointer(Pointer {
                kind: PointerKind::Down,
                x: 1.5,
                y: 2.5,
                button: 0,
                buttons: 1,
                modifiers: SHIFT | CONTROL,
            }),
            ToEngine::Wheel(Wheel {
                x: 1.0,
                y: 2.0,
                dx: 0.0,
                dy: -3.0,
                modifiers: 0,
            }),
            ToEngine::Key(Key {
                down: true,
                modifiers: ALT | META,
                repeat: true,
                key: "k".into(),
                code: "KeyK".into(),
            }),
            ToEngine::Text("é".into()),
            ToEngine::Focus(true),
            ToEngine::Shown(false),
            ToEngine::Quit,
        ];
        let mut buf = Vec::new();
        for m in &to {
            m.write(&mut buf).unwrap();
        }
        // An unknown message in between is skipped.
        write_frame(&mut buf, b'?', b"later").unwrap();
        let mut r = &buf[..];
        let mut back = Vec::new();
        while let Some(m) = ToEngine::read(&mut r).unwrap() {
            back.push(m);
        }
        assert_eq!(back, to);

        let from = vec![
            FromEngine::Ready("0.16.0".into()),
            FromEngine::Picture {
                width: 2,
                height: 1,
                bgra: vec![1, 2, 3, 4, 5, 6, 7, 8],
            },
            FromEngine::Protection(1),
            FromEngine::Fallback("attestation".into()),
            FromEngine::Open("https://youtube.com/watch?v=x".into()),
            FromEngine::Cursor(Cursor::Pointer),
        ];
        let mut buf = Vec::new();
        for m in &from {
            m.write(&mut buf).unwrap();
        }
        let mut r = &buf[..];
        let mut back = Vec::new();
        while let Some(m) = FromEngine::read(&mut r).unwrap() {
            back.push(m);
        }
        assert_eq!(back, from);
    }

    #[test]
    fn a_truncated_message_is_an_error() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b'V', &[1, 2]).unwrap();
        assert!(ToEngine::read(&mut &buf[..]).is_err());
    }
}
