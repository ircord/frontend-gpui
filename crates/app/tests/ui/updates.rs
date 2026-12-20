//! Tests for package B2: checking for a newer IRCord from Settings → About
//! and by itself while the app runs, against a fake updater. The platform's
//! own check is tested in `ircord-platform`; the install itself needs a
//! person on each platform.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow};
use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{AnyWindowHandle, App, AppContext, MouseButton, TestAppContext};
use ircord_app::features::updates::{Status, tracked, use_clock, use_updater};
use ircord_app::route::Route;
use ircord_platform::update::{Checked, RELEASES_URL, Update, Updater};

use crate::fixture::{Fixture, bootstrap, open, wait};

/// Answers each check with what the test last set, and records installs.
struct Fake {
    answer: Mutex<std::result::Result<Checked, String>>,
    installs: Mutex<Vec<String>>,
    checks: Mutex<usize>,
    /// While set, a check waits before it answers: the Checking state shows.
    held: AtomicBool,
}

impl Fake {
    fn answering(answer: std::result::Result<Checked, String>) -> Arc<Self> {
        Arc::new(Self {
            answer: Mutex::new(answer),
            installs: Mutex::new(Vec::new()),
            checks: Mutex::new(0),
            held: AtomicBool::new(false),
        })
    }

    fn set(&self, answer: std::result::Result<Checked, String>) {
        *self.answer.lock().unwrap() = answer;
    }

    fn hold(&self, held: bool) {
        self.held.store(held, Ordering::SeqCst);
    }

    fn checks(&self) -> usize {
        *self.checks.lock().unwrap()
    }

    fn installed(&self) -> Vec<String> {
        self.installs.lock().unwrap().clone()
    }
}

impl Updater for Fake {
    fn check(&self) -> Result<Checked> {
        *self.checks.lock().unwrap() += 1;
        while self.held.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.answer.lock().unwrap().clone().map_err(|e| anyhow!(e))
    }

    fn install(&self, update: &Update) -> Result<()> {
        self.installs
            .lock()
            .unwrap()
            .push(update.version.to_string());
        Ok(())
    }
}

fn release(version: &str) -> Checked {
    Checked::Available(Update {
        version: version.parse().unwrap(),
    })
}

fn route(f: &Fixture, cx: &mut TestAppContext) -> Option<Route> {
    cx.update(|cx| f.session.read(cx).route())
}

/// Draw the window and click the element with `id`.
fn click(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
}

/// Draw the window and press at the centre of the element labelled `label`,
/// as a person does (dialog buttons have no ID of their own).
fn press_label(f: &Fixture, cx: &mut TestAppContext, label: &str) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        let at = window.find_by_label(label).bounds().center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    })
    .unwrap();
}

/// Whether an element labelled `label` is drawn in `window` (a dialog's
/// button, say).
fn label_shown(window: AnyWindowHandle, cx: &mut App, label: &str) -> bool {
    window
        .update(cx, |_, window, cx| {
            window.render_frame(cx);
            window.try_find_by_label(label).is_some()
        })
        .unwrap_or(false)
}

fn shows(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    wait(cx, id, move |cx| {
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap_or(false)
    });
}

