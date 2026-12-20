//! The Christmas look (`theme::christmas`): on by itself on 25 December,
//! off when the day ends or the person picks colours of their own, never in
//! the account's appearance, and turned on by hand by a word typed on About.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chrono::{NaiveDate, NaiveDateTime};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Keystroke, TestAppContext};
use ircord_app::features::message_actions;
use ircord_app::route::Route;
use ircord_app::theme::{self, appearance, backdrop, christmas, fade};
use ircord_client::christmas::{self as rules, Kept};
use ircord_client::config::ConfigDir;
use ircord_client::contract::{Appearance, AppearanceFont, AppearanceMode, StoredAppearance};
use ircord_client::documents::APPEARANCE;
use ircord_client::store::appearance::{self as look, Mode};
use ircord_client::store::documents::document_id;
use ircord_client::store::{Changes, topic};
use ircord_client::testing::{CannedServer, Reply};
use serde_json::{Value, json};

use crate::fixture::{Fixture, bootstrap, open_with, wait};

fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(h, min, 0)
        .unwrap()
}

/// A calendar the test moves.
#[derive(Clone)]
struct Calendar(Rc<Cell<NaiveDateTime>>);

impl Calendar {
    /// Give the app this calendar, at `now`.
    fn install(cx: &mut TestAppContext, now: NaiveDateTime) -> Self {
        let calendar = Self(Rc::new(Cell::new(now)));
        let read = calendar.clone();
        cx.update(|cx| christmas::use_clock(cx, move || read.0.get()));
        calendar
    }

    /// Move to `now` and let the app read it, as its timer does.
    fn set(&self, cx: &mut TestAppContext, now: NaiveDateTime) {
        self.0.set(now);
        cx.update(christmas::check);
    }
}

fn serve(server: &CannedServer, settings: Value) {
    serve_with(server, settings, json!([]));
}

/// [`serve`] for an account with personal themes.
fn serve_with(server: &CannedServer, settings: Value, themes: Value) {
    let stored = Arc::new(Mutex::new(json!({"settings": settings, "updatedAt": "r1"})));
    let put = stored.clone();
    server.route_fn("GET", "/api/v1/app/appearance", move |_| {
        Reply::json(200, stored.lock().unwrap().clone())
    });
    server.route_fn("PUT", "/api/v1/app/appearance", move |request| {
        let mut body = request.json();
        body["updatedAt"] = json!("r2");
        *put.lock().unwrap() = body.clone();
        Reply::json(200, body)
    });
    server.route_fn("GET", "/api/v1/app/themes", move |_| {
        Reply::json(
            200,
            json!({"format": 1, "customCss": true, "themes": themes, "updatedAt": "l1"}),
        )
    });
}

/// Signed in, with the account's look (Nord, dark) arrived and settled.
fn signed_in(cx: &mut TestAppContext) -> Fixture {
    signed_in_with(cx, |s| {
        serve(s, json!({"mode": "dark", "schemeDark": "nord-dark"}))
    })
}

fn signed_in_with(cx: &mut TestAppContext, serve: impl FnOnce(&CannedServer)) -> Fixture {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    wait(cx, "the appearance", |cx| {
        let session = f.session.read(cx);
        let client = session.client().unwrap().read();
        client.documents.appearance.is_loaded() && client.documents.themes.is_loaded()
    });
    settle(cx);
    f
}

fn settle(cx: &mut TestAppContext) {
    wait(cx, "the colours to settle", |cx| !fade::active(cx));
}

fn tokens(scheme: &'static look::Scheme) -> look::Tokens {
    look::scheme_tokens(scheme, None)
}

fn nord() -> look::Tokens {
    tokens(look::scheme_for("nord-dark", Mode::Dark))
}

fn eve() -> look::Tokens {
    tokens(rules::scheme(Mode::Dark))
}

/// Whether the day's look is what the window shows.
fn dressed(cx: &mut TestAppContext) -> bool {
    settle(cx);
    cx.update(|cx| {
        let t = theme::get(cx);
        assert_eq!(t.christmas, christmas::on(cx));
        if t.christmas {
            assert_eq!(t.main, theme::hex(eve().main));
            assert_eq!(t.accent, theme::hex(eve().accent));
        } else {
            assert_eq!(t.main, theme::hex(nord().main));
        }
        t.christmas
    })
}

