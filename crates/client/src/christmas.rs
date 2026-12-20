//! The Christmas look: a layer the app draws over the account's own
//! appearance on the first day of Christmas, 25 December by this device's
//! calendar, and takes off again when that day ends.
//!
//! It is never part of the appearance document, which the account's other
//! devices and the web client share: [`compile`] dresses the look the
//! account has, and nothing here is written back. All this device keeps
//! ([`Kept`]) is the day the look was put away, so it stays away for the
//! rest of that day across a restart.
//!
//! The rules take the date they are asked about, so they are tested without
//! a clock: [`Season`] is the state (on for the day, put away, turned on by
//! hand), [`next_check`] says when to look at the calendar again.

use std::time::Duration;

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use ircord_contract::{Appearance, AppearanceAccent, AppearanceMode};
use serde::{Deserialize, Serialize};

use crate::store::appearance::{
    self as look, Backdrop, BackdropFit, BackdropPlacement, BackdropPosition, Compiled, Look, Mode,
    Palette, Scheme, Seeds,
};

/// The section of the device state [`Kept`] is saved in.
pub const SECTION: &str = "christmas";

/// Whether `date` is the first day of Christmas.
pub fn is_first_day(date: NaiveDate) -> bool {
    date.month() == 12 && date.day() == 25
}

/// What this device remembers between launches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The day the look was put away, `YYYY-MM-DD`.
    pub dismissed: Option<String>,
}

/// Whether the look is on, and why.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Season {
    /// The day the person chose another look; the layer stays off that day.
    dismissed: Option<NaiveDate>,
    /// The day it was turned on by hand. Not kept: it ends with the app.
    by_hand: Option<NaiveDate>,
}

impl Season {
    /// The state a start finds on this device.
    pub fn restore(kept: &Kept) -> Self {
        Self {
            dismissed: kept
                .dismissed
                .as_deref()
                .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()),
            by_hand: None,
        }
    }

    /// What to save on this device.
    pub fn kept(&self) -> Kept {
        Kept {
            dismissed: self.dismissed.map(|d| d.format("%Y-%m-%d").to_string()),
        }
    }

    /// Whether the look is drawn on `today`.
    pub fn shown(&self, today: NaiveDate) -> bool {
        self.by_hand == Some(today) || (is_first_day(today) && self.dismissed != Some(today))
    }

    /// The calendar was read and says `today`: what belonged to another day
    /// is over. A look turned on by hand ends with its day, and a day it
    /// was put away on is forgotten once that day has passed.
    pub fn tick(&mut self, today: NaiveDate) {
        if self.by_hand != Some(today) {
            self.by_hand = None;
        }
        if self.dismissed.is_some_and(|day| day < today) {
            self.dismissed = None;
        }
    }

    /// The person chose a look of their own on `today`: theirs shows, and on
    /// the day itself the layer stays off until the day is over.
    pub fn picked(&mut self, today: NaiveDate) {
        if !self.shown(today) {
            return;
        }
        self.by_hand = None;
        if is_first_day(today) {
            self.dismissed = Some(today);
        }
    }

    /// The hand switch, pressed on `today`: off when the look is on, as if
    /// another look had been picked; otherwise on, also on the day itself
    /// after it was put away.
    pub fn toggle(&mut self, today: NaiveDate) {
        if self.shown(today) {
            self.picked(today);
        } else if is_first_day(today) {
            self.dismissed = None;
        } else {
            self.by_hand = Some(today);
        }
    }
}

/// How often the calendar is read while nothing else prompts it. A sleeping
/// computer's timers stand still, and the clock or the time zone can change
/// under a running app, so the date is read again rather than counted down to.
pub const CHECK_EVERY: Duration = Duration::from_secs(30);

/// How long to wait at `now` before reading the calendar again: until just
/// after midnight when that is near, else [`CHECK_EVERY`].
pub fn next_check(now: NaiveDateTime) -> Duration {
    let midnight = now
        .date()
        .succ_opt()
        .and_then(|day| day.and_hms_opt(0, 0, 0))
        .and_then(|next| (next - now).to_std().ok())
        .map_or(CHECK_EVERY, |left| left + Duration::from_millis(50));
    midnight.min(CHECK_EVERY)
}

