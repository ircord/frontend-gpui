//! Tests for package S0: the settings page, its search, the saving state,
//! Account (password, log out, delete, devices) and About, against the
//! canned server.

use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext};
use ircord_app::route::Route;
use ircord_app::session::Phase;
use ircord_client::testing::{CannedServer, Reply};
use serde_json::json;

use crate::fixture::{Fixture, bootstrap, open_with, wait};

const WAIT: Duration = crate::fixture::HANG_GUARD;

fn serve(server: &CannedServer) {
    server.route(
        "GET",
        "/api/v1/auth/session",
        200,
        json!({"account": {"id": "a1", "username": "me",
            "createdAt": "2026-01-02T10:00:00Z", "expiresAt": "2027-02-03T10:00:00Z",
            "lastSeenAt": "2026-11-20T10:00:00Z"}}),
    );
    server.route(
        "GET",
        "/api/v1/auth/devices",
        200,
        json!({"devices": [
            {"id": "d-phone", "current": false, "name": "", "browser": "Firefox", "os": "Android",
             "formFactor": "phone", "signedInAt": "2026-11-01T10:00:00Z", "status": "offline",
             "lastSeenAt": "2026-11-20T10:00:00Z"},
            {"id": "d-here", "current": true, "name": "", "browser": "IRCord-GPUI", "os": "Linux",
             "formFactor": "desktop", "signedInAt": "2026-11-21T09:00:00Z", "status": "connected"}
        ]}),
    );
    server.route(
        "GET",
        "/api/v1/changelog",
        200,
        json!({"version": "9.8.7", "releases": [
            {"version": "9.8.7", "date": "2026-11-01", "notes": "### New\n\n- Server things."}
        ]}),
    );
}

fn signed_in(cx: &mut TestAppContext) -> Fixture {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    f
}

fn route(f: &Fixture, cx: &mut TestAppContext) -> Option<Route> {
    cx.update(|cx| f.session.read(cx).route())
}

/// Wait until an element is drawn (it may be scrolled out of view),
/// rendering between checks.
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

fn label(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).label().map(str::to_string)
    })
    .unwrap()
}

/// Wait until `id`'s label is `text`: a control can show before its content
/// has come from the server.
fn shows_label(f: &Fixture, cx: &mut TestAppContext, id: &'static str, text: &str) {
    let window = f.window;
    wait(cx, id, move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(id)
                    .and_then(|e| e.label().map(str::to_string))
                    .as_deref()
                    == Some(text)
            })
            .unwrap_or(false)
    });
}

fn open_settings(f: &Fixture, cx: &mut TestAppContext) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("open-settings", cx);
    })
    .unwrap();
    assert_eq!(route(f, cx), Some(Route::Settings));
    shows(f, cx, "settings-content");
    // Profile (S4) is the first section; these tests are about Account.
    shows(f, cx, "settings-section-account");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-section-account", cx);
    })
    .unwrap();
    shows(f, cx, "account-summary");
}

#[gpui_kit::test]
fn the_gear_and_the_key_open_settings_with_sections_under_headings(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    open_settings(&f, cx);
    // Account is under "User settings", after Profile.
    assert_eq!(
        label(&f, cx, "settings-content").as_deref(),
        Some("Account")
    );
    for id in ["settings-section-account", "settings-section-about"] {
        shows(&f, cx, id);
    }
    // Back to the conversation, then the key.
    f.session.update(cx, |s, cx| s.go_back(cx));
    assert_eq!(route(&f, cx), Some(Route::Conversation("c-general".into())));
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("composer-input", cx);
        window.press("ctrl-,", cx);
    })
    .unwrap();
    assert_eq!(route(&f, cx), Some(Route::Settings));
}

