//! The view that shows a web engine page inline: the newest picture
//! (BGRA, through `RenderImage`, as `media::video_view` draws video), with
//! the pointer, wheel and keys passed to the page in its own CSS pixels.
//!
//! Keys reach the page while it has the keyboard, Escape included (it
//! closes the player's menus): the view captures Mark read, which Escape is
//! bound to app-wide. The app's other workspace keys (Alt+arrows, Ctrl+K,
//! Ctrl+G, Ctrl+comma, Shift+Escape…) stay with the app; they are bound
//! with modifiers the player does not use.
//!
//! It draws only while the page changes: while pictures arrive and for a
//! moment after the person's input. Otherwise the feature's ticker notices
//! a new picture and draws it.
//!
//! It also watches whether it is on screen. While it changes it asks for
//! every frame; each paint marks it seen, and a check before the next frame
//! clears the mark. A frame drawn without painting it (scrolled away,
//! clipped) leaves the mark clear, and the page is told it is hidden
//! (`Shown(false)`: the engine pauses what plays). A picture left waiting
//! because nothing draws the view does the same ([`PageView::hide`]).
//! Painting it again tells the page it is shown; it stays paused until the
//! person plays it.
//!
//! A link the page asks to open goes to the browser only within a second of
//! a press in the page, one per press: script cannot open tabs by itself.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::TestSupportExt;
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_platform::web_engine::Connection;
use ircord_platform::web_engine::protocol::{
    self as wire, Cursor, Key, Pointer, PointerKind, ToEngine, Wheel,
};

use crate::features::shortcuts::MarkRead;

/// The page counts as changing this long after its last picture,
const PICTURES: Duration = Duration::from_millis(500);
/// and this long after the person's last input.
const INPUT: Duration = Duration::from_secs(1);
/// A link the page opens this soon after a press is the person's.
const GESTURE: Duration = Duration::from_secs(1);
/// A picture waiting this long means nothing draws the view.
pub const UNDRAWN: Duration = Duration::from_millis(500);

pub struct PageView {
    key: String,
    label: SharedString,
    connection: Connection,
    picture: Option<Arc<RenderImage>>,
    serial: u64,
    focus: FocusHandle,
    /// Whether the page was last told it has the keyboard.
    focused: bool,
    /// The mouse buttons held, as the DOM's `buttons`.
    buttons: u8,
    /// The person's last press in the page, until a link uses it.
    gesture: Option<Instant>,
    /// The person's last input to the page.
    input: Option<Instant>,
    /// Where the page was last painted, in window pixels.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The device size and scale the page was last laid out at.
    sent: Rc<Cell<(u32, u32, f32)>>,
    watch: Rc<Watch>,
}

/// Whether the page is on screen; see the module docs.
#[derive(Default)]
struct Watch {
    seen: Cell<bool>,
    hidden: Cell<bool>,
    /// A check is waiting for the next frame.
    armed: Cell<bool>,
    /// The page was told it is hidden.
    told_hidden: Cell<bool>,
    /// The view asks for every frame: the check runs before each.
    active: Cell<bool>,
}

/// The device size of a `width` by `height` (CSS pixels) page at `scale`.
fn device(width: f32, height: f32, scale: f32) -> (u32, u32, f32) {
    (
        (width * scale).round().max(1.) as u32,
        (height * scale).round().max(1.) as u32,
        scale,
    )
}

