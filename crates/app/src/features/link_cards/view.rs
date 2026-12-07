//! The view that shows a web engine page inline: the newest picture each
//! frame (BGRA, through `RenderImage`, as `media::video_view` draws video),
//! with the pointer, wheel and keys passed to the page in its own CSS
//! pixels.
//!
//! It also watches whether it is on screen. While shown it asks for every
//! frame; each paint marks it seen, and a check before the next frame
//! clears the mark. A frame drawn without painting it (scrolled away,
//! another conversation) leaves the mark clear, and the page is paused and
//! told it is hidden. Painting it again tells the page it is visible; it
//! stays paused until the person plays it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::TestSupportExt;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::engine::Connection;
use super::wire::{self, Button, Cursor, Pointer, ToEngine};

pub struct PageView {
    key: String,
    label: SharedString,
    connection: Connection,
    picture: Option<Arc<RenderImage>>,
    serial: u64,
    focus: FocusHandle,
    /// Whether the page was last told it has the keyboard.
    focused: bool,
    /// Where the page was last painted, in window pixels.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The size and scale the page was last laid out at.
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
    /// What the page was last told: `Visible(false)` and a pause.
    told_hidden: Cell<bool>,
}

impl PageView {
    /// Load `url` in a page `width` by `height` (CSS pixels) at `scale`.
    pub fn new(
        key: String,
        label: SharedString,
        connection: Connection,
        url: &str,
        (width, height): (u32, u32),
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        connection.send(ToEngine::Load {
            url: url.to_string(),
            width,
            height,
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
            bounds: Rc::default(),
            sent: Rc::new(Cell::new((width, height, scale))),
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

    /// The page's box in window pixels, once painted.
    fn local(&self, at: Point<Pixels>) -> Option<(f32, f32)> {
        let b = self.bounds.get()?;
        Some((f32::from(at.x - b.origin.x), f32::from(at.y - b.origin.y)))
    }

    fn pointer(
        &self,
        kind: Pointer,
        at: Point<Pixels>,
        button: Button,
        m: &Modifiers,
        clicks: usize,
    ) {
        if let Some((x, y)) = self.local(at) {
            self.connection.send(ToEngine::Pointer {
                kind,
                x,
                y,
                button,
                modifiers: bits(m),
                clicks: clicks.min(u8::MAX as usize) as u8,
            });
        }
    }
}

impl Focusable for PageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Before the next frame: the page was painted since the last check, or it
/// is now hidden (paused, and told so). While shown the check runs again
/// before every frame; once hidden, the next paint starts it again.
fn arm(watch: Rc<Watch>, view: WeakEntity<PageView>, window: &mut Window) {
    if watch.armed.replace(true) {
        return;
    }
    window.on_next_frame(move |window, cx| {
        watch.armed.set(false);
        let Some(view) = view.upgrade() else {
            return;
        };
        let tell = |m: ToEngine, cx: &App| view.read(cx).connection.send(m);
        if watch.seen.replace(false) {
            if watch.told_hidden.replace(false) {
                tell(ToEngine::Visible(true), cx);
                // Drawn again: it asks for frames again.
                view.update(cx, |_, cx| cx.notify());
            }
            watch.hidden.set(false);
            arm(watch, view.downgrade(), window);
        } else {
            watch.hidden.set(true);
            if !watch.told_hidden.replace(true) {
                tell(ToEngine::Pause, cx);
                tell(ToEngine::Visible(false), cx);
            }
        }
    });
}

fn bits(m: &Modifiers) -> u8 {
    let mut b = 0;
    if m.shift {
        b |= wire::modifiers::SHIFT;
    }
    if m.control {
        b |= wire::modifiers::CONTROL;
    }
    if m.alt {
        b |= wire::modifiers::ALT;
    }
    if m.platform {
        b |= wire::modifiers::META;
    }
    b
}

fn button(b: MouseButton) -> Option<Button> {
    match b {
        MouseButton::Left => Some(Button::Main),
        MouseButton::Middle => Some(Button::Middle),
        MouseButton::Right => Some(Button::Secondary),
        _ => None,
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
            if openable(&url) {
                cx.open_url(&url);
            }
        }
        if !self.watch.hidden.get() {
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
                        let shown = window.content_mask().bounds.intersects(&b);
                        bounds.set(Some(b));
                        if !shown {
                            return;
                        }
                        watch.seen.set(true);
                        let scale = window.scale_factor();
                        let size = (
                            f32::from(b.size.width).round().max(1.) as u32,
                            f32::from(b.size.height).round().max(1.) as u32,
                            scale,
                        );
                        if size != sent.get() {
                            sent.set(size);
                            if let Some(view) = tell.upgrade() {
                                view.read(cx).connection.send(ToEngine::Resize {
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
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                let b = e.pressed_button.and_then(button).unwrap_or(Button::Main);
                this.pointer(Pointer::Move, e.position, b, &e.modifiers, 0);
            }))
            .on_hover(cx.listener(|this, hovered: &bool, window, _| {
                if !*hovered {
                    let at = window.mouse_position();
                    this.pointer(Pointer::Leave, at, Button::Main, &window.modifiers(), 0);
                }
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                let Some((x, y)) = this.local(e.position) else {
                    return;
                };
                let delta = e.delta.pixel_delta(window.line_height());
                this.connection.send(ToEngine::Wheel {
                    x,
                    y,
                    // The DOM's wheel deltas point the other way.
                    dx: -f32::from(delta.x),
                    dy: -f32::from(delta.y),
                    modifiers: bits(&e.modifiers),
                });
                // The page scrolls, not the timeline around it.
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                // Tab leaves the page, as from any other control.
                if e.keystroke.key == "tab" {
                    return;
                }
                this.connection.send(ToEngine::Key {
                    down: true,
                    key: e.keystroke.key.clone(),
                    text: e.keystroke.key_char.clone(),
                    modifiers: bits(&e.keystroke.modifiers),
                    repeat: e.is_held,
                });
                cx.stop_propagation();
            }))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                if e.keystroke.key == "tab" {
                    return;
                }
                this.connection.send(ToEngine::Key {
                    down: false,
                    key: e.keystroke.key.clone(),
                    text: None,
                    modifiers: bits(&e.keystroke.modifiers),
                    repeat: false,
                });
                cx.stop_propagation();
            }));
        for b in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            let pressed = button(b).unwrap_or(Button::Main);
            page = page
                .on_mouse_down(
                    b,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.pointer(
                            Pointer::Down,
                            e.position,
                            pressed,
                            &e.modifiers,
                            e.click_count,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(
                    b,
                    cx.listener(move |this, e: &MouseUpEvent, _, cx| {
                        this.pointer(
                            Pointer::Up,
                            e.position,
                            pressed,
                            &e.modifiers,
                            e.click_count,
                        );
                        cx.stop_propagation();
                    }),
                );
        }
        page
    }
}