#[gpui_kit::test]
fn search_finds_a_row_and_lands_on_it(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    open_settings(&f, cx);
    cx.update_window(f.window, |_, window, cx| {
        window.click("settings-section-about", cx);
        window.render_frame(cx);
        window.click("settings-search", cx);
        window.input("sign out", cx);
    })
    .unwrap();
    shows(&f, cx, "settings-results");
    // "sign out" is a keyword of two Account rows, not a word of About.
    assert_eq!(
        label(&f, cx, "settings-result-log-out").as_deref(),
        Some("Log out, in Account")
    );
    shows(&f, cx, "settings-result-device-sessions");
    cx.update_window(f.window, |_, window, cx| {
        assert!(window.try_find("settings-result-about-ircord").is_none());
        window.click("settings-result-log-out", cx);
    })
    .unwrap();
    shows(&f, cx, "setting-log-out");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("settings-results").is_none(),
            "search closed"
        );
        assert_eq!(window.find("settings-content").label(), Some("Account"));
    })
    .unwrap();

    // Enter opens the first result; a search with nothing says so.
    cx.update_window(f.window, |_, window, cx| {
        window.click("settings-search", cx);
        window.input("zzzz", cx);
    })
    .unwrap();
    shows(&f, cx, "settings-no-matches");
    cx.update_window(f.window, |_, window, cx| {
        window.press("cmd-a", cx);
        window.press("ctrl-a", cx);
        window.input("changelog", cx);
        window.press("enter", cx);
    })
    .unwrap();
    shows(&f, cx, "setting-about-ircord");
    assert_eq!(label(&f, cx, "settings-content").as_deref(), Some("About"));
}

#[gpui_kit::test]
fn the_header_says_when_a_change_is_saved(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    open_settings(&f, cx);
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-save-state").is_none());
    })
    .unwrap();
    cx.update(ircord_app::settings::saved);
    assert_eq!(
        label(&f, cx, "settings-save-state").as_deref(),
        Some("Saved")
    );
}

#[gpui_kit::test]
fn changes_the_password(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    f.server.route_reply(
        "POST",
        "/api/v1/auth/password",
        Reply::problem(403, "The current password is not right."),
    );
    open_settings(&f, cx);
    shows_label(&f, cx, "account-summary", "me");
    cx.update_window(f.window, |_, window, cx| {
        window.click("current-password", cx);
        window.input("wrong", cx);
        window.click("new-password", cx);
        window.input("short", cx);
        window.render_frame(cx);
        assert!(
            window.find("change-password").disabled() == Some(true),
            "too short"
        );
        window.input("-but-longer", cx);
        window.render_frame(cx);
        window.click("change-password", cx);
    })
    .unwrap();
    shows(&f, cx, "password-error");
    assert_eq!(
        label(&f, cx, "password-error").as_deref(),
        Some("The current password is not right.")
    );
    let sent = f
        .server
        .wait_for_nth("POST", "/api/v1/auth/password", 1, WAIT);
    assert_eq!(
        sent.json(),
        json!({"current": "wrong", "password": "short-but-longer"})
    );

    f.server
        .route_reply("POST", "/api/v1/auth/password", Reply::empty());
    cx.update_window(f.window, |_, window, cx| {
        window.click("change-password", cx);
    })
    .unwrap();
    shows(&f, cx, "password-saved");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("password-error").is_none());
        assert!(
            window.find("change-password").disabled() == Some(true),
            "the fields are cleared"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn lists_devices_and_signs_one_out(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    f.server
        .route_reply("DELETE", "/api/v1/auth/devices/d-phone", Reply::empty());
    open_settings(&f, cx);
    // Land on the list the way a search result does: it scrolls into view.
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("device-sessions"), cx));
    shows(&f, cx, "device-list");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(window.find("sign-out-d-phone").visible(), "scrolled to");
    })
    .unwrap();
    shows_label(&f, cx, "device-d-here", "IRCord-GPUI on Linux, this device");
    shows_label(&f, cx, "device-d-phone", "Firefox on Android");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        // This device is listed first.
        let rows = [window.find("device-d-here"), window.find("device-d-phone")];
        assert!(rows[0].bounds().origin.y < rows[1].bounds().origin.y);
        window.click("sign-out-d-phone", cx);
        window.render_frame(cx);
        assert!(window.try_find("dialog").is_some(), "asks first");
        window.click("ok", cx);
    })
    .unwrap();
    f.server
        .wait_for_nth("DELETE", "/api/v1/auth/devices/d-phone", 1, WAIT);
    shows(&f, cx, "devices-notice");
    assert_eq!(
        label(&f, cx, "devices-notice").as_deref(),
        Some("Signed out Firefox on Android.")
    );
    cx.update(|cx| assert!(matches!(f.session.read(cx).phase, Phase::SignedIn { .. })));
}

