//! The Christmas look, kept applied: on by itself on the first day of
//! Christmas, off again when the day ends, and never written to the
//! account. The rules are `ircord_client::christmas`; this module gives them
//! the calendar, keeps the one thing this device remembers, and tells
//! [`appearance`](super::appearance) to dress the look or undress it.
//!
//! The calendar is read at start, every half minute, just after midnight
//! and whenever a window comes forward ([`check`]): a timer cannot be
//! trusted to count down to midnight across a sleep or a change of the
//! clock or time zone. Only the app itself follows the system's calendar
//! ([`follow_calendar`]); a test has none until it picks a day ([`use_clock`]).
//!
//! The look itself: the two schemes (client crate), the picture behind the
//! conversation ([`picture`]), a string of lights along the card's top edge
//! ([`lights`]) and a flurry of snow now and then ([`snow`]).

pub mod lights;
pub mod picture;
pub mod snow;

use std::rc::Rc;

use chrono::{NaiveDate, NaiveDateTime};
use gpui_kit::{App, Global, Task};
use ircord_client::christmas::{self as rules, Kept, Season};
use ircord_client::config::ConfigDir;

/// Where the local date and time come from.
pub type Clock = Rc<dyn Fn() -> NaiveDateTime>;

struct State {
    season: Season,
    /// The date at the last look at the calendar.
    today: NaiveDate,
    /// `None` until [`follow_calendar`] or [`use_clock`]: no day is the day.
    clock: Option<Clock>,
    /// Where [`Kept`] is saved, once a session has started.
    config: Option<ConfigDir>,
    _ticker: Task<()>,
}

impl Global for State {}

/// The state, with no calendar yet: the look is off whatever the date, so
/// a test run on 25 December draws what it does on any other day.
pub(super) fn init(cx: &mut App) {
    if cx.has_global::<State>() {
        return;
    }
    cx.set_global(State {
        season: Season::default(),
        today: NaiveDate::MIN,
        clock: None,
        config: None,
        _ticker: Task::ready(()),
    });
}

/// Follow the system's calendar from now on. The app calls it once at start.
pub fn follow_calendar(cx: &mut App) {
    use_clock(cx, || chrono::Local::now().naive_local());
    let ticker = cx.spawn(async move |cx| {
        loop {
            let wait = cx.update(|cx| {
                let now = cx.global::<State>().clock.as_ref().map(|clock| clock());
                now.map_or(rules::CHECK_EVERY, rules::next_check)
            });
            cx.background_executor().timer(wait).await;
            cx.update(check);
        }
    });
    cx.global_mut::<State>()._ticker = ticker;
}

/// A session started: read what this device kept. Called before the stored
/// look is first applied, so a day it was put away on opens without it.
pub(super) fn attach(config: &ConfigDir, cx: &mut App) {
    let kept = config.section::<Kept>(rules::SECTION);
    let state = cx.global_mut::<State>();
    state.season = Season::restore(&kept);
    state.config = Some(config.clone());
    read_calendar(cx);
}

/// Whether the look is on.
pub fn on(cx: &App) -> bool {
    cx.try_global::<State>()
        .is_some_and(|s| s.season.shown(s.today))
}

/// Read the calendar and save what changed on this device.
fn read_calendar(cx: &mut App) {
    let state = cx.global_mut::<State>();
    let before = state.season.kept();
    if let Some(clock) = &state.clock {
        state.today = clock().date();
    }
    state.season.tick(state.today);
    save(&before, cx);
}

/// Save what this device keeps, when it is not `before` any more.
fn save(before: &Kept, cx: &App) {
    let state = cx.global::<State>();
    let kept = state.season.kept();
    if kept != *before
        && let Some(config) = &state.config
        && let Err(e) = config.save_section(rules::SECTION, &kept)
    {
        log::warn!("could not save the day's look on this device: {e}");
    }
}

/// Read the calendar and show what the day asks for.
pub fn check(cx: &mut App) {
    if !cx.has_global::<State>() {
        return;
    }
    let was = on(cx);
    read_calendar(cx);
    shown_changed(was, cx);
}

/// The person chose colours of their own: the look steps aside. True when
/// it was on; the caller applies the appearance.
pub(super) fn picked(cx: &mut App) -> bool {
    if !on(cx) {
        return false;
    }
    let state = cx.global_mut::<State>();
    let before = state.season.kept();
    state.season.picked(state.today);
    save(&before, cx);
    true
}

/// The hand switch: on when it is off, off when it is on.
pub fn toggle(cx: &mut App) {
    if !cx.has_global::<State>() {
        return;
    }
    let was = on(cx);
    read_calendar(cx);
    let state = cx.global_mut::<State>();
    let before = state.season.kept();
    state.season.toggle(state.today);
    save(&before, cx);
    shown_changed(was, cx);
}

fn shown_changed(was: bool, cx: &mut App) {
    if on(cx) == was {
        return;
    }
    super::appearance::apply(cx);
    if !was {
        snow::flurry(cx);
    }
}

/// Take the local date and time from `clock`, and read it at once. Tests
/// pick the day with it.
pub fn use_clock(cx: &mut App, clock: impl Fn() -> NaiveDateTime + 'static) {
    cx.global_mut::<State>().clock = Some(Rc::new(clock));
    check(cx);
}