fn saved_appearances(f: &Fixture) -> Vec<Value> {
    f.server
        .requests()
        .into_iter()
        .filter(|r| r.method == "PUT" && r.path == "/api/v1/app/appearance")
        .map(|r| r.json()["settings"].clone())
        .collect()
}

/// What this device keeps of the day, as its state file has it.
fn kept(f: &Fixture, cx: &mut TestAppContext) -> Kept {
    cx.update(|cx| f.session.read(cx).config.section::<Kept>(rules::SECTION))
}

/// Nothing of the day is in the account's appearance or this device's copy.
fn nothing_was_written(f: &Fixture, cx: &mut TestAppContext) {
    for saved in saved_appearances(f) {
        assert!(!saved.to_string().contains("christmas"), "{saved}");
    }
    let device = cx.update(|cx| {
        let config: ConfigDir = f.session.read(cx).config.clone();
        serde_json::to_string(&config.section::<look::Device>("appearance")).unwrap()
    });
    assert!(!device.contains("christmas"), "{device}");
    let shown = cx.update(|cx| appearance::look(cx));
    assert_eq!(shown.scheme_dark, "nord-dark", "the account's own choice");
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn shows(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    let window = f.window;
    wait(cx, id, move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(id).is_some()
            })
            .unwrap_or(false)
    });
}

/// Type `text` as keys, one by one, wherever the focus is.
fn type_keys(f: &Fixture, cx: &mut TestAppContext, text: &str) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        let os = cx.platform_info().os;
        for c in text.chars() {
            let mut key = Keystroke::parse_with_os(&c.to_lowercase().to_string(), os).unwrap();
            key.key_char = Some(c.to_string());
            window.dispatch_keystroke(key, cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
}

fn open_about(f: &Fixture, cx: &mut TestAppContext) {
    click(f, cx, "open-settings");
    shows(f, cx, "settings-section-about");
    click(f, cx, "settings-section-about");
    shows(f, cx, "about-logo");
}

#[gpui_kit::test]
fn without_a_calendar_no_day_is_the_day(cx: &mut TestAppContext) {
    // The fixture follows no calendar, so the other tests draw the same on
    // 25 December as on any day.
    let _f = signed_in(cx);
    assert!(!dressed(cx));
}

#[gpui_kit::test]
fn on_the_day_it_is_on_and_the_account_is_untouched(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    Calendar::install(cx, at(2026, 12, 25, 9, 30));
    assert!(dressed(cx));
    wait(cx, "the day's picture", |cx| {
        backdrop::get(cx).is_some_and(|b| b.spec.path == rules::picture_path(Mode::Dark))
    });
    nothing_was_written(&f, cx);
    assert!(saved_appearances(&f).is_empty(), "nothing was saved at all");
    assert_eq!(kept(&f, cx), Kept::default());
    // The settings describe the account's own look, not the one drawn.
    cx.update(|cx| {
        assert_eq!(appearance::compiled(cx).scheme, "nord-dark");
        assert_eq!(appearance::compiled(cx).theme, None);
    });
}

/// A personal theme, as the account's library holds it.
fn personal(id: &str, name: &str) -> Value {
    json!({
        "format": 1, "id": id, "name": name, "updatedAt": "s1",
        "base": {"dark": "ircord-dark", "light": "ircord-light"},
        "colors": {"dark": {"canvas": "#0a1018", "surface": "#102030", "overlay": "#2a3a4a",
            "ink": "#e0f0ff", "muted": "#90a0b0", "accent": "#40c0ff",
            "palette": {"red": "#ff6060", "orange": "#ffa060", "yellow": "#ffd060",
                "green": "#60ff90", "cyan": "#60e0ff", "blue": "#6090ff",
                "purple": "#c090ff", "pink": "#ff90c0"}}},
        "css": ""
    })
}

#[gpui_kit::test]
fn a_personal_theme_stays_the_one_in_use_and_editing_it_is_a_pick(cx: &mut TestAppContext) {
    let f = signed_in_with(cx, |s| {
        serve_with(
            s,
            json!({"mode": "dark", "theme": "t-sea"}),
            json!([personal("t-sea", "Sea"), personal("t-moss", "Moss")]),
        )
    });
    Calendar::install(cx, at(2026, 12, 25, 9, 30));
    settle(cx);
    cx.update(|cx| {
        assert!(christmas::on(cx));
        assert_eq!(theme::get(cx).main, theme::hex(eve().main));
        // The settings still have the theme as the one in use.
        assert_eq!(appearance::compiled(cx).theme.as_deref(), Some("t-sea"));
    });
    // Another theme of the library is edited: not the look, so no pick.
    let renamed = |id: &str, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let mut library = appearance::library(cx).unwrap();
            for theme in &mut library.themes {
                if theme.id.as_deref() == Some(id) {
                    theme.name = Some("Renamed".into());
                }
            }
            appearance::set_library(library, cx);
        });
    };
    renamed("t-moss", cx);
    cx.update(|cx| assert!(christmas::on(cx), "another theme changed"));
    assert_eq!(kept(&f, cx), Kept::default());
    // The one in use is edited: theirs shows, and the day's look is put away.
    renamed("t-sea", cx);
    settle(cx);
    cx.update(|cx| {
        assert!(!christmas::on(cx));
        assert_eq!(theme::get(cx).main, theme::hex(0x102030));
    });
    assert_eq!(kept(&f, cx).dismissed.as_deref(), Some("2026-12-25"));
}