#[gpui_kit::test]
fn a_refused_deletion_says_why_and_a_deletion_signs_out(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    f.server.route_reply(
        "DELETE",
        "/api/v1/auth/account",
        Reply::problem(403, "The password is not right."),
    );
    open_settings(&f, cx);
    let delete = |f: &Fixture, cx: &mut TestAppContext, password: &str| {
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            window.click("delete-account-button", cx);
            window.render_frame(cx);
            window.click("delete-password", cx);
            window.input(password, cx);
            window.render_frame(cx);
            window.click("delete-confirm", cx);
        })
        .unwrap();
    };
    delete(&f, cx, "wrong");
    shows(&f, cx, "delete-error");
    assert_eq!(
        label(&f, cx, "delete-error").as_deref(),
        Some("The password is not right.")
    );
    let sent = f
        .server
        .wait_for_nth("DELETE", "/api/v1/auth/account", 1, WAIT);
    assert_eq!(sent.json(), json!({"password": "wrong"}));
    cx.update(|cx| assert!(matches!(f.session.read(cx).phase, Phase::SignedIn { .. })));

    f.server
        .route_reply("DELETE", "/api/v1/auth/account", Reply::empty());
    delete(&f, cx, "right");
    wait(cx, "signed out", |cx| {
        matches!(f.session.read(cx).phase, Phase::SignIn { .. })
    });
}

#[gpui_kit::test]
fn log_out_asks_first(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    open_settings(&f, cx);
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("log-out-button", cx);
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    wait(cx, "signed out", |cx| {
        matches!(f.session.read(cx).phase, Phase::SignIn { .. })
    });
}

#[gpui_kit::test]
fn about_shows_both_versions_the_people_and_the_release_notes(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    open_settings(&f, cx);
    cx.update_window(f.window, |_, window, cx| {
        window.click("settings-section-about", cx);
    })
    .unwrap();
    shows(&f, cx, "about-server-notes");
    assert_eq!(
        label(&f, cx, "about-server-version").as_deref(),
        Some("Server: 9.8.7")
    );
    assert_eq!(
        label(&f, cx, "about-app-version"),
        Some(format!("App: {}", env!("CARGO_PKG_VERSION")))
    );
    // The server signed in to, by its origin, as the web's About shows it.
    let origin = f.server.address().origin();
    assert_eq!(
        label(&f, cx, "about-server"),
        Some(format!("IRCord server: {origin}"))
    );
    for id in [
        "about-app-notes",
        "release-9.8.7",
        "about-collaborators",
        "collaborator-Peter Petermann",
        "about-report",
    ] {
        shows(&f, cx, id);
    }
}

#[gpui_kit::test]
fn settings_show_a_preview_and_log_out_and_escape_leaves(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    open_settings(&f, cx);
    // Log out at the foot of the section list, asking first.
    shows(&f, cx, "settings-log-out");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-section-appearance", cx);
    })
    .unwrap();
    // Appearance opens with the sample messages and the theme cards.
    shows(&f, cx, "settings-preview");
    shows(&f, cx, "appearance-schemes");
    assert_eq!(
        label(&f, cx, "settings-preview").as_deref(),
        Some("Preview")
    );
    // Escape goes back to the conversation it was opened from.
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(route(&f, cx), Some(Route::Conversation("c-general".into())));
}