/// The aria label of the About page's update status line, once it reads
/// `text`.
fn status_reads(f: &Fixture, cx: &mut TestAppContext, text: &str) {
    let deadline = std::time::Instant::now() + crate::fixture::HANG_GUARD;
    loop {
        cx.run_until_parked();
        let shown = cx
            .update_window(f.window, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find("about-update-status")
                    .and_then(|e| e.label().map(str::to_string))
            })
            .unwrap_or(None);
        if shown.as_deref().is_some_and(|label| label.contains(text)) {
            return;
        }
        if std::time::Instant::now() > deadline {
            let status = cx.update(|cx| tracked(cx).map(|t| t.read(cx).status.clone()));
            panic!("wanted {text:?}; the page shows {shown:?}; the state is {status:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_about(f: &Fixture, cx: &mut TestAppContext) {
    click(f, cx, "open-settings");
    assert_eq!(route(f, cx), Some(Route::Settings));
    shows(f, cx, "settings-section-about");
    click(f, cx, "settings-section-about");
    shows(f, cx, "about-check-updates");
}

#[gpui_kit::test]
fn about_checks_and_says_what_it_found(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(Checked::UpToDate));
    // The start-up check waits an hour, so only the button checks here.
    cx.update(|cx| use_updater(cx, fake.clone(), Duration::from_secs(3600)));
    let f = open(cx, true);
    bootstrap(&f, cx);
    open_about(&f, cx);

    click(&f, cx, "about-check-updates");
    let fake2 = fake.clone();
    wait(cx, "the fake to be asked", move |_| fake2.checks() >= 1);
    status_reads(&f, cx, "IRCord is up to date.");

    fake.set(Ok(release("9.9.9")));
    click(&f, cx, "about-check-updates");
    status_reads(&f, cx, "IRCord 9.9.9 is available.");
    shows(&f, cx, "about-install-update");

    fake.set(Err("the server did not answer".into()));
    click(&f, cx, "about-check-updates");
    status_reads(&f, cx, "the server did not answer");
    assert!(fake.installed().is_empty(), "a check installs nothing");
}

#[gpui_kit::test]
fn the_start_up_check_offers_a_release_and_later_installs_nothing(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(release("9.9.9")));
    cx.update(|cx| use_updater(cx, fake.clone(), Duration::ZERO));
    let f = open(cx, true);
    bootstrap(&f, cx);

    let window = f.window;
    wait(cx, "the update dialog", move |cx| {
        label_shown(window, cx, "Later")
    });
    press_label(&f, cx, "Later");
    wait(cx, "the dialog to close", move |cx| {
        !label_shown(window, cx, "Later")
    });
    assert!(fake.installed().is_empty(), "Later installs nothing");
}

#[gpui_kit::test]
fn about_shows_checking_while_the_check_runs(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(Checked::UpToDate));
    fake.hold(true);
    cx.update(|cx| use_updater(cx, fake.clone(), Duration::from_secs(3600)));
    let f = open(cx, true);
    bootstrap(&f, cx);
    open_about(&f, cx);

    click(&f, cx, "about-check-updates");
    status_reads(&f, cx, "Checking for updates…");
    fake.hold(false);
    status_reads(&f, cx, "IRCord is up to date.");
}

/// On Linux the prompt's OK answer opens the release page, so it closes the
/// dialog and installs nothing; Windows and macOS install instead.
#[cfg(not(any(windows, target_os = "macos")))]
#[gpui_kit::test]
fn the_start_up_prompt_answered_yes_opens_the_release_page(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(release("9.9.9")));
    cx.update(|cx| use_updater(cx, fake.clone(), Duration::ZERO));
    let f = open(cx, true);
    bootstrap(&f, cx);

    let window = f.window;
    wait(cx, "the update dialog", move |cx| {
        label_shown(window, cx, "Open release page")
    });
    press_label(&f, cx, "Open release page");
    wait(cx, "the dialog to close", move |cx| {
        !label_shown(window, cx, "Open release page")
    });
    assert!(fake.installed().is_empty(), "Linux installs nothing");
}

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;

/// A wall clock the test moves, with the app looking at it all the time.
#[derive(Clone)]
struct Time(Arc<AtomicU64>);

impl Time {
    fn install(cx: &mut TestAppContext, fake: &Arc<Fake>, first_check: Duration) -> Self {
        let time = Self(Arc::new(AtomicU64::new(1_000 * HOUR)));
        let (clock, updater) = (time.0.clone(), fake.clone());
        cx.update(|cx| {
            use_updater(cx, updater, first_check);
            use_clock(
                cx,
                move || SystemTime::UNIX_EPOCH + Duration::from_secs(clock.load(Ordering::SeqCst)),
                Duration::from_millis(5),
            );
        });
        time
    }

