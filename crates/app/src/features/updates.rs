//! Checking for a newer IRCord (package B2): Settings → About's "Check for
//! updates", and the prompt when a release is found.
//!
//! IRCord checks shortly after a start, every [`CHECK_EVERY`] while it runs
//! (closing the window leaves it in the tray, often for weeks), and when
//! Settings → About is opened. Only the first two offer what they find, in a
//! dialog, once per version until the next start.
//!
//! Only builds with `IRCORD_UPDATES=1` check at all
//! ([`ircord_platform::update::available`]). The check runs on the session's
//! runtime, off the interface thread. Windows, macOS and a Linux AppImage
//! download and install the update, and macOS and the AppImage then restart
//! IRCord; elsewhere Linux opens the release page, since a `.deb` cannot
//! replace itself.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::base::Root;
use gpui_kit::component::WindowExt;
use gpui_kit::*;
use ircord_platform::update::{self, Checked, Update, Updater};
use tokio::runtime::Runtime;

use crate::session::Session;

/// How long after a start the first check waits.
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// How long after a check the next one is due while IRCord runs.
const CHECK_EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// How old the last check must be for opening About to check again.
const FRESH: Duration = Duration::from_secs(5 * 60);
/// How often the running app looks whether a check is due. Timers stand still
/// while a computer sleeps, so the wait is many short ones against the wall
/// clock, not one long one.
const TICK: Duration = Duration::from_secs(60);

type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

/// The updater this build uses, and when it checks.
#[derive(Clone)]
struct Installer {
    updater: Arc<dyn Updater>,
    first_check: Duration,
    tick: Duration,
    clock: Clock,
}
impl Global for Installer {}

/// Where the last check or install stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    Available(Update),
    Installing,
    Failed(String),
}

/// A check that is running, and what is to happen with its result.
#[derive(Clone, Copy, Default)]
struct Running {
    /// A person pressed the button, so a failure is shown even over an offer.
    asked: bool,
    /// A release found is offered in a dialog.
    offer: bool,
}

/// The update state the About page shows. One per session.
pub struct Updates {
    runtime: Arc<Runtime>,
    updater: Arc<dyn Updater>,
    session: WeakEntity<Session>,
    pub status: Status,
    clock: Clock,
    running: Option<Running>,
    /// When the last check started.
    last_check: Option<SystemTime>,
    /// A release to offer once no dialog is in the way.
    to_offer: Option<Update>,
    /// The releases already offered, or installed from About, since the start.
    offered: Vec<Update>,
}

impl Updates {
    /// Whether the last check is at least `age` old. A clock set back to
    /// before it counts as old, or no check would run until it caught up.
    fn older_than(&self, age: Duration) -> bool {
        self.last_check.is_none_or(|last| {
            (self.clock)()
                .duration_since(last)
                .map_or(true, |since| since >= age)
        })
    }

    /// `update` was offered, or is being installed: not to be offered again.
    fn answered(&mut self, update: &Update) {
        if self.to_offer.as_ref() == Some(update) {
            self.to_offer = None;
        }
        if !self.offered.contains(update) {
            self.offered.push(update.clone());
        }
    }
}

#[derive(Clone)]
struct Tracked(Entity<Updates>);
impl Global for Tracked {}

pub fn init(cx: &mut App) {
    if update::available() {
        match update::System::new(env!("CARGO_PKG_VERSION")) {
            Ok(system) => use_updater(cx, Arc::new(system), FIRST_CHECK),
            Err(e) => log::warn!("updates are off: {e}"),
        }
    }
    cx.observe_new::<Session>(|session, _, cx| {
        let Some(Installer {
            updater,
            first_check,
            tick,
            clock,
        }) = cx.try_global::<Installer>().cloned()
        else {
            return;
        };
        let runtime = session.runtime.clone();
        let session_handle = cx.weak_entity();
        let updates = cx.new(|_| Updates {
            runtime: runtime.clone(),
            updater,
            session: session_handle,
            status: Status::Idle,
            clock,
            running: None,
            last_check: None,
            to_offer: None,
            offered: Vec::new(),
        });
        let weak = updates.downgrade();
        cx.set_global(Tracked(updates));
        // The waits are on the runtime, not on a GPUI timer, which does not
        // fire in the headless tests.
        cx.spawn(async move |_, cx| {
            let mut wait = first_check;
            let mut first = true;
            loop {
                // The timer is made inside the runtime: it needs its reactor.
                let slept = runtime.spawn(async move { tokio::time::sleep(wait).await });
                if slept.await.is_err() {
                    return;
                }
                let Some(updates) = weak.upgrade() else {
                    return;
                };
                cx.update(|cx| turn(&updates, first, cx));
                first = false;
                wait = tick;
            }
        })
        .detach();
    })
    .detach();
}