/// Whether going from `before` to `after` chose colours: the mode, a scheme,
/// the accent or a personal theme. The font, scale, density, corners and
/// motion are the person's under the layer too, so changing them is no pick.
pub fn is_pick(before: &Look, after: &Look) -> bool {
    before.mode != after.mode
        || before.scheme_dark != after.scheme_dark
        || before.scheme_light != after.scheme_light
        || before.accent != after.accent
        || before.accent_custom != after.accent_custom
        || before.theme != after.theme
}

/// Whether `change` sets any of the colour choices, whatever it sets them
/// to: it is run on a copy of `before` whose choices are values no control
/// offers, and a choice that is no longer that value was set. Choosing the
/// colours the account already has is a pick too; they were not what the
/// day drew.
///
/// It sees only a choice that `change` assigns whatever the field held: a
/// `change` that keeps a choice because of the value it finds there is not
/// seen. One that depends on the look reads it before, outside `change`.
pub fn chooses_colours(before: &Appearance, change: &impl Fn(&mut Appearance)) -> bool {
    const NOT_A_CHOICE: &str = "\u{1}";
    let unset = || Some(NOT_A_CHOICE.to_string());
    let mut probe = Appearance {
        mode: Some(AppearanceMode::Unknown),
        scheme_dark: unset(),
        scheme_light: unset(),
        accent: Some(AppearanceAccent::Unknown),
        accent_custom: unset(),
        theme: unset(),
        ..before.clone()
    };
    change(&mut probe);
    probe.mode != Some(AppearanceMode::Unknown)
        || probe.scheme_dark != unset()
        || probe.scheme_light != unset()
        || probe.accent != Some(AppearanceAccent::Unknown)
        || probe.accent_custom != unset()
        || probe.theme != unset()
}

/// What is typed on About to turn the look on and off by hand.
pub const WORD: &str = "hohoho";

/// Listens for [`WORD`] among the keys typed, whatever their case.
#[derive(Debug, Default, Clone)]
pub struct Typed {
    /// The end of what was typed, as long as it could still become the word.
    heard: String,
}

impl Typed {
    /// A key was typed; true when it completes the word. The listening then
    /// starts over, so the word again is a second press of the switch.
    pub fn key(&mut self, typed: &str) -> bool {
        self.heard.push_str(&typed.to_lowercase());
        // Keep the longest ending that begins the word: "hhoho" is on its
        // way, "hox" is not.
        while !WORD.starts_with(self.heard.as_str()) {
            let first = self.heard.chars().next().map_or(0, char::len_utf8);
            self.heard.drain(..first);
        }
        if self.heard == WORD {
            self.heard.clear();
            return true;
        }
        false
    }

    /// Anything else happened (the page was left): start over.
    pub fn forget(&mut self) {
        self.heard.clear();
    }
}

// ---- The look ------------------------------------------------------------------------------

pub const DARK: &str = "christmas-eve";
pub const LIGHT: &str = "christmas-morning";

/// Christmas Eve: fir green by candlelight. Morning: fresh snow and holly.
/// Neither is in `appearance::FAMILIES`, so no picker lists them and a
/// stored appearance that names one is cleaned back to the default.
#[rustfmt::skip]
static SCHEMES: [Scheme; 2] = [
    Scheme { id: DARK, family: "christmas", name: "Christmas Eve", mode: Mode::Dark, source: "",
        seeds: Seeds { canvas: 0x0a1613, surface: 0x11201b, overlay: 0x2a443c, ink: 0xf5eddc, muted: 0xa5b5a8, accent: 0xe8b860,
            palette: Palette { red: 0xf08a84, orange: 0xf0a878, yellow: 0xf0d890, green: 0x8fd6a8, cyan: 0x8fd0d0, blue: 0x9dbcf0, purple: 0xc8b0f0, pink: 0xf0a0b8 } },
        tokens: &[] },
    Scheme { id: LIGHT, family: "christmas", name: "Christmas Morning", mode: Mode::Light, source: "",
        seeds: Seeds { canvas: 0xe3ece8, surface: 0xfbfdfc, overlay: 0xd2e0da, ink: 0x1c2b25, muted: 0x586b62, accent: 0xb3243c,
            palette: Palette { red: 0xb42b1a, orange: 0x9a5a1e, yellow: 0x82690f, green: 0x23744c, cyan: 0x1f6f78, blue: 0x2f62a8, purple: 0x7448b0, pink: 0xa83a6a } },
        tokens: &[] },
];