impl PageView {
    /// Load `url` in a page `width` by `height` (CSS pixels) at `scale`.
    pub fn new(
        key: String,
        label: SharedString,
        connection: Connection,
        url: &str,
        (width, height): (f32, f32),
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let sent = device(width, height, scale);
        connection.send(ToEngine::Load(url.to_string()));
        connection.send(ToEngine::Viewport {
            width: sent.0,
            height: sent.1,
            scale,
        });
        cx.on_release(|this, cx| {
            if let Some(old) = this.picture.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();
        Self {
            key,
            label,
            connection,
            picture: None,
            serial: 0,
            focus: cx.focus_handle().tab_stop(true),
            focused: false,
            buttons: 0,
            gesture: None,
            input: None,
            bounds: Rc::default(),
            sent: Rc::new(Cell::new(sent)),
            watch: Rc::default(),
        }
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// Whether the page is off screen now.
    pub fn hidden(&self) -> bool {
        self.watch.hidden.get()
    }

    /// The serial of the picture shown, 0 before the first.
    pub fn shown(&self) -> u64 {
        self.serial
    }

    /// Whether the page is changing: pictures arriving, or the person just
    /// used it.
    pub fn active(&self) -> bool {
        self.connection.changed_within(PICTURES) || self.input.is_some_and(|t| t.elapsed() <= INPUT)
    }

    /// Nothing draws the view: tell the page it is hidden.
    pub fn hide(&mut self) {
        self.watch.hidden.set(true);
        if !self.watch.told_hidden.replace(true) {
            self.connection.send(ToEngine::Shown(false));
        }
    }

    /// Where `at` falls in the page, once painted.
    fn local(&self, at: Point<Pixels>) -> Option<(f32, f32)> {
        let b = self.bounds.get()?;
        Some((f32::from(at.x - b.origin.x), f32::from(at.y - b.origin.y)))
    }

    /// The person used the page: draw what follows.
    fn touched(&mut self, cx: &mut Context<Self>) {
        self.input = Some(Instant::now());
        cx.notify();
    }

    fn pointer(&mut self, kind: PointerKind, at: Point<Pixels>, button: u8, m: &Modifiers) {
        if let Some((x, y)) = self.local(at) {
            self.connection.send(ToEngine::Pointer(Pointer {
                kind,
                x,
                y,
                button,
                buttons: self.buttons,
                modifiers: bits(m),
            }));
        }
    }

    fn key(&mut self, down: bool, k: &Keystroke, repeat: bool) {
        let (key, code) = dom_key(k);
        self.connection.send(ToEngine::Key(Key {
            down,
            modifiers: bits(&k.modifiers),
            repeat,
            key,
            code,
        }));
        let m = &k.modifiers;
        let typed = k
            .key_char
            .as_deref()
            .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
        if down
            && !(m.control || m.alt || m.platform)
            && let Some(text) = typed
        {
            self.connection.send(ToEngine::Text(text.to_string()));
        }
    }
}

impl Focusable for PageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Before the next frame: the page was painted since the last check, or it
/// is now hidden. While the view asks for every frame the check runs again
/// before each; otherwise, and once hidden, the next paint starts it again.
fn arm(watch: Rc<Watch>, view: WeakEntity<PageView>, window: &mut Window) {
    if watch.armed.replace(true) {
        return;
    }
    window.on_next_frame(move |window, cx| {
        watch.armed.set(false);
        let Some(view) = view.upgrade() else {
            return;
        };
        if watch.seen.replace(false) {
            watch.hidden.set(false);
            if watch.told_hidden.replace(false) {
                view.read(cx).connection.send(ToEngine::Shown(true));
                // Drawn again: it asks for frames again.
                view.update(cx, |_, cx| cx.notify());
            }
            if watch.active.get() {
                arm(watch, view.downgrade(), window);
            }
        } else {
            view.update(cx, |v, _| v.hide());
        }
    });
}

fn bits(m: &Modifiers) -> u8 {
    let mut b = 0;
    if m.shift {
        b |= wire::SHIFT;
    }
    if m.control {
        b |= wire::CONTROL;
    }
    if m.alt {
        b |= wire::ALT;
    }
    if m.platform {
        b |= wire::META;
    }
    b
}

/// A mouse button as the DOM's `button`, and its bit in `buttons`.
fn button(b: MouseButton) -> Option<(u8, u8)> {
    match b {
        MouseButton::Left => Some((0, 1)),
        MouseButton::Middle => Some((1, 4)),
        MouseButton::Right => Some((2, 2)),
        _ => None,
    }
}

/// GPUI's name for a key as the DOM's `key` and `code`.
pub fn dom_key(k: &Keystroke) -> (String, String) {
    let named = |s: &str| (s.to_string(), s.to_string());
    match k.key.as_str() {
        "escape" => named("Escape"),
        "enter" => named("Enter"),
        "tab" => named("Tab"),
        "backspace" => named("Backspace"),
        "delete" => named("Delete"),
        "insert" => named("Insert"),
        "home" => named("Home"),
        "end" => named("End"),
        "pageup" => named("PageUp"),
        "pagedown" => named("PageDown"),
        "left" => named("ArrowLeft"),
        "right" => named("ArrowRight"),
        "up" => named("ArrowUp"),
        "down" => named("ArrowDown"),
        "space" => (" ".into(), "Space".into()),
        f if f.len() > 1 && f.starts_with('f') && f[1..].parse::<u8>().is_ok() => {
            named(&f.to_uppercase())
        }
        other => {
            let key = k.key_char.clone().unwrap_or_else(|| other.to_string());
            let mut chars = other.chars();
            let code = match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphabetic() => {
                    format!("Key{}", c.to_ascii_uppercase())
                }
                (Some(c), None) if c.is_ascii_digit() => format!("Digit{c}"),
                _ => String::new(),
            };
            (key, code)
        }
    }
}

/// Only web links leave the page for the browser.
fn openable(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "https" | "http"))
}

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(p) = self.connection.picture(self.serial) {
            self.serial = p.serial;
            // GPUI keeps BGRA bytes in an `RgbaImage` (see `images::still`).
            if let Some(buffer) = image::RgbaImage::from_raw(p.width, p.height, p.bgra) {
                let next = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
                if let Some(old) = self.picture.replace(next) {
                    // Without this every picture stays in graphics memory.
                    cx.drop_image(old, Some(window));
                }
            }
        }
        let focused = self.focus.is_focused(window);
        if focused != self.focused {
            self.focused = focused;
            self.connection.send(ToEngine::Focus(focused));
        }
        for url in self.connection.take_links() {
            if !openable(&url) {
                log::warn!("the page {} asked to open a non-web link", self.key);
            } else if self.gesture.take().is_some_and(|t| t.elapsed() <= GESTURE) {
                cx.open_url(&url);
            } else {
                log::warn!("the page {} opened a link without a press", self.key);
            }
        }
        let active = self.active();
        self.watch.active.set(active);
        if active && !self.watch.hidden.get() {
            window.request_animation_frame();
        }
        let cursor = match self.connection.cursor() {
            Cursor::Default => CursorStyle::Arrow,
            Cursor::Pointer => CursorStyle::PointingHand,
            Cursor::Text => CursorStyle::IBeam,
        };
        let (bounds, sent, watch) = (self.bounds.clone(), self.sent.clone(), self.watch.clone());
        let tell = cx.entity().downgrade();
        let id = ElementId::Name(format!("{}-web", self.key).into());
        let mut page = div()
            .id(id)
            .test_support()
            .role(Role::Group)
            .aria_label(self.label.clone())
            // A page takes typed text: "Input" keeps the composer from
            // taking the keys typed into it.
            .key_context("WebPage Input")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(gpui_kit::black())
            .cursor(cursor)
            .when_some(self.picture.clone(), |d, picture| {
                d.child(
                    img(ImageSource::Render(picture))
                        .size_full()
                        .object_fit(ObjectFit::Fill),
                )
            })
            .child(
                // Measures the page and marks it seen; draws nothing.
                canvas(
                    move |b, window, cx| {
                        bounds.set(Some(b));
                        if !window.content_mask().bounds.intersects(&b) {
                            return;
                        }
                        watch.seen.set(true);
                        let scale = window.scale_factor();
                        let size = device(f32::from(b.size.width), f32::from(b.size.height), scale);
                        if size != sent.get() {
                            sent.set(size);
                            if let Some(view) = tell.upgrade() {
                                view.read(cx).connection.send(ToEngine::Viewport {
                                    width: size.0,
                                    height: size.1,
                                    scale,
                                });
                            }
                        }
                        arm(watch, tell, window);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            // Escape is bound app-wide to Mark read, which runs before any
            // key listener: here it is the page's. Its key-up arrives as any
            // other key's.
            .capture_action(cx.listener(|this, _: &MarkRead, _, cx| {
                if let Ok(escape) = Keystroke::parse("escape") {
                    this.key(true, &escape, false);
                }
                this.gesture = Some(Instant::now());
                this.touched(cx);
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let b = e.pressed_button.and_then(button).map_or(0, |b| b.0);
                this.pointer(PointerKind::Move, e.position, b, &e.modifiers);
                this.touched(cx);
            }))
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                if !*hovered {
                    let at = window.mouse_position();
                    this.buttons = 0;
                    this.pointer(PointerKind::Leave, at, 0, &window.modifiers());
                    this.touched(cx);
                }
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                let Some((x, y)) = this.local(e.position) else {
                    return;
                };
                let delta = e.delta.pixel_delta(window.line_height());
                this.connection.send(ToEngine::Wheel(Wheel {
                    x,
                    y,
                    // The DOM's wheel deltas point the other way.
                    dx: -f32::from(delta.x),
                    dy: -f32::from(delta.y),
                    modifiers: bits(&e.modifiers),
                }));
                this.touched(cx);
                // The page scrolls, not the timeline around it.
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                // Tab leaves the page, as from any other control.
                if e.keystroke.key == "tab" {
                    return;
                }
                this.key(true, &e.keystroke, e.is_held);
                this.gesture = Some(Instant::now());
                this.touched(cx);
                cx.stop_propagation();
            }))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                if e.keystroke.key == "tab" {
                    return;
                }
                this.key(false, &e.keystroke, false);
                this.touched(cx);
                cx.stop_propagation();
            }));
        for b in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            let Some((pressed, bit)) = button(b) else {
                continue;
            };
            page = page
                .on_mouse_down(
                    b,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.buttons |= bit;
                        this.gesture = Some(Instant::now());
                        this.pointer(PointerKind::Down, e.position, pressed, &e.modifiers);
                        this.touched(cx);
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(
                    b,
                    cx.listener(move |this, e: &MouseUpEvent, _, cx| {
                        this.buttons &= !bit;
                        this.pointer(PointerKind::Up, e.position, pressed, &e.modifiers);
                        this.touched(cx);
                        cx.stop_propagation();
                    }),
                );
        }
        page
    }
}