/// The update state of the running session, once one has started; `None` in a
/// build that does not check for updates.
pub fn tracked(cx: &App) -> Option<Entity<Updates>> {
    cx.try_global::<Tracked>().map(|t| t.0.clone())
}

/// Use `updater` for this build's checks, the first one `first_check` after a
/// start and then every [`CHECK_EVERY`]. [`init`] installs the platform's; a
/// test puts a fake in its place before the session starts.
pub fn use_updater(cx: &mut App, updater: Arc<dyn Updater>, first_check: Duration) {
    cx.set_global(Installer {
        updater,
        first_check,
        tick: TICK,
        clock: Arc::new(SystemTime::now),
    });
}

/// For a test, after [`use_updater`] and before the session starts: tell the
/// time by `clock`, and look every `tick` whether a check is due.
pub fn use_clock(
    cx: &mut App,
    clock: impl Fn() -> SystemTime + Send + Sync + 'static,
    tick: Duration,
) {
    let installer = cx.global_mut::<Installer>();
    installer.clock = Arc::new(clock);
    installer.tick = tick;
}

/// One turn of the running app: check when one is due, and offer a release
/// that had to wait for a dialog to close.
fn turn(updates: &Entity<Updates>, first: bool, cx: &mut App) {
    if first || updates.read(cx).older_than(CHECK_EVERY) {
        let offer = Running {
            offer: true,
            ..Running::default()
        };
        look(updates, offer, cx);
    }
    offer(updates, cx);
}

/// Look for a newer release now, because a person asked.
pub fn check(updates: &Entity<Updates>, cx: &mut App) {
    let asked = Running {
        asked: true,
        ..Running::default()
    };
    look(updates, asked, cx);
}

/// About was opened: check, unless that was done in the last few minutes.
pub fn about_opened(updates: &Entity<Updates>, cx: &mut App) {
    if updates.read(cx).older_than(FRESH) {
        look(updates, Running::default(), cx);
    }
}