#[gpui_kit::test]
fn turning_sync_on_adopts_the_accounts_colours_and_is_a_pick(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    // This device has colours of its own, apart from the account's Nord.
    cx.update(|cx| {
        appearance::set_sync(cx, false);
        appearance::edit(cx, |a| a.scheme_dark = Some("catppuccin-mocha".into()));
    });
    Calendar::install(cx, at(2026, 12, 25, 9, 30));
    settle(cx);
    cx.update(|cx| {
        assert!(christmas::on(cx));
        assert_eq!(theme::get(cx).main, theme::hex(eve().main));
        assert_eq!(appearance::look(cx).scheme_dark, "catppuccin-mocha");
    });
    cx.update(|cx| appearance::set_sync(cx, true));
    assert!(!dressed(cx), "the account's Nord shows");
    cx.update(|cx| assert_eq!(appearance::look(cx).scheme_dark, "nord-dark"));
    assert_eq!(kept(&f, cx).dismissed.as_deref(), Some("2026-12-25"));
}

#[gpui_kit::test]
fn a_running_app_puts_it_on_at_midnight_and_takes_it_off_at_the_next(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    let calendar = Calendar::install(cx, at(2026, 12, 24, 23, 59));
    assert!(!dressed(cx));
    calendar.set(cx, at(2026, 12, 25, 0, 0));
    assert!(dressed(cx));
    calendar.set(cx, at(2026, 12, 25, 23, 59));
    assert!(dressed(cx));
    calendar.set(cx, at(2026, 12, 26, 0, 0));
    assert!(!dressed(cx), "the look from before is back by itself");
    wait(cx, "no picture", |cx| backdrop::get(cx).is_none());
    // The clock is set back, or the computer wakes in another time zone.
    calendar.set(cx, at(2026, 12, 25, 22, 0));
    assert!(dressed(cx));
    calendar.set(cx, at(2026, 12, 24, 22, 0));
    assert!(!dressed(cx));
    nothing_was_written(&f, cx);
    assert!(saved_appearances(&f).is_empty());
}

#[gpui_kit::test]
fn a_pick_on_the_day_shows_at_once_and_keeps_it_off_for_the_day(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    let calendar = Calendar::install(cx, at(2026, 12, 25, 9, 30));
    assert!(dressed(cx));
    cx.update(|cx| {
        appearance::edit(cx, |a| a.scheme_dark = Some("catppuccin-mocha".into()));
    });
    cx.update(|cx| {
        let mocha = tokens(look::scheme_for("catppuccin-mocha", Mode::Dark));
        assert!(!christmas::on(cx));
        assert_eq!(theme::settled(cx).main, theme::hex(mocha.main), "at once");
        assert!(!theme::settled(cx).christmas);
    });
    settle(cx);
    // Their pick went to the account as any pick does, and only that.
    wait(cx, "the pick to be saved", |_| {
        saved_appearances(&f).len() == 1
    });
    assert_eq!(saved_appearances(&f)[0]["schemeDark"], "catppuccin-mocha");
    // Later that day it is still off; only the day is kept on this device.
    calendar.set(cx, at(2026, 12, 25, 18, 0));
    cx.update(|cx| assert!(!christmas::on(cx)));
    assert_eq!(kept(&f, cx).dismissed.as_deref(), Some("2026-12-25"));
    // The day after, nothing is kept; next year it comes again.
    calendar.set(cx, at(2026, 12, 26, 8, 0));
    assert_eq!(kept(&f, cx), Kept::default());
    calendar.set(cx, at(2027, 12, 25, 8, 0));
    cx.update(|cx| assert!(christmas::on(cx)));
}