#[gpui_kit::test]
fn log_out_in_the_section_list_asks_first(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    open_settings(&f, cx);
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-log-out", cx);
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    wait(cx, "signed out", |cx| {
        matches!(f.session.read(cx).phase, Phase::SignIn { .. })
    });
}

/// The server's passkeys for the Account page: a list the routes change.
fn serve_passkeys(
    f: &Fixture,
    on: bool,
) -> std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>> {
    use std::sync::{Arc, Mutex};
    f.server.route(
        "GET",
        "/api/v1/auth/registration",
        200,
        json!({"registrationEnabled": true, "passkeys": on}),
    );
    let list = Arc::new(Mutex::new(vec![
        json!({"id": "pk1", "name": "Laptop", "createdAt": "2026-11-01T10:00:00Z",
            "lastUsedAt": "2026-11-20T10:00:00Z", "synced": true, "encryption": false}),
        json!({"id": "pk2", "name": "YubiKey", "createdAt": "2026-11-02T10:00:00Z",
            "synced": false, "encryption": false}),
    ]));
    let read = list.clone();
    f.server.route_fn("GET", "/api/v1/auth/passkeys", move |_| {
        Reply::json(200, json!({"passkeys": *read.lock().unwrap()}))
    });
    let renamed = list.clone();
    f.server
        .route_fn("PATCH", "/api/v1/auth/passkeys/*", move |r| {
            let id = r.path.rsplit('/').next().unwrap_or_default().to_string();
            let mut list = renamed.lock().unwrap();
            match list.iter_mut().find(|p| p["id"] == id.as_str()) {
                Some(p) => {
                    p["name"] = r.json()["name"].clone();
                    Reply::json(200, p.clone())
                }
                None => Reply::problem(404, "not found"),
            }
        });
    let removed = list.clone();
    f.server
        .route_fn("DELETE", "/api/v1/auth/passkeys/*", move |r| {
            let id = r.path.rsplit('/').next().unwrap_or_default().to_string();
            removed.lock().unwrap().retain(|p| p["id"] != id.as_str());
            Reply::empty()
        });
    list
}

/// Whether a dialog is open.
fn asks(f: &Fixture, cx: &mut TestAppContext) -> bool {
    present(f, cx, "dialog")
}