/// Run a check, or add `wanted` to the one that is running.
fn look(updates: &Entity<Updates>, wanted: Running, cx: &mut App) {
    let start = updates.update(cx, |u, cx| {
        if u.status == Status::Installing {
            return None;
        }
        // A release already found stays on show while IRCord checks by itself.
        if wanted.asked || !matches!(u.status, Status::Available(_)) {
            u.status = Status::Checking;
            cx.notify();
        }
        if let Some(running) = &mut u.running {
            running.asked |= wanted.asked;
            running.offer |= wanted.offer;
            return None;
        }
        u.running = Some(wanted);
        u.last_check = Some((u.clock)());
        Some((u.runtime.clone(), u.updater.clone()))
    });
    let Some((runtime, updater)) = start else {
        return;
    };
    let task = runtime.spawn_blocking(move || updater.check());
    let updates = updates.clone();
    cx.spawn(async move |cx| {
        let result = match task.await {
            Ok(Ok(checked)) => Ok(checked),
            Ok(Err(e)) => Err(e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        cx.update(|cx| {
            updates.update(cx, |u, cx| {
                let running = u.running.take().unwrap_or_default();
                // An install begun meanwhile, from the dialog or About, has
                // the say.
                if u.status == Status::Installing {
                    return;
                }
                match result {
                    Ok(Checked::UpToDate) => {
                        u.status = Status::UpToDate;
                        u.to_offer = None;
                    }
                    Ok(Checked::Available(update)) => {
                        if running.offer {
                            u.to_offer = Some(update.clone());
                        }
                        u.status = Status::Available(update);
                    }
                    Err(e) => {
                        log::warn!("update check: {e}");
                        if running.asked || !matches!(u.status, Status::Available(_)) {
                            u.status = Status::Failed(e);
                        }
                    }
                }
                cx.notify();
            });
            // A later task, not this update: the window may be mid-update
            // where this runs.
            cx.spawn(async move |cx| {
                cx.update(|cx| offer(&updates, cx));
            })
            .detach();
        });
    })
    .detach();
}

/// Offer the release that waits to be offered, unless a person has had that
/// one already. While a dialog is open or an install runs it keeps waiting,
/// for a later [`turn`].
fn offer(updates: &Entity<Updates>, cx: &mut App) {
    let state = updates.read(cx);
    let Some(update) = state.to_offer.clone() else {
        return;
    };
    if state.status == Status::Installing {
        return;
    }
    if state.offered.contains(&update) || prompt_install(updates.clone(), update.clone(), cx) {
        updates.update(cx, |u, _| u.answered(&update));
    }
}

/// Ask whether to install `update` now, in the main window. Whether the
/// dialog opened: not without a window, or over another dialog.
fn prompt_install(updates: Entity<Updates>, update: Update, cx: &mut App) -> bool {
    // The untyped handle: the typed one leases the root view, which the
    // dialog reads.
    let Some(window) = cx
        .windows()
        .into_iter()
        .find(|handle| handle.downcast::<Root>().is_some())
    else {
        return false;
    };
    let version = update.version.to_string();
    let current = env!("CARGO_PKG_VERSION").to_string();
    let (ok, body) = if update::installs() {
        (
            t!("updates-install").to_string(),
            t!(
                "updates-prompt-install",
                version = version,
                current = current
            )
            .to_string(),
        )
    } else {
        (
            t!("updates-open-release").to_string(),
            t!(
                "updates-prompt-release",
                version = version,
                current = current
            )
            .to_string(),
        )
    };
    let title = t!("updates-prompt-title").to_string();
    let later = t!("updates-later").to_string();
    let on_ok = Rc::new(move |cx: &mut App| install(&updates, &update, cx));
    let opened = window.update(cx, |_, window, cx| {
        if window.has_active_dialog(cx) {
            return false;
        }
        window.open_alert_dialog(cx, move |alert, _, _| {
            let on_ok = on_ok.clone();
            alert
                .title(title.clone())
                .description(body.clone())
                .ok_text(ok.clone())
                .cancel_text(later.clone())
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    on_ok(cx);
                    true
                })
        });
        true
    });
    opened.unwrap_or(false)
}

/// Save what is unsaved before an install that may end this process: the
/// drafts, and the main window's size.
fn save_state(updates: &Entity<Updates>, cx: &mut App) {
    crate::features::drafts::save_now(cx);
    let session = updates.read(cx).session.upgrade();
    let window = cx
        .windows()
        .into_iter()
        .find(|handle| handle.downcast::<Root>().is_some());
    if let (Some(session), Some(window)) = (session, window)
        && let Ok(size) = window.update(cx, |_, window, _| window.bounds().size)
    {
        session.update(cx, |s, _| {
            s.save_window_size(f32::from(size.width), f32::from(size.height));
        });
    }
}

/// Download and install the update, or where this copy cannot (a Linux
/// `.deb`) open the release page.
pub fn install(updates: &Entity<Updates>, update: &Update, cx: &mut App) {
    updates.update(cx, |u, _| u.answered(update));
    if !update::installs() {
        cx.open_url(update::RELEASES_URL);
        return;
    }
    // Saved from a task of its own: the window must not be updated from the
    // click that started the install.
    let (saving, update) = (updates.clone(), update.clone());
    cx.spawn(async move |cx| {
        cx.update(|cx| save_state(&saving, cx));
        cx.update(|cx| start_install(&saving, &update, cx));
    })
    .detach();
}

fn start_install(updates: &Entity<Updates>, update: &Update, cx: &mut App) {
    let (runtime, updater) = {
        let state = updates.read(cx);
        (state.runtime.clone(), state.updater.clone())
    };
    updates.update(cx, |u, cx| {
        u.status = Status::Installing;
        cx.notify();
    });
    let update = update.clone();
    let task = runtime.spawn_blocking(move || updater.install(&update));
    let updates = updates.clone();
    cx.spawn(async move |cx| {
        let result = match task.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        cx.update(|cx| match result {
            // Windows' installer ends this process itself; macOS and an
            // AppImage have replaced the app and start the new copy once this
            // one quits.
            Ok(()) => cx.quit(),
            Err(e) => {
                log::warn!("update install: {e}");
                updates.update(cx, |u, cx| {
                    u.status = Status::Failed(e);
                    cx.notify();
                });
            }
        });
    })
    .detach();
}