#[gpui_kit::test]
fn picking_the_colours_the_account_already_has_is_a_pick_too(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    Calendar::install(cx, at(2026, 12, 25, 9, 30));
    assert!(dressed(cx));
    // Their own scheme is the one the settings show as chosen; choosing it
    // changes nothing in the account, and still brings their look back.
    let changed =
        cx.update(|cx| appearance::edit(cx, |a| a.scheme_dark = Some("nord-dark".into())));
    assert!(!changed);
    assert!(!dressed(cx));
    assert!(saved_appearances(&f).is_empty());
    assert_eq!(kept(&f, cx).dismissed.as_deref(), Some("2026-12-25"));
}

#[gpui_kit::test]
fn what_is_not_colour_changes_under_it(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    Calendar::install(cx, at(2026, 12, 25, 9, 30));
    assert!(dressed(cx));
    cx.update(|cx| {
        appearance::edit(cx, |a| a.font = Some(AppearanceFont::Inter));
        appearance::edit_other(cx, |a| a.interface_scale = Some(110));
    });
    assert!(dressed(cx), "the font and the scale are theirs under it");
    cx.update(|cx| {
        assert_eq!(theme::get(cx).font.as_ref(), "Inter");
        assert_eq!(theme::get(cx).scale, 1.1);
    });
    // Both went to the account, and neither took the day's colours along.
    wait(cx, "the changes to be saved", |_| {
        saved_appearances(&f)
            .last()
            .is_some_and(|saved| saved["interfaceScale"] == 110)
    });
    nothing_was_written(&f, cx);
}