    fn pass(&self, seconds: u64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }

    fn back(&self, seconds: u64) {
        self.0.fetch_sub(seconds, Ordering::SeqCst);
    }
}

/// Wait until the fake was asked `count` times and the state is `status`.
fn checked(fake: &Arc<Fake>, cx: &mut TestAppContext, count: usize, status: Status) {
    let fake = fake.clone();
    wait(cx, "the check to end", move |cx| {
        fake.checks() == count && tracked(cx).is_some_and(|t| t.read(cx).status == status)
    });
}

/// Let many turns of the app go by.
fn turns(cx: &mut TestAppContext) {
    for _ in 0..30 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.run_until_parked();
}

fn found(version: &str) -> Status {
    Status::Available(Update {
        version: version.parse().unwrap(),
    })
}

/// Wait for the dialog that offers a release.
fn offered(f: &Fixture, cx: &mut TestAppContext) {
    let window = f.window;
    wait(cx, "the update dialog", move |cx| {
        label_shown(window, cx, "Later")
    });
}

fn later(f: &Fixture, cx: &mut TestAppContext) {
    press_label(f, cx, "Later");
    let window = f.window;
    wait(cx, "the dialog to close", move |cx| {
        !label_shown(window, cx, "Later")
    });
}

fn nothing_offered(f: &Fixture, cx: &mut TestAppContext) {
    turns(cx);
    let window = f.window;
    assert!(!cx.update(|cx| label_shown(window, cx, "Later")));
}

#[gpui_kit::test]
fn a_running_app_checks_every_four_hours_and_offers_each_release_once(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(Checked::UpToDate));
    let time = Time::install(cx, &fake, Duration::ZERO);
    let f = open(cx, true);
    bootstrap(&f, cx);
    checked(&fake, cx, 1, Status::UpToDate);

    fake.set(Ok(release("9.9.8")));
    time.pass(4 * HOUR - 1);
    turns(cx);
    assert_eq!(fake.checks(), 1, "not due yet");
    time.pass(1);
    checked(&fake, cx, 2, found("9.9.8"));
    offered(&f, cx);
    later(&f, cx);

    // The same release is not asked about again, but stays on show.
    time.pass(4 * HOUR);
    checked(&fake, cx, 3, found("9.9.8"));
    nothing_offered(&f, cx);

    // A computer that slept for days makes one check, not one per turn missed.
    fake.set(Ok(release("9.9.9")));
    time.pass(72 * HOUR);
    checked(&fake, cx, 4, found("9.9.9"));
    offered(&f, cx);
    later(&f, cx);
    turns(cx);
    assert_eq!(fake.checks(), 4);
    assert!(fake.installed().is_empty());
}

#[gpui_kit::test]
fn a_clock_set_back_does_not_stop_the_checks(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(Checked::UpToDate));
    let time = Time::install(cx, &fake, Duration::ZERO);
    let f = open(cx, true);
    bootstrap(&f, cx);
    checked(&fake, cx, 1, Status::UpToDate);
    time.back(48 * HOUR);
    checked(&fake, cx, 2, Status::UpToDate);
    turns(cx);
    assert_eq!(fake.checks(), 2);
}