fn present(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
    .unwrap()
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    shows(f, cx, id);
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn passkeys_are_listed_renamed_removed_and_added_in_the_browser(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    let list = serve_passkeys(&f, true);
    open_settings(&f, cx);
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("passkeys"), cx));
    shows(&f, cx, "passkey-list");
    shows_label(&f, cx, "passkey-pk1", "Laptop");
    assert_eq!(
        label(&f, cx, "passkey-pk1-details").as_deref(),
        Some("Added 1 November 2026 · last used 20 November 2026 · syncs between devices")
    );
    assert_eq!(
        label(&f, cx, "passkey-pk2-details").as_deref(),
        Some("Added 2 November 2026 · not used yet")
    );
    // Between the password and the session rows, as on the web.
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        let y = |id: &'static str| window.find(id).bounds().origin.y;
        assert!(y("setting-password") < y("setting-passkeys"));
        assert!(y("setting-passkeys") < y("setting-log-out"));
        let problems = crate::audit::audit("account with passkeys", window, cx);
        assert!(problems.is_empty(), "{problems:#?}");
    })
    .unwrap();

    // Rename: the name is trimmed before it is sent.
    click(&f, cx, "rename-passkey-pk1");
    cx.update_window(f.window, |_, window, cx| {
        window.click("prompt-input", cx);
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
        window.input("  Work laptop ", cx);
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    let sent = f
        .server
        .wait_for("PATCH", "/api/v1/auth/passkeys/pk1", WAIT);
    assert_eq!(sent.json(), json!({"name": "Work laptop"}));
    shows_label(
        &f,
        cx,
        "passkeys-notice",
        "Passkey renamed to “Work laptop”.",
    );
    shows_label(&f, cx, "passkey-pk1", "Work laptop");

    // Remove one, after asking (the warning's words are a unit test of
    // `passkey_remove_body`).
    assert!(!present(&f, cx, "passkeys-add-second"));
    click(&f, cx, "remove-passkey-pk2");
    assert!(asks(&f, cx));
    click(&f, cx, "ok");
    f.server
        .wait_for("DELETE", "/api/v1/auth/passkeys/pk2", WAIT);
    shows_label(&f, cx, "passkeys-notice", "Passkey “YubiKey” removed.");
    let window = f.window;
    wait(cx, "the list without it", move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("passkey-pk2").is_none()
            })
            .unwrap_or(false)
    });
    // One left: the web's hint to add a second.
    shows(&f, cx, "passkeys-add-second");
    click(&f, cx, "remove-passkey-pk1");
    assert!(asks(&f, cx));
    click(&f, cx, "ok");
    f.server
        .wait_for("DELETE", "/api/v1/auth/passkeys/pk1", WAIT);
    shows_label(&f, cx, "passkeys-status", "No passkeys yet.");

    // Adding happens in the web client: the browser opens its Add a
    // passkey, and the list is read again when the window is active again.
    click(&f, cx, "add-passkey");
    let opened = cx.opened_url().expect("the browser opened");
    assert_eq!(
        opened,
        f.server
            .address()
            .join("/?settings=add-passkey")
            .to_string()
    );
    shows(&f, cx, "passkeys-notice");
    assert!(
        label(&f, cx, "passkeys-notice")
            .unwrap()
            .contains("Settings → Account → Passkeys")
    );
    // The app goes to the background while the browser is in front.
    cx.update_window(f.window, |_, window, _| window.activate_window())
        .unwrap();
    gpui_kit::VisualTestContext::from_window(f.window, cx).deactivate_window();
    cx.run_until_parked();
    // Going to the background reads nothing.
    let before = f.server.requests_to("GET", "/api/v1/auth/passkeys").len();
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(
        f.server.requests_to("GET", "/api/v1/auth/passkeys").len(),
        before
    );
    list.lock().unwrap().push(
        json!({"id": "pk3", "name": "Phone", "createdAt": "2026-11-30T10:00:00Z",
            "synced": true, "encryption": false}),
    );
    let reads = f.server.requests_to("GET", "/api/v1/auth/passkeys").len();
    cx.update_window(f.window, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    f.server
        .wait_for_nth("GET", "/api/v1/auth/passkeys", reads + 1, WAIT);
    shows_label(&f, cx, "passkey-pk3", "Phone");
}

#[gpui_kit::test]
fn passkeys_say_when_the_server_has_them_off(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    serve_passkeys(&f, false);
    open_settings(&f, cx);
    shows_label(
        &f,
        cx,
        "passkeys-status",
        "This server has passkeys turned off.",
    );
    assert!(
        f.server
            .requests_to("GET", "/api/v1/auth/passkeys")
            .is_empty()
    );
    cx.update_window(f.window, |_, window, _| {
        assert!(window.try_find("add-passkey").is_none());
    })
    .unwrap();
}

fn disabled(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).disabled() == Some(true)
    })
    .unwrap()
}