/// The scheme drawn in `mode`.
pub fn scheme(mode: Mode) -> &'static Scheme {
    match mode {
        Mode::Dark => &SCHEMES[0],
        Mode::Light => &SCHEMES[1],
    }
}

/// Whether `id` is one of the two schemes.
pub fn is_scheme(id: &str) -> bool {
    id == DARK || id == LIGHT
}

/// The name the app's own picture goes by in a [`Backdrop`]. It is drawn in
/// code, not read from the server, and is no upload path.
pub fn picture_path(mode: Mode) -> &'static str {
    match mode {
        Mode::Dark => "christmas:eve",
        Mode::Light => "christmas:morning",
    }
}

/// The mode of the picture `path` names, when it is one of the app's own.
pub fn picture_mode(path: &str) -> Option<Mode> {
    [Mode::Dark, Mode::Light]
        .into_iter()
        .find(|mode| picture_path(*mode) == path)
}

/// `look` dressed for the day: its font, scale, density, corners and motion,
/// in the day's colours, with the day's picture behind the conversation. The
/// picture is painted in colours text already reads on, so nothing covers it.
pub fn compile(look: &Look, mode: Mode, system_reduced: bool) -> Compiled {
    let plain = Look {
        theme: None,
        ..look.clone()
    };
    let scheme = scheme(mode);
    let mut compiled = look::compile(&plain, mode, &[], system_reduced);
    compiled.scheme = scheme.id;
    compiled.tokens = look::scheme_tokens(scheme, None);
    compiled.backdrop = Some(Backdrop {
        path: picture_path(mode).into(),
        placement: BackdropPlacement::Conversation,
        fit: BackdropFit::Cover,
        position: BackdropPosition::Bottom,
        dim: 0.,
        blur: 0.,
        panel: 1.,
    });
    compiled
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::appearance::{contrast, find_scheme, scheme_tokens};
    use ircord_contract::AppearanceFont;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> NaiveDateTime {
        day(y, m, d).and_hms_opt(h, min, s).unwrap()
    }

    #[test]
    fn only_the_twenty_fifth_of_december_is_the_day() {
        assert!(is_first_day(day(2026, 12, 25)));
        assert!(is_first_day(day(2027, 12, 25)));
        assert!(!is_first_day(day(2026, 12, 24)));
        assert!(!is_first_day(day(2026, 12, 26)));
        assert!(!is_first_day(day(2026, 11, 25)));
        assert!(!is_first_day(day(2027, 1, 25)));
    }

    #[test]
    fn it_is_on_for_the_whole_day_and_no_longer() {
        let season = Season::default();
        // The date is the local one: the last second of the 24th is off, the
        // first of the 25th on, the first of the 26th off again.
        assert!(!season.shown(at(2026, 12, 24, 23, 59, 59).date()));
        assert!(season.shown(at(2026, 12, 25, 0, 0, 0).date()));
        assert!(season.shown(at(2026, 12, 25, 23, 59, 59).date()));
        assert!(!season.shown(at(2026, 12, 26, 0, 0, 0).date()));
    }

    #[test]
    fn a_running_app_crosses_midnight_both_ways() {
        let mut season = Season::default();
        let days = [
            (day(2026, 12, 24), false),
            (day(2026, 12, 25), true),
            (day(2026, 12, 26), false),
            // The clock is set back, or the time zone changes: the day again.
            (day(2026, 12, 25), true),
            (day(2026, 12, 24), false),
        ];
        for (today, on) in days {
            season.tick(today);
            assert_eq!(season.shown(today), on, "{today}");
        }
    }

    #[test]
    fn a_pick_on_the_day_puts_it_away_until_the_day_ends() {
        let today = day(2026, 12, 25);
        let mut season = Season::default();
        season.picked(today);
        assert!(!season.shown(today));
        season.tick(today);
        assert!(!season.shown(today), "still away later that day");
        // After a restart on the same day.
        let mut restarted = Season::restore(&season.kept());
        restarted.tick(today);
        assert!(!restarted.shown(today));
        assert_eq!(
            season.kept().dismissed.as_deref(),
            Some("2026-12-25"),
            "only the day is kept"
        );
    }

    #[test]
    fn it_comes_again_next_year() {
        let mut season = Season::default();
        season.picked(day(2026, 12, 25));
        // A restart that still knows last year's day, and a run that never ended.
        let mut restarted = Season::restore(&season.kept());
        for season in [&mut season, &mut restarted] {
            season.tick(day(2026, 12, 26));
            assert!(!season.shown(day(2026, 12, 26)));
            season.tick(day(2027, 12, 25));
            assert!(season.shown(day(2027, 12, 25)));
        }
        // Even asked before the calendar was read again.
        let stale = Season::restore(&Kept {
            dismissed: Some("2026-12-25".into()),
        });
        assert!(stale.shown(day(2027, 12, 25)));
    }

    #[test]
    fn the_day_after_nothing_is_left_on_the_device() {
        let mut season = Season::default();
        season.picked(day(2026, 12, 25));
        season.tick(day(2026, 12, 26));
        assert_eq!(season.kept(), Kept::default());
        // Untouched on the day, nothing was ever kept.
        let mut untouched = Season::default();
        untouched.tick(day(2026, 12, 25));
        assert_eq!(untouched.kept(), Kept::default());
    }

    #[test]
    fn a_pick_on_another_day_changes_nothing() {
        let mut season = Season::default();
        season.picked(day(2026, 12, 24));
        assert_eq!(season, Season::default());
        season.tick(day(2026, 12, 25));
        assert!(season.shown(day(2026, 12, 25)));
    }

    #[test]
    fn by_hand_it_is_on_until_a_pick_the_end_of_the_day_or_the_switch_again() {
        let today = day(2026, 7, 3);
        let mut season = Season::default();
        season.toggle(today);
        assert!(season.shown(today));
        assert_eq!(season.kept(), Kept::default(), "by hand is never kept");

        // The switch again.
        let mut again = season.clone();
        again.toggle(today);
        assert!(!again.shown(today));
        assert_eq!(again.kept(), Kept::default());

        // A pick.
        let mut picked = season.clone();
        picked.picked(today);
        assert!(!picked.shown(today));
        assert_eq!(picked.kept(), Kept::default(), "no day to stay away on");

        // The day ends, and setting the clock back does not bring it back.
        season.tick(day(2026, 7, 4));
        assert!(!season.shown(day(2026, 7, 4)));
        season.tick(today);
        assert!(!season.shown(today));

        // Quitting ends it: nothing of it is restored.
        let mut other = Season::default();
        other.toggle(today);
        assert!(!Season::restore(&other.kept()).shown(today));
    }

    #[test]
    fn by_hand_on_the_eve_it_runs_on_into_the_day() {
        let mut season = Season::default();
        season.toggle(day(2026, 12, 24));
        season.tick(day(2026, 12, 25));
        assert!(season.shown(day(2026, 12, 25)));
        season.tick(day(2026, 12, 26));
        assert!(!season.shown(day(2026, 12, 26)));
    }

    #[test]
    fn on_the_day_the_switch_brings_it_back_and_puts_it_away() {
        let today = day(2026, 12, 25);
        let mut season = Season::default();
        season.picked(today);
        season.toggle(today);
        assert!(season.shown(today), "back after it was put away");
        assert_eq!(season.kept(), Kept::default());
        assert!(Season::restore(&season.kept()).shown(today));
        season.toggle(today);
        assert!(!season.shown(today), "and away again");
        assert!(!Season::restore(&season.kept()).shown(today));
    }

    #[test]
    fn a_kept_day_that_cannot_be_read_is_no_day() {
        let kept = Kept {
            dismissed: Some("yesterday".into()),
        };
        assert!(Season::restore(&kept).shown(day(2026, 12, 25)));
    }

    #[test]
    fn the_calendar_is_read_just_after_midnight_and_every_half_minute() {
        assert_eq!(next_check(at(2026, 12, 24, 12, 0, 0)), CHECK_EVERY);
        assert_eq!(
            next_check(at(2026, 12, 24, 23, 59, 50)),
            Duration::from_millis(10_050)
        );
        assert_eq!(
            next_check(at(2026, 12, 25, 0, 0, 0)),
            CHECK_EVERY,
            "midnight itself is the new day"
        );
        // Never a busy loop.
        let last = at(2026, 12, 24, 23, 59, 59) + chrono::Duration::milliseconds(999);
        assert!(next_check(last) >= Duration::from_millis(50));
    }

    #[test]
    fn colours_are_a_pick_and_the_rest_is_not() {
        let base = Look::default();
        let pick = |change: fn(&mut Look)| {
            let mut after = base.clone();
            change(&mut after);
            is_pick(&base, &after)
        };
        assert!(pick(|l| l.mode = AppearanceMode::Light));
        assert!(pick(|l| l.scheme_dark = "nord-dark".into()));
        assert!(pick(|l| l.scheme_light = "catppuccin-latte".into()));
        assert!(pick(|l| l.accent = AppearanceAccent::Custom));
        assert!(pick(|l| l.accent_custom = Some(0x112233)));
        assert!(pick(|l| l.theme = Some("t-mine".into())));
        assert!(!pick(|l| l.font = AppearanceFont::Inter));
        assert!(!pick(|l| l.scale = 120));
        assert!(!pick(|_| {}));
    }

    #[test]
    fn a_change_that_sets_a_colour_choice_chooses_colours_even_to_the_same() {
        let before = Appearance {
            scheme_dark: Some("nord-dark".into()),
            theme: Some("t-mine".into()),
            ..Default::default()
        };
        let chooses = |change: &dyn Fn(&mut Appearance)| chooses_colours(&before, &change);
        // The scheme the account already has, picked again.
        assert!(chooses(&|a| a.scheme_dark = Some("nord-dark".into())));
        assert!(chooses(&|a| a.scheme_light = Some("ircord-light".into())));
        assert!(chooses(&|a| a.mode = Some(AppearanceMode::System)));
        assert!(chooses(&|a| a.accent = Some(AppearanceAccent::Scheme)));
        assert!(chooses(&|a| a.accent_custom = None));
        assert!(chooses(&|a| a.theme = Some("t-mine".into())));
        assert!(chooses(&|a| a.theme = None));
        assert!(chooses(&|a| look::reset_look(a)));
        // What is not colour, and nothing at all.
        assert!(!chooses(&|a| a.font = Some(AppearanceFont::Inter)));
        assert!(!chooses(&|a| a.interface_scale = Some(120)));
        assert!(!chooses(&|_| {}));
    }

    #[test]
    fn the_word_is_heard_in_any_case_among_other_keys() {
        let hear = |keys: &str| {
            let mut typed = Typed::default();
            keys.chars().filter(|c| typed.key(&c.to_string())).count()
        };
        assert_eq!(hear("hohoho"), 1);
        assert_eq!(hear("HoHoHo"), 1);
        assert_eq!(hear("hohoh"), 0);
        assert_eq!(hear("xhohohox"), 1);
        assert_eq!(hear("hhohoho"), 1, "a false start does not spoil it");
        assert_eq!(hear("hohohhohoho"), 1);
        assert_eq!(hear("hoho ho"), 0, "another key in the middle starts over");
        assert_eq!(hear("hohohoho"), 1, "two more are not a second word");
        assert_eq!(hear("hohohohohoho"), 2);
        let mut typed = Typed::default();
        for key in ["h", "o", "h", "o", "h"] {
            assert!(!typed.key(key));
        }
        typed.forget();
        assert!(!typed.key("o"));
    }

    #[test]
    fn the_schemes_are_in_no_picker_and_no_stored_appearance() {
        for mode in [Mode::Dark, Mode::Light] {
            let scheme = scheme(mode);
            assert_eq!(scheme.mode, mode);
            assert!(is_scheme(scheme.id));
            assert!(find_scheme(scheme.id).is_none(), "{} is listed", scheme.id);
            assert_eq!(picture_mode(picture_path(mode)), Some(mode));
            assert!(!look::is_upload_path(picture_path(mode)));
        }
        assert!(!is_scheme(look::DEFAULT_DARK));
        // An appearance that names one (edited by hand, or by a later
        // version) is cleaned to the default, like any unknown scheme.
        let stored = Appearance {
            scheme_dark: Some(DARK.into()),
            scheme_light: Some(LIGHT.into()),
            ..Default::default()
        };
        assert_eq!(Look::of(&stored), Look::default());
    }

    #[test]
    fn text_reads_on_every_surface_as_in_the_other_schemes() {
        for mode in [Mode::Dark, Mode::Light] {
            let t = scheme_tokens(scheme(mode), None);
            for surface in t.surfaces() {
                for (name, ink) in [
                    ("text", t.text),
                    ("body", t.body),
                    ("muted", t.muted),
                    ("faint", t.faint),
                    ("accent", t.accent),
                    ("mint", t.mint),
                    ("danger", t.danger),
                    ("yellow", t.yellow),
                ] {
                    assert!(
                        contrast(ink, surface) >= 4.5,
                        "{mode:?}: {name} {ink:06x} on {surface:06x} is {:.2}",
                        contrast(ink, surface)
                    );
                }
            }
            assert!(
                contrast(t.accent_ink, t.accent) >= 4.5,
                "{mode:?}: accent ink"
            );
            for field in [t.input, t.main, t.panel, t.raised, t.sidebar] {
                assert!(
                    contrast(t.control_border, field) >= 3.,
                    "{mode:?}: control edge"
                );
            }
            for code in [
                t.code_keyword,
                t.code_string,
                t.code_number,
                t.code_comment,
                t.code_function,
                t.code_type,
                t.code_property,
                t.code_meta,
                t.code_deletion,
            ] {
                assert!(contrast(code, t.rail) >= 4.5, "{mode:?}: code {code:06x}");
            }
        }
    }

    #[test]
    fn the_day_dresses_the_look_and_keeps_what_is_not_colour() {
        let mine = Look {
            scheme_dark: "nord-dark".into(),
            accent: AppearanceAccent::Custom,
            accent_custom: Some(0x40c0ff),
            font: AppearanceFont::Inter,
            scale: 120,
            theme: Some("t-mine".into()),
            ..Look::default()
        };
        let plain = look::compile(&mine, Mode::Dark, &[], false);
        let dressed = compile(&mine, Mode::Dark, false);
        assert_eq!(dressed.scheme, DARK);
        assert_eq!(dressed.tokens, scheme_tokens(scheme(Mode::Dark), None));
        assert_eq!(dressed.theme, None);
        assert_eq!(dressed.css, None);
        assert_eq!(
            (dressed.font, dressed.scale, dressed.radius, dressed.compact),
            (plain.font, plain.scale, plain.radius, plain.compact)
        );
        let backdrop = dressed.backdrop.expect("the day's picture");
        assert_eq!(backdrop.path, picture_path(Mode::Dark));
        assert_eq!(backdrop.placement, BackdropPlacement::Conversation);
        assert_eq!(compile(&mine, Mode::Light, false).scheme, LIGHT);
        assert!(compile(&mine, Mode::Dark, true).reduced_motion);
    }
}
