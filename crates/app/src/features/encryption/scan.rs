//! Scanning a QR code with the camera, in a dialog: the camera's picture,
//! what it is doing, and what the last code it read was if it was not the
//! one asked for. Approving a device (Settings → Encryption) and verifying
//! a person (the encryption panel) open it; typing the code stays beside it.
//!
//! The camera is `ircord_platform::camera::open` unless a test installs a
//! fake ([`Opener`]). It is on only while the dialog is: the dialog holds
//! the only [`Scanner`], and the camera goes off with it. Pictures are read
//! for QR codes off the interface thread, one at a time; a picture that
//! comes while one is being read is drawn but not read.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_platform::camera::{self, Camera, State};

use crate::theme;
use crate::ui;

/// The largest picture asked of the camera.
const PICTURE: (u32, u32) = (640, 480);

/// How long a camera may stay starting with no picture before the scanner
/// gives up on it (10 s); a test installs a shorter one.
pub struct StartLimit(pub Duration);
impl Global for StartLimit {}

fn start_limit(cx: &App) -> Duration {
    cx.try_global::<StartLimit>()
        .map_or(Duration::from_secs(10), |l| l.0)
}

/// How a camera is opened: `ircord_platform::camera::open` unless a test
/// installs a fake.
pub type Open = Rc<dyn Fn(u32, u32) -> Result<Box<dyn Camera>, String>>;
pub struct Opener(pub Open);
impl Global for Opener {}

fn open_camera(cx: &App) -> Result<Box<dyn Camera>, String> {
    match cx.try_global::<Opener>().map(|o| o.0.clone()) {
        Some(open) => open(PICTURE.0, PICTURE.1),
        None => camera::open(PICTURE.0, PICTURE.1),
    }
}

/// What a code read from the camera was, as the one who asked judges it.
pub enum Read {
    /// The code asked for: the dialog closes.
    Done,
    /// A code, but not the one asked for: say so, and keep scanning.
    Wrong(SharedString),
}

/// Judges each code read; it may act on it (approve, verify) before
/// answering [`Read::Done`].
pub type Check = Rc<dyn Fn(&str, &mut Window, &mut App) -> Read>;

pub struct Scanner {
    camera: Option<Box<dyn Camera>>,
    picture: Option<Arc<RenderImage>>,
    serial: u64,
    reading: bool,
    /// When the camera was asked for, and how long it may take to send a
    /// first picture: one that opens but never sends any (busy, or stuck)
    /// counts as failed after that.
    opened: Instant,
    limit: Duration,
    /// The last code read that was not the one asked for, and what was
    /// said about it.
    wrong: Option<(String, SharedString)>,
    done: bool,
    check: Check,
}

impl Scanner {
    fn new(check: Check, cx: &mut Context<Self>) -> Self {
        let camera = match open_camera(cx) {
            Ok(camera) => Some(camera),
            Err(e) => {
                log::warn!("the camera could not be opened: {e}");
                None
            }
        };
        cx.on_release(|this, cx| {
            if let Some(old) = this.picture.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();
        Self {
            camera,
            picture: None,
            serial: 0,
            reading: false,
            opened: Instant::now(),
            limit: start_limit(cx),
            wrong: None,
            done: false,
            check,
        }
    }

    fn state(&self) -> State {
        match self.camera.as_ref().map_or(State::Failed, |c| c.state()) {
            State::Starting if self.serial == 0 && self.opened.elapsed() > self.limit => {
                State::Failed
            }
            state => state,
        }
    }

    /// The codes read from one picture.
    fn read(&mut self, texts: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.reading = false;
        if self.done {
            return;
        }
        for text in texts {
            if self.wrong.as_ref().is_some_and(|(last, _)| *last == text) {
                continue;
            }
            match (self.check)(&text, window, cx) {
                Read::Done => {
                    self.done = true;
                    self.camera = None;
                    ui::dialog::close(window, cx);
                    return;
                }
                Read::Wrong(note) => self.wrong = Some((text, note)),
            }
        }
        cx.notify();
    }
}

impl Render for Scanner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::get(cx).clone();
        let frame = self.camera.as_ref().and_then(|c| c.frame(self.serial));
        if let Some(frame) = frame {
            self.serial = frame.serial;
            if !self.reading && !self.done {
                self.reading = true;
                let picture = frame.clone();
                let reading = cx.background_spawn(async move { camera::read_qr(&picture) });
                cx.spawn_in(window, async move |this, cx| {
                    let texts = reading.await;
                    let _ = this.update_in(cx, |this, window, cx| this.read(texts, window, cx));
                })
                .detach();
            }
            // GPUI keeps BGRA bytes in an `RgbaImage` (see `images::still`).
            if let Some(buffer) = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
            {
                let next = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
                if let Some(old) = self.picture.replace(next) {
                    cx.drop_image(old, Some(window));
                }
            }
        }
        let state = self.state();
        if !self.done && matches!(state, State::Starting | State::Running) {
            window.request_animation_frame();
        }
        let (status, trouble) = match state {
            State::Starting => (t!("encryption-scan-starting"), false),
            State::Running => (t!("encryption-scan-running"), false),
            State::NoCamera => (t!("encryption-scan-no-camera"), true),
            State::Denied => (t!("encryption-scan-denied"), true),
            State::Failed => (t!("encryption-scan-failed"), true),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("encryption-scan-preview")
                    .test_support()
                    .role(Role::Image)
                    .aria_label(t!("encryption-scan-preview"))
                    .w(px(PICTURE.0 as f32 / 2.))
                    .h(px(PICTURE.1 as f32 / 2.))
                    .mx_auto()
                    .rounded(theme.radius)
                    .overflow_hidden()
                    .bg(gpui_kit::black())
                    .when_some(self.picture.clone(), |d, picture| {
                        d.child(
                            img(ImageSource::Render(picture))
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        )
                    }),
            )
            .child(
                div()
                    .id("encryption-scan-status")
                    .test_support()
                    .role(if trouble { Role::Alert } else { Role::Status })
                    .aria_label(status)
                    .text_sm()
                    .text_color(if trouble { theme.danger } else { theme.muted })
                    .child(status),
            )
            .children(self.wrong.as_ref().map(|(_, note)| {
                div()
                    .id("encryption-scan-wrong")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(note.clone())
                    .text_sm()
                    .text_color(theme.danger)
                    .child(note.clone())
            }))
    }
}

/// Open the scanner titled `title`; `check` judges each code it reads.
pub fn open(title: impl Into<SharedString>, check: Check, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| Scanner::new(check, cx));
    ui::dialog::open(window, cx, title, move |dialog, _, _| {
        dialog
            .w(px(380.))
            .on_ok(|_, _, _| false)
            .footer(
                div().w_full().flex().justify_end().child(
                    Button::new("encryption-scan-cancel")
                        .ghost()
                        .label(t!("core-cancel"))
                        .on_click(|_, window, cx| ui::dialog::close(window, cx)),
                ),
            )
            .child(view.clone())
    });
}