#[gpui_kit::test]
fn passkeys_retry_a_failed_policy_keep_a_shown_list_and_wait_while_busy(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    let list = serve_passkeys(&f, true);
    // The policy cannot be read: the group says why and offers Try again.
    f.server.route_reply(
        "GET",
        "/api/v1/auth/registration",
        Reply::problem(503, "Try later."),
    );
    open_settings(&f, cx);
    shows(&f, cx, "passkeys-retry");
    assert!(
        label(&f, cx, "passkeys-status")
            .unwrap()
            .starts_with("Couldn’t load your passkeys")
    );
    f.server.route(
        "GET",
        "/api/v1/auth/registration",
        200,
        json!({"registrationEnabled": true, "passkeys": true}),
    );
    click(&f, cx, "passkeys-retry");
    shows_label(&f, cx, "passkey-pk1", "Laptop");

    // A failed read again keeps the list shown.
    f.server.route_reply(
        "GET",
        "/api/v1/auth/passkeys",
        Reply::problem(503, "Try later."),
    );
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("passkeys"), cx));
    let reads = f.server.requests_to("GET", "/api/v1/auth/passkeys").len();
    cx.update_window(f.window, |_, window, _| window.activate_window())
        .unwrap();
    gpui_kit::VisualTestContext::from_window(f.window, cx).deactivate_window();
    cx.update_window(f.window, |_, window, _| window.activate_window())
        .unwrap();
    f.server
        .wait_for_nth("GET", "/api/v1/auth/passkeys", reads + 1, WAIT);
    cx.run_until_parked();
    assert!(present(&f, cx, "passkey-pk1"));
    assert!(!present(&f, cx, "passkeys-retry"));

    // While a rename is on its way, nothing else can change.
    let (release, held) = crate::fixture::held_reply(|| {
        Reply::json(
            200,
            json!({"id": "pk1", "name": "Work", "createdAt": "2026-11-01T10:00:00Z"}),
        )
    });
    f.server
        .route_fn("PATCH", "/api/v1/auth/passkeys/pk1", held);
    click(&f, cx, "rename-passkey-pk1");
    cx.update_window(f.window, |_, window, cx| {
        window.click("prompt-input", cx);
        window.input("Work", cx);
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    f.server
        .wait_for("PATCH", "/api/v1/auth/passkeys/pk1", WAIT);
    for id in ["add-passkey", "rename-passkey-pk2", "remove-passkey-pk2"] {
        assert!(disabled(&f, cx, id), "{id} while busy");
    }
    drop(release);
    shows(&f, cx, "passkeys-notice");
    assert!(!disabled(&f, cx, "add-passkey"));

    // At the server's limit, Add a passkey is off.
    f.server.route_fn("GET", "/api/v1/auth/passkeys", {
        let list = list.clone();
        move |_| Reply::json(200, json!({"passkeys": *list.lock().unwrap()}))
    });
    {
        let mut list = list.lock().unwrap();
        while list.len() < ircord_client::api::auth::MAX_PASSKEYS {
            let n = list.len();
            list.push(
                json!({"id": format!("pk-more-{n}"), "name": format!("Key {n}"),
                "createdAt": "2026-11-03T10:00:00Z", "synced": false, "encryption": false}),
            );
        }
    }
    // A rename reads the list again.
    f.server.route(
        "PATCH",
        "/api/v1/auth/passkeys/pk2",
        200,
        json!({"id": "pk2", "name": "Spare", "createdAt": "2026-11-02T10:00:00Z"}),
    );
    click(&f, cx, "rename-passkey-pk2");
    cx.update_window(f.window, |_, window, cx| {
        window.click("prompt-input", cx);
        window.input("Spare", cx);
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    shows(&f, cx, "passkey-pk-more-19");
    assert!(disabled(&f, cx, "add-passkey"));
}

// ---- A passkey in place of the password ----

const HANDOFFS: &str = "/api/v1/auth/passkeys/confirmation-handoffs";
const COLLECT: &str = "/api/v1/auth/passkeys/confirmation-handoffs/h1/collect";

/// Whether the browser has come back, after which the server gives out the
/// confirmation, as the real one does once the page has confirmed.
type CameBack = std::sync::Arc<std::sync::atomic::AtomicBool>;

/// The server hands out hand-off `h1`, whose collect gives `confirmation`
/// once the browser has come back, and "not yet" before. Were it given out
/// sooner, the app's own collect (every two seconds) could take it, stop
/// waiting and close the loopback port before the browser got there.
fn serve_confirmation(f: &Fixture, confirmation: &str) -> CameBack {
    use std::sync::atomic::Ordering;
    f.server.route(
        "POST",
        HANDOFFS,
        201,
        json!({"id": "h1", "expiresAt": "2026-11-30T10:05:00Z"}),
    );
    let came_back = CameBack::default();
    let confirmed = came_back.clone();
    let confirmation = confirmation.to_string();
    f.server.route_fn("POST", COLLECT, move |_| {
        if confirmed.load(Ordering::SeqCst) {
            Reply::json(
                200,
                json!({"confirmation": confirmation, "expiresAt": "2026-11-30T10:05:00Z"}),
            )
        } else {
            Reply::problem(409, "not yet")
        }
    });
    came_back
}

/// The page the app opened in the browser at `path`, once it is not `before`.
fn opened_page(cx: &mut TestAppContext, path: &str, before: Option<&url::Url>) -> url::Url {
    let mut opened = None;
    for _ in 0..400 {
        cx.run_until_parked();
        opened = cx
            .opened_url()
            .filter(|u| u.contains(path) && before.is_none_or(|b| b.as_str() != u));
        if opened.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    url::Url::parse(&opened.expect("the page opened")).unwrap()
}

fn query(page: &url::Url, name: &str) -> String {
    page.query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// The browser coming back to the app's loopback port; from then on the
/// server gives out the confirmation (see [`serve_confirmation`]).
fn come_back(page: &url::Url, target: &str, came_back: &CameBack) -> String {
    use std::io::{Read, Write};
    let port: u16 = query(page, "port").parse().unwrap();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    came_back.store(true, std::sync::atomic::Ordering::SeqCst);
    answer
}

/// Land on the Delete account row, as a search result does, and press it.
fn ask_delete(f: &Fixture, cx: &mut TestAppContext) {
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("delete-account"), cx));
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    click(f, cx, "delete-account-button");
}

fn type_new_password(f: &Fixture, cx: &mut TestAppContext, password: &str) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("new-password", cx);
        window.input(password, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_passkey_changes_the_password_and_deletes_the_account_through_the_browser(
    cx: &mut TestAppContext,
) {
    let f = signed_in(cx);
    serve_passkeys(&f, true);
    let password_back = serve_confirmation(&f, "c-password");
    f.server
        .route_reply("POST", "/api/v1/auth/password", Reply::empty());
    f.server
        .route_reply("DELETE", "/api/v1/auth/account", Reply::empty());
    open_settings(&f, cx);
    shows(&f, cx, "passkey-list");
    click(&f, cx, "password-use-passkey");
    shows(&f, cx, "password-passkey-hint");
    assert!(!present(&f, cx, "current-password"), "no password asked");
    assert_eq!(
        label(&f, cx, "password-use-passkey").as_deref(),
        Some("Use your current password")
    );
    type_new_password(&f, cx, "a-new-password");
    click(&f, cx, "change-password");
    let page = opened_page(cx, "/desktop/confirm?", None);
    assert_eq!(page.origin(), f.server.address().url().origin());
    assert_eq!(query(&page, "handoff"), "h1");
    assert_eq!(query(&page, "action"), "password");
    assert_eq!(
        f.server.requests_to("POST", HANDOFFS)[0].json(),
        json!({"action": "password"})
    );
    shows(&f, cx, "password-passkey-waiting");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        let problems = crate::audit::audit("waiting for a passkey", window, cx);
        assert!(problems.is_empty(), "{problems:#?}");
    })
    .unwrap();
    assert!(come_back(&page, "/callback?confirmed=1", &password_back).starts_with("HTTP/1.1 200"));
    shows(&f, cx, "password-saved");
    let sent = f
        .server
        .wait_for_nth("POST", "/api/v1/auth/password", 1, WAIT);
    assert_eq!(
        sent.json(),
        json!({"confirmation": "c-password", "password": "a-new-password"})
    );
    assert!(!present(&f, cx, "password-passkey-waiting"));
    // Done: the form asks for the password again next time.
    shows(&f, cx, "current-password");

    let delete_back = serve_confirmation(&f, "c-delete");
    ask_delete(&f, cx);
    click(&f, cx, "delete-passkey");
    assert!(!asks(&f, cx), "the dialog closes for the browser");
    let page = opened_page(cx, "/desktop/confirm?", Some(&page));
    assert_eq!(query(&page, "action"), "delete-account");
    assert_eq!(
        f.server.requests_to("POST", HANDOFFS)[1].json(),
        json!({"action": "delete-account"})
    );
    shows(&f, cx, "delete-passkey-waiting");
    come_back(&page, "/callback?confirmed=1", &delete_back);
    wait(cx, "signed out", |cx| {
        matches!(f.session.read(cx).phase, Phase::SignIn { .. })
    });
    let sent = f
        .server
        .wait_for_nth("DELETE", "/api/v1/auth/account", 1, WAIT);
    assert_eq!(sent.json(), json!({"confirmation": "c-delete"}));
}

#[gpui_kit::test]
fn a_passkey_is_offered_only_to_an_account_with_one(cx: &mut TestAppContext) {
    let f = signed_in(cx);
    let list = serve_passkeys(&f, true);
    list.lock().unwrap().clear();
    open_settings(&f, cx);
    shows_label(&f, cx, "passkeys-status", "No passkeys yet.");
    assert!(!present(&f, cx, "password-use-passkey"));
    ask_delete(&f, cx);
    assert!(asks(&f, cx));
    assert!(!present(&f, cx, "delete-passkey"));
    assert!(f.server.requests_to("POST", HANDOFFS).is_empty());
}

#[gpui_kit::test]
fn a_server_without_the_hand_off_hides_the_passkey_and_cancel_stops_waiting(
    cx: &mut TestAppContext,
) {
    let f = signed_in(cx);
    serve_passkeys(&f, true);
    f.server.route(
        "POST",
        HANDOFFS,
        201,
        json!({"id": "h1", "expiresAt": "2026-11-30T10:05:00Z"}),
    );
    f.server
        .route_reply("POST", COLLECT, Reply::problem(409, "not yet"));
    open_settings(&f, cx);
    click(&f, cx, "password-use-passkey");
    type_new_password(&f, cx, "a-new-password");
    click(&f, cx, "change-password");
    let page = opened_page(cx, "/desktop/confirm?", None);
    // One confirmation at a time: nothing else that would start one works.
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("change-password").disabled() == Some(true));
        assert!(window.find("delete-account-button").disabled() == Some(true));
    })
    .unwrap();
    click(&f, cx, "password-passkey-cancel");
    assert!(!present(&f, cx, "password-passkey-waiting"));
    assert!(!present(&f, cx, "password-error"), "a cancel says nothing");
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("change-password").disabled() != Some(true));
    })
    .unwrap();
    // The loopback listener went with the wait.
    let port: u16 = query(&page, "port").parse().unwrap();
    wait(cx, "the port closes", move |_| {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err()
    });

    // Too many confirmations waiting (or no passkey left): the server says
    // which, and the list is read again.
    let reads = f.server.requests_to("GET", "/api/v1/auth/passkeys").len();
    f.server.route_reply(
        "POST",
        HANDOFFS,
        Reply::problem(409, "too many passkey confirmations are waiting"),
    );
    click(&f, cx, "change-password");
    shows_label(
        &f,
        cx,
        "password-error",
        "Couldn’t confirm with your passkey: too many passkey confirmations are waiting",
    );
    f.server
        .wait_for_nth("GET", "/api/v1/auth/passkeys", reads + 1, WAIT);
    assert!(
        present(&f, cx, "password-passkey-hint"),
        "still with a passkey"
    );

    // A server older than the hand-off: say so, and ask for the password.
    f.server
        .route_reply("POST", HANDOFFS, Reply::problem(404, "Not Found"));
    click(&f, cx, "change-password");
    shows_label(
        &f,
        cx,
        "password-error",
        "This server can’t confirm a passkey for the app. Use your password.",
    );
    assert!(!present(&f, cx, "password-use-passkey"));
    shows(&f, cx, "current-password");
    assert!(
        f.server
            .requests_to("POST", "/api/v1/auth/password")
            .is_empty()
    );
    ask_delete(&f, cx);
    assert!(!present(&f, cx, "delete-passkey"));
}