#[gpui_kit::test]
fn a_change_from_another_device_is_not_a_pick_here(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    Calendar::install(cx, at(2026, 12, 25, 9, 30));
    assert!(dressed(cx));
    // The account's appearance changes elsewhere and arrives here.
    cx.update(|cx| {
        let client = f.session.read(cx).client().cloned().unwrap();
        client.change(|w| {
            w.documents.appearance.read_done(Ok(StoredAppearance {
                settings: Some(Appearance {
                    mode: Some(AppearanceMode::Dark),
                    scheme_dark: Some("catppuccin-mocha".into()),
                    ..Default::default()
                }),
                updated_at: Some("r9".into()),
            }));
            Changes::topic_id(topic::DOCUMENTS, document_id(APPEARANCE.document))
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(appearance::look(cx).scheme_dark, "catppuccin-mocha");
        assert!(christmas::on(cx), "still on");
    });
    settle(cx);
    cx.update(|cx| assert_eq!(theme::get(cx).main, theme::hex(eve().main)));
    assert_eq!(kept(&f, cx), Kept::default());
}

/// Start the app as `run` does, on a device whose state file has `kept`,
/// with the calendar at `now`.
fn started(cx: &mut TestAppContext, kept: Option<&Kept>, now: NaiveDateTime) -> std::path::PathBuf {
    use ircord_client::credentials::{CredentialStore, MemoryStore};
    let dir = std::env::temp_dir().join(format!(
        "ircord-christmas-{}",
        ircord_client::client::random_id()
    ));
    let config = ConfigDir::at(dir.join("config"));
    config
        .save_section(
            "appearance",
            &look::Device {
                sync: false,
                settings: Some(Appearance {
                    mode: Some(AppearanceMode::Dark),
                    ..Default::default()
                }),
            },
        )
        .unwrap();
    if let Some(kept) = kept {
        config.save_section(rules::SECTION, kept).unwrap();
    }
    let runtime = ircord_client::client::runtime().unwrap();
    let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryStore::default());
    cx.executor().allow_parking();
    cx.update(|cx| {
        ircord_app::notify::identify(cx);
        gpui_kit::init(cx);
        ircord_app::init(cx);
        christmas::use_clock(cx, move || now);
        let session =
            cx.new(|cx| ircord_app::session::Session::new(runtime, config, credentials, cx));
        ircord_app::open_main_window(session, cx);
    });
    dir
}

#[gpui_kit::test]
fn started_on_the_day_it_is_on_from_the_first_frame(cx: &mut TestAppContext) {
    let dir = started(cx, None, at(2026, 12, 25, 7, 0));
    cx.update(|cx| {
        assert!(!fade::active(cx), "no fade at start-up");
        assert!(theme::get(cx).christmas);
        assert_eq!(theme::get(cx).main, theme::hex(eve().main));
    });
    // Quitting on the day leaves nothing of it in the state file.
    let config = ConfigDir::at(dir.join("config"));
    assert_eq!(config.section::<Kept>(rules::SECTION), Kept::default());
    let device = serde_json::to_string(&config.section::<look::Device>("appearance")).unwrap();
    assert!(!device.contains("christmas"), "{device}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn restarted_on_the_day_after_a_pick_it_stays_off(cx: &mut TestAppContext) {
    let kept = Kept {
        dismissed: Some("2026-12-25".into()),
    };
    let dir = started(cx, Some(&kept), at(2026, 12, 25, 19, 0));
    cx.update(|cx| {
        assert!(!christmas::on(cx));
        assert!(!fade::active(cx));
        assert_eq!(theme::get(cx).main, theme::Theme::dark().main);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn restarted_a_year_after_a_pick_it_is_on_again(cx: &mut TestAppContext) {
    let kept = Kept {
        dismissed: Some("2026-12-25".into()),
    };
    let dir = started(cx, Some(&kept), at(2027, 12, 25, 8, 0));
    cx.update(|cx| assert!(theme::get(cx).christmas));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn the_word_typed_on_about_turns_it_on_and_off_on_any_day(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    let calendar = Calendar::install(cx, at(2026, 7, 3, 14, 0));
    open_about(&f, cx);
    type_keys(&f, cx, "hohoh");
    assert!(!dressed(cx), "not before the whole word");
    type_keys(&f, cx, "o");
    assert!(dressed(cx));
    nothing_was_written(&f, cx);
    assert!(saved_appearances(&f).is_empty());
    assert_eq!(kept(&f, cx), Kept::default(), "by hand, nothing is kept");
    // Nothing typed here went to the message box or anywhere else.
    cx.update(|cx| {
        assert_eq!(message_actions::box_text(cx), "");
        assert_eq!(f.session.read(cx).route(), Some(Route::Settings));
    });

    // The word again turns it off.
    type_keys(&f, cx, "HoHoHo");
    assert!(!dressed(cx));

    // On again; it ends with the day.
    type_keys(&f, cx, "hohoho");
    assert!(dressed(cx));
    calendar.set(cx, at(2026, 7, 4, 0, 0));
    assert!(!dressed(cx));

    // On again; a pick ends it, and leaves no day to stay away on.
    type_keys(&f, cx, "hohoho");
    assert!(dressed(cx));
    cx.update(|cx| {
        appearance::edit(cx, |a| a.scheme_dark = Some("nord-dark".into()));
    });
    assert!(!dressed(cx));
    assert_eq!(kept(&f, cx), Kept::default());
    cx.update(|cx| assert_eq!(message_actions::box_text(cx), ""));
}

#[gpui_kit::test]
fn on_the_day_the_word_brings_it_back_after_a_pick(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    Calendar::install(cx, at(2026, 12, 25, 9, 30));
    cx.update(|cx| {
        appearance::edit(cx, |a| a.scheme_dark = Some("nord-dark".into()));
    });
    assert!(!dressed(cx));
    open_about(&f, cx);
    type_keys(&f, cx, "hohoho");
    assert!(dressed(cx));
    assert_eq!(kept(&f, cx), Kept::default(), "the day is the day again");
    type_keys(&f, cx, "hohoho");
    assert!(!dressed(cx));
    assert_eq!(kept(&f, cx).dismissed.as_deref(), Some("2026-12-25"));
}

#[gpui_kit::test]
fn the_word_does_nothing_anywhere_else(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    Calendar::install(cx, at(2026, 7, 3, 14, 0));
    // In the conversation it is text for the message box.
    type_keys(&f, cx, "hohoho");
    assert!(!dressed(cx));
    cx.update(|cx| assert_eq!(message_actions::box_text(cx), "hohoho"));
    // On another settings section.
    click(&f, cx, "open-settings");
    shows(&f, cx, "settings-section-about");
    click(&f, cx, "settings-section-appearance");
    type_keys(&f, cx, "hohoho");
    assert!(!dressed(cx));
    // In the settings search, with About open behind it.
    click(&f, cx, "settings-section-about");
    shows(&f, cx, "about-logo");
    click(&f, cx, "settings-search");
    type_keys(&f, cx, "hohoho");
    assert!(!dressed(cx));
    cx.update(|cx| assert_eq!(message_actions::box_text(cx), "hohoho"));
}

#[gpui_kit::test]
fn nothing_in_the_settings_names_it(cx: &mut TestAppContext) {
    let _f = signed_in(cx);
    cx.update(|cx| {
        let sections = ircord_app::registry::get(cx).settings_sections.to_vec();
        for word in ["christmas", "xmas", "hohoho", "snow", "holiday", "festive"] {
            assert!(
                ircord_app::settings::search(&sections, word).is_empty(),
                "the settings search finds {word}"
            );
        }
    });
    for scheme in look::schemes() {
        assert!(!rules::is_scheme(scheme.id));
        assert_ne!(scheme.family, rules::scheme(Mode::Dark).family);
    }
}

/// The lights' bulbs drawn by one frame.
fn bulbs(f: &Fixture, cx: &mut TestAppContext) -> usize {
    cx.update_window(f.window, |_, window, cx| {
        christmas::lights::take_drawn(cx);
        window.render_frame(cx);
        christmas::lights::take_drawn(cx)
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_lights_hang_while_it_is_on_and_snow_falls_in_flurries(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    assert_eq!(bulbs(&f, cx), 0);
    cx.update_window(f.window, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    let calendar = Calendar::install(cx, at(2026, 12, 25, 9, 30));
    // Coming on started a flurry; a frame of the active window draws flakes.
    cx.update(|cx| assert!(christmas::snow::snowing(cx)));
    assert!(dressed(cx));
    let before = cx.update(|cx| christmas::snow::painted(cx));
    assert!(bulbs(&f, cx) > 10, "a string of lights along the card");
    let active = cx
        .update_window(f.window, |_, window, _| window.is_window_active())
        .unwrap();
    if active {
        assert!(cx.update(|cx| christmas::snow::painted(cx)) > before);
    } else {
        // A window nobody looks at draws no snow and ends the flurry.
        assert_eq!(cx.update(|cx| christmas::snow::painted(cx)), before);
        cx.update(|cx| assert!(!christmas::snow::snowing(cx)));
    }
    // Off: no lights, no snow.
    calendar.set(cx, at(2026, 12, 26, 9, 30));
    assert!(!dressed(cx));
    assert_eq!(bulbs(&f, cx), 0);
    let before = cx.update(|cx| christmas::snow::painted(cx));
    cx.update_window(f.window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    assert_eq!(cx.update(|cx| christmas::snow::painted(cx)), before);
}

#[gpui_kit::test]
fn with_reduced_motion_it_does_not_snow(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |s| {
        serve(
            s,
            json!({"mode": "dark", "schemeDark": "nord-dark", "motion": "reduced"}),
        )
    });
    bootstrap(&f, cx);
    wait(cx, "the appearance", |cx| theme::get(cx).reduced_motion);
    Calendar::install(cx, at(2026, 12, 25, 9, 30));
    cx.update(|cx| {
        assert!(theme::get(cx).christmas, "at once, without a fade");
        assert!(!christmas::snow::snowing(cx));
        christmas::snow::flurry(cx);
        assert!(!christmas::snow::snowing(cx));
    });
    assert!(bulbs(&f, cx) > 10, "the lights do not move; they stay");
    assert_eq!(cx.update(|cx| christmas::snow::painted(cx)), 0);
}