#[gpui_kit::test]
fn a_failed_background_check_keeps_the_offer_and_tries_again(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(release("9.9.8")));
    let time = Time::install(cx, &fake, Duration::ZERO);
    let f = open(cx, true);
    bootstrap(&f, cx);
    offered(&f, cx);
    later(&f, cx);
    open_about(&f, cx);
    status_reads(&f, cx, "IRCord 9.9.8 is available.");

    // The offer stays while the check runs, and after it failed.
    fake.set(Err("the server did not answer".into()));
    fake.hold(true);
    time.pass(4 * HOUR);
    checked(&fake, cx, 2, found("9.9.8"));
    shows(&f, cx, "about-install-update");
    fake.hold(false);
    turns(cx);
    checked(&fake, cx, 2, found("9.9.8"));
    shows(&f, cx, "about-install-update");

    fake.set(Ok(release("9.9.9")));
    time.pass(4 * HOUR);
    checked(&fake, cx, 3, found("9.9.9"));
    offered(&f, cx);
    later(&f, cx);
    status_reads(&f, cx, "IRCord 9.9.9 is available.");
}

#[gpui_kit::test]
fn a_release_waits_while_a_dialog_is_open(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(release("9.9.8")));
    let time = Time::install(cx, &fake, Duration::ZERO);
    let f = open(cx, true);
    bootstrap(&f, cx);
    offered(&f, cx);

    // The dialog for the first release is still open when the next is found.
    fake.set(Ok(release("9.9.9")));
    time.pass(4 * HOUR);
    checked(&fake, cx, 2, found("9.9.9"));
    turns(cx);
    press_label(&f, cx, "Later");
    // Now its turn comes, and that answer holds for it as well.
    offered(&f, cx);
    later(&f, cx);
    nothing_offered(&f, cx);
    assert_eq!(fake.checks(), 2);
}

#[gpui_kit::test]
fn opening_about_checks_when_the_last_check_is_old(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(Checked::UpToDate));
    let time = Time::install(cx, &fake, Duration::ZERO);
    let f = open(cx, true);
    bootstrap(&f, cx);
    checked(&fake, cx, 1, Status::UpToDate);

    open_about(&f, cx);
    turns(cx);
    assert_eq!(fake.checks(), 1, "the last check is fresh");

    // Staying on the page checks nothing more; coming back to it does.
    fake.set(Ok(release("9.9.9")));
    time.pass(10 * MINUTE);
    click(&f, cx, "settings-section-device");
    turns(cx);
    assert_eq!(fake.checks(), 1);
    click(&f, cx, "settings-section-about");
    status_reads(&f, cx, "IRCord 9.9.9 is available.");
    assert_eq!(fake.checks(), 2);
    time.pass(10 * MINUTE);
    shows(&f, cx, "about-install-update");
    // About shows it already, so no dialog opens over the page.
    nothing_offered(&f, cx);
    assert_eq!(fake.checks(), 2);
}

#[gpui_kit::test]
fn the_button_over_a_background_check_shows_its_failure(cx: &mut TestAppContext) {
    let fake = Fake::answering(Ok(release("9.9.9")));
    let time = Time::install(cx, &fake, Duration::ZERO);
    let f = open(cx, true);
    bootstrap(&f, cx);
    offered(&f, cx);
    later(&f, cx);
    open_about(&f, cx);

    fake.set(Err("the server did not answer".into()));
    fake.hold(true);
    time.pass(4 * HOUR);
    checked(&fake, cx, 2, found("9.9.9"));
    click(&f, cx, "about-check-updates");
    status_reads(&f, cx, "Checking for updates…");
    fake.hold(false);
    status_reads(&f, cx, "the server did not answer");
    assert_eq!(fake.checks(), 2, "the click joined the running check");
}

/// Without an updater, as in every build without `IRCORD_UPDATES=1`.
#[gpui_kit::test]
fn a_test_build_says_so_and_opens_the_release_page(cx: &mut TestAppContext) {
    let f = open(cx, true);
    bootstrap(&f, cx);
    click(&f, cx, "open-settings");
    shows(&f, cx, "settings-section-about");
    click(&f, cx, "settings-section-about");
    status_reads(&f, cx, "This is a test build. It does not update itself.");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("about-check-updates").is_none());
    })
    .unwrap();
    click(&f, cx, "about-open-releases");
    assert_eq!(cx.opened_url().as_deref(), Some(RELEASES_URL));
}
