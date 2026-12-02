//! Tests for Settings → Bots: the bots you manage, from your own sign-in,
//! against the canned server. The cases are the web client's: add a bot with
//! its password, change its profile and password (with your own password or a
//! passkey confirmation), hand it over, answer offers, stop managing it and
//! delete it, and the server's refusals.

use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, ScrollDelta, TestAppContext, point, px};
use ircord_client::contract::{BotCapability, Snapshot};
use ircord_client::testing::{CannedServer, Reply};
use serde_json::{Value, json};

use crate::fixture::{Fixture, bootstrap, open_with, snapshot, wait};

const WAIT: Duration = crate::fixture::HANG_GUARD;

fn bot(id: &str, name: &str, extra: Value) -> Value {
    let mut b = json!({
        "id": id, "username": name, "createdAt": "2026-11-01T10:00:00Z", "sessions": 0,
        "networkId": "n1", "status": "connected",
        "owner": {"id": "a1", "username": "me", "source": "password",
                  "grantedAt": "2026-11-01T10:00:00Z"},
        "profile": {"id": format!("n1:{name}"), "account": name, "nick": name,
                    "displayName": "Robo the bot", "nameSource": "profile", "bio": "",
                    "color": "", "role": "bot", "status": "online"}
    });
    for (k, v) in extra.as_object().unwrap() {
        b[k] = v.clone();
    }
    b
}

/// What the server answers for one bot, `robo` (`b1`).
fn serve(server: &CannedServer) {
    let robo = bot("b1", "robo", json!({}));
    server.route("GET", "/api/v1/bots", 200, json!({"items": [robo]}));
    server.route("GET", "/api/v1/bot-offers", 200, json!({"items": []}));
    server.route(
        "GET",
        "/api/v1/bots/*/profile",
        200,
        robo["profile"].clone(),
    );
    server.route("GET", "/api/v1/bots/*/activity", 200, json!({"items": []}));
    server.route(
        "GET",
        "/api/v1/auth/registration",
        200,
        json!({"registrationEnabled": true, "passkeys": false}),
    );
    server.route(
        "GET",
        "/avatars/defaults/manifest.json",
        200,
        json!({"avatars": [{"id": "a1", "file": "a1.png"}]}),
    );
    server.route(
        "GET",
        "/api/v1/auth/session",
        200,
        json!({"account": {"id": "a1", "username": "me",
            "createdAt": "2026-01-02T10:00:00Z", "expiresAt": "2027-02-03T10:00:00Z",
            "lastSeenAt": "2026-11-20T10:00:00Z"}}),
    );
}

/// The fixture's workspace, on a server that offers bots.
fn offering() -> Snapshot {
    let mut s = snapshot();
    s.capabilities.bots = Some(BotCapability {
        can_create: true,
        max_bots: 20,
    });
    s
}

fn with_bots(cx: &mut TestAppContext, setup: impl FnOnce(&CannedServer)) -> Fixture {
    let f = open_with(cx, true, |server| {
        server.snapshot(&offering());
        serve(server);
        setup(server);
    });
    bootstrap(&f, cx);
    open_bots(&f, cx);
    f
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

fn present(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
    .unwrap()
}

fn label(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).label().map(str::to_string)
    })
    .unwrap()
}

fn disabled(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).disabled() == Some(true)
    })
    .unwrap()
}

/// Scroll the settings page until `id` is in view (it may be far down), as a
/// person would; `window.click` refuses an element that is clipped away.
fn reveal(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    shows(f, cx, id);
    // What is drawn over the page or beside it does not scroll with it.
    let on_page = !(id == "ok"
        || id == "open-settings"
        || id.starts_with("settings-")
        || id.starts_with("bots-proof-"));
    for step in 0..60 {
        // In view means all of it inside the page, so its middle can be clicked.
        let inside = cx
            .update_window(f.window, |_, window, cx| {
                window.render_frame(cx);
                let page = window.try_find("settings-content").map(|p| p.bounds());
                window.try_find(id).is_some_and(|e| {
                    let b = e.bounds();
                    e.visible()
                        && (!on_page
                            || page.is_none_or(|p| {
                                p.contains(&b.origin) && p.contains(&b.bottom_right())
                            }))
                })
            })
            .unwrap();
        if inside {
            return;
        }
        // Back to the top first, then down a little at a time.
        let dy = if step == 0 { 10_000. } else { -200. };
        cx.update_window(f.window, |_, window, cx| {
            window.scroll(
                "settings-content",
                ScrollDelta::Pixels(point(px(0.), px(dy))),
                cx,
            );
            window.render_frame(cx);
        })
        .unwrap();
    }
    panic!("{id} never came into view");
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    reveal(f, cx, id);
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Replace what `id` holds with `text`.
fn type_into(f: &Fixture, cx: &mut TestAppContext, id: &'static str, text: &str) {
    reveal(f, cx, id);
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Open Settings on the Bots section.
fn open_bots(f: &Fixture, cx: &mut TestAppContext) {
    click(f, cx, "open-settings");
    shows(f, cx, "settings-section-bots");
    click(f, cx, "settings-section-bots");
    shows(f, cx, "bots-settings");
}

/// Wait until the bots are listed and the shown one is `robo`.
fn listed(f: &Fixture, cx: &mut TestAppContext) {
    shows(f, cx, "bots-current");
    assert_eq!(label(f, cx, "bots-current").as_deref(), Some("@robo"));
}

#[gpui_kit::test]
fn lists_the_bot_and_its_profile(cx: &mut TestAppContext) {
    let f = with_bots(cx, |_| {});
    listed(&f, cx);
    // The editor shows the bot's name, not yours.
    shows(&f, cx, "profile-name-input");
    shows_label(&f, cx, "profile-shown-as", "Shown as Robo the bot · @robo");
    f.server.wait_for("GET", "/api/v1/bots/b1/profile", WAIT);
    assert!(present(&f, cx, "bots-add-submit"));
    assert!(!present(&f, cx, "bots-off"));
    assert!(disabled(&f, cx, "bots-add-submit"), "nothing typed yet");
}

#[gpui_kit::test]
fn adds_a_bot(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route("POST", "/api/v1/bots", 200, bot("b2", "maia", json!({})));
    });
    listed(&f, cx);
    type_into(&f, cx, "bots-add-username", "maia");
    type_into(&f, cx, "bots-add-password", "her-password");
    click(&f, cx, "bots-add-submit");
    let sent = f.server.wait_for("POST", "/api/v1/bots", WAIT);
    assert_eq!(
        sent.json(),
        json!({"username": "maia", "password": "her-password"})
    );
    shows(&f, cx, "bots-notice");
    assert_eq!(
        label(&f, cx, "bots-notice").as_deref(),
        Some("You now manage maia.")
    );
}

#[gpui_kit::test]
fn edits_a_bots_profile_and_not_your_own(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route_fn("PATCH", "/api/v1/bots/b1/profile", |r| {
            let mut member = bot("b1", "robo", json!({}))["profile"].clone();
            for (k, v) in r.json().as_object().unwrap() {
                member[k] = v.clone();
            }
            Reply::json(200, member)
        });
    });
    listed(&f, cx);
    type_into(&f, cx, "profile-name-input", "Robo");
    click(&f, cx, "profile-save");
    let sent = f.server.wait_for("PATCH", "/api/v1/bots/b1/profile", WAIT);
    assert_eq!(sent.json(), json!({"displayName": "Robo"}));
    assert!(
        f.server
            .requests_to("PATCH", "/api/v1/networks/n1/profile")
            .is_empty(),
        "your own profile is not touched"
    );
}

#[gpui_kit::test]
fn changes_a_bots_password_with_my_password(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route(
            "POST",
            "/api/v1/bots/b1/password",
            200,
            json!({"status": "completed", "username": "robo", "associated": true,
                   "sessionsRevoked": 0, "passkeysRemoved": 0}),
        );
    });
    listed(&f, cx);
    type_into(&f, cx, "bots-new-password", "a-new-password");
    click(&f, cx, "bots-change-password");
    shows(&f, cx, "bots-proof-password");
    type_into(&f, cx, "bots-proof-password", "mine");
    click(&f, cx, "bots-proof-confirm");
    let sent = f.server.wait_for("POST", "/api/v1/bots/b1/password", WAIT);
    assert_eq!(
        sent.json(),
        json!({"current": "mine", "password": "a-new-password"})
    );
    shows(&f, cx, "bots-notice");
    assert_eq!(
        label(&f, cx, "bots-notice").as_deref(),
        Some("The bot’s password is changed.")
    );
}

#[gpui_kit::test]
fn offers_a_bot_and_cancels_the_offer(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let offered = Arc::new(AtomicBool::new(false));
    let f = with_bots(cx, |server| {
        let listed = offered.clone();
        server.route_fn("GET", "/api/v1/bots", move |_| {
            let extra = if listed.load(Ordering::SeqCst) {
                json!({"offer": {"id": "a-bob", "username": "bob",
                                 "offeredAt": "2026-11-30T10:00:00Z",
                                 "expiresAt": "2026-12-07T10:00:00Z"}})
            } else {
                json!({})
            };
            Reply::json(200, json!({"items": [bot("b1", "robo", extra)]}))
        });
        server.route_fn("POST", "/api/v1/bots/b1/handover", move |_| {
            offered.store(true, Ordering::SeqCst);
            Reply::json(200, bot("b1", "robo", json!({})))
        });
        server.route_reply("DELETE", "/api/v1/bots/b1/handover", Reply::empty());
    });
    listed(&f, cx);
    type_into(&f, cx, "bots-handover-to", "bob");
    click(&f, cx, "bots-offer");
    shows(&f, cx, "bots-proof-password");
    type_into(&f, cx, "bots-proof-password", "mine");
    click(&f, cx, "bots-proof-confirm");
    let sent = f.server.wait_for("POST", "/api/v1/bots/b1/handover", WAIT);
    assert_eq!(sent.json(), json!({"username": "bob", "current": "mine"}));
    // The bot is listed again, now with its offer.
    shows(&f, cx, "bots-offer-pending");
    click(&f, cx, "bots-offer-cancel");
    f.server
        .wait_for("DELETE", "/api/v1/bots/b1/handover", WAIT);
}

#[gpui_kit::test]
fn a_pending_offer_can_be_cancelled(cx: &mut TestAppContext) {
    let offered = bot(
        "b1",
        "robo",
        json!({"offer": {"id": "a-bob", "username": "bob",
                         "offeredAt": "2026-11-30T10:00:00Z",
                         "expiresAt": "2026-12-07T10:00:00Z"}}),
    );
    let f = with_bots(cx, |server| {
        server.route("GET", "/api/v1/bots", 200, json!({"items": [offered]}));
        server.route_reply("DELETE", "/api/v1/bots/b1/handover", Reply::empty());
    });
    listed(&f, cx);
    shows(&f, cx, "bots-offer-pending");
    assert!(
        label(&f, cx, "bots-offer-pending")
            .unwrap()
            .starts_with("Offered to bob.")
    );
    assert!(!present(&f, cx, "bots-handover-to"));
    click(&f, cx, "bots-offer-cancel");
    f.server
        .wait_for("DELETE", "/api/v1/bots/b1/handover", WAIT);
}

#[gpui_kit::test]
fn accepts_and_declines_an_offer(cx: &mut TestAppContext) {
    let offer = |id: &str, name: &str| {
        json!({"botId": id, "username": name, "from": "zed",
               "offeredAt": "2026-11-30T10:00:00Z", "expiresAt": "2026-12-07T10:00:00Z"})
    };
    let f = with_bots(cx, |server| {
        server.route(
            "GET",
            "/api/v1/bot-offers",
            200,
            json!({"items": [offer("b2", "maia"), offer("b3", "kit")]}),
        );
        server.route(
            "POST",
            "/api/v1/bot-offers/*/accept",
            200,
            bot("b2", "maia", json!({})),
        );
        server.route_reply("DELETE", "/api/v1/bot-offers/*", Reply::empty());
    });
    shows(&f, cx, "bots-offer-0");
    assert_eq!(
        label(&f, cx, "bots-offer-0").as_deref(),
        Some("zed wants to hand maia over to you.")
    );
    click(&f, cx, "bots-offer-0-accept");
    f.server
        .wait_for("POST", "/api/v1/bot-offers/b2/accept", WAIT);
    click(&f, cx, "bots-offer-1-decline");
    f.server.wait_for("DELETE", "/api/v1/bot-offers/b3", WAIT);
}

#[gpui_kit::test]
fn stops_managing_a_bot(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route_reply("DELETE", "/api/v1/bots/b1/owner", Reply::empty());
    });
    listed(&f, cx);
    click(&f, cx, "bots-release");
    click(&f, cx, "ok");
    f.server.wait_for("DELETE", "/api/v1/bots/b1/owner", WAIT);
}

#[gpui_kit::test]
fn deletes_a_bot(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route_reply("DELETE", "/api/v1/bots/b1", Reply::empty());
    });
    listed(&f, cx);
    click(&f, cx, "bots-delete");
    shows(&f, cx, "bots-proof-password");
    type_into(&f, cx, "bots-proof-password", "mine");
    click(&f, cx, "bots-proof-confirm");
    let sent = f.server.wait_for("DELETE", "/api/v1/bots/b1", WAIT);
    assert_eq!(sent.json(), json!({"password": "mine"}));
    shows(&f, cx, "bots-notice");
    assert_eq!(
        label(&f, cx, "bots-notice").as_deref(),
        Some("robo is deleted.")
    );
}

#[gpui_kit::test]
fn the_section_passes_the_accessibility_audit(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route(
            "GET",
            "/api/v1/bots/*/activity",
            200,
            json!({"items": [{"action": "bot-link", "actor": "me", "target": "robo",
                              "outcome": "linked", "at": "2026-11-21T09:50:00Z"}]}),
        );
    });
    listed(&f, cx);
    shows(&f, cx, "profile-name-input");
    // The audit passes over what is out of view, so look at each block in turn.
    let mut problems = Vec::new();
    for block in [
        "bots-current",
        "bots-change-password",
        "bots-offer",
        "bots-activity-0",
        "bots-delete",
        "bots-add-submit",
    ] {
        reveal(&f, cx, block);
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            problems.extend(crate::audit::audit("bots", window, cx));
        })
        .unwrap();
    }
    problems.sort();
    problems.dedup();
    assert!(problems.is_empty(), "{problems:#?}");
}

// ---- A passkey in place of the password ----

const HANDOFFS: &str = "/api/v1/auth/passkeys/confirmation-handoffs";
const COLLECT: &str = "/api/v1/auth/passkeys/confirmation-handoffs/h1/collect";

/// The page the app opened in the browser at `path`.
fn opened_page(cx: &mut TestAppContext, path: &str) -> url::Url {
    let mut opened = None;
    for _ in 0..400 {
        cx.run_until_parked();
        opened = cx.opened_url().filter(|u| u.contains(path));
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

/// The browser coming back to the app's loopback port.
fn come_back(page: &url::Url, target: &str) -> String {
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
    answer
}

#[gpui_kit::test]
fn changes_a_bots_password_with_a_passkey(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route(
            "GET",
            "/api/v1/auth/registration",
            200,
            json!({"registrationEnabled": true, "passkeys": true}),
        );
        server.route(
            "GET",
            "/api/v1/auth/passkeys",
            200,
            json!({"passkeys": [{"id": "pk1", "name": "Laptop",
                "createdAt": "2026-11-01T10:00:00Z", "synced": false, "encryption": false}]}),
        );
        server.route(
            "POST",
            HANDOFFS,
            201,
            json!({"id": "h1", "expiresAt": "2026-11-30T10:05:00Z"}),
        );
        server.route(
            "POST",
            COLLECT,
            200,
            json!({"confirmation": "c-password", "expiresAt": "2026-11-30T10:05:00Z"}),
        );
        server.route(
            "POST",
            "/api/v1/bots/b1/password",
            200,
            json!({"status": "completed", "username": "robo", "associated": true,
                   "sessionsRevoked": 0, "passkeysRemoved": 0}),
        );
    });
    listed(&f, cx);
    type_into(&f, cx, "bots-new-password", "a-new-password");
    click(&f, cx, "bots-change-password");
    // The passkey is offered once the account's passkeys were read.
    shows(&f, cx, "bots-proof-passkey");
    click(&f, cx, "bots-proof-passkey");
    let page = opened_page(cx, "/desktop/confirm?");
    assert_eq!(page.origin(), f.server.address().url().origin());
    assert_eq!(query(&page, "handoff"), "h1");
    assert_eq!(query(&page, "action"), "bot-password");
    assert_eq!(
        f.server.requests_to("POST", HANDOFFS)[0].json(),
        json!({"action": "bot-password"})
    );
    shows(&f, cx, "bots-passkey-waiting");
    assert!(come_back(&page, "/callback?confirmed=1").starts_with("HTTP/1.1 200"));
    cx.run_until_parked();
    // The app collects the confirmation, then sends the change with it.
    wait(cx, "the password change", |_| {
        !f.server
            .requests_to("POST", "/api/v1/bots/b1/password")
            .is_empty()
    });
    let sent = f.server.wait_for("POST", "/api/v1/bots/b1/password", WAIT);
    assert_eq!(
        sent.json(),
        json!({"confirmation": "c-password", "password": "a-new-password"})
    );
    shows(&f, cx, "bots-notice");
}

// ---- Denied ----

#[gpui_kit::test]
fn says_when_the_server_has_no_bots(cx: &mut TestAppContext) {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    open_bots(&f, cx);
    shows(&f, cx, "bots-off");
    assert_eq!(
        label(&f, cx, "bots-off").as_deref(),
        Some("This server doesn’t let this account manage bots.")
    );
    assert!(!present(&f, cx, "bots-add-submit"));
    assert!(f.server.requests_to("GET", "/api/v1/bots").is_empty());
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        let problems = crate::audit::audit("bots", window, cx);
        assert!(problems.is_empty(), "{problems:#?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_bot_that_has_an_owner_is_refused(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route_reply(
            "POST",
            "/api/v1/bots",
            Reply::problem(
                409,
                "This bot already has an owner. Ask them to hand it over.",
            ),
        );
    });
    listed(&f, cx);
    type_into(&f, cx, "bots-add-username", "maia");
    type_into(&f, cx, "bots-add-password", "her-password");
    click(&f, cx, "bots-add-submit");
    shows(&f, cx, "bots-error");
    assert_eq!(
        label(&f, cx, "bots-error").as_deref(),
        Some("This bot already has an owner. Ask them to hand it over.")
    );
    // What was typed stays, so it can be fixed.
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("bots-add-username").value(), Some("maia"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_wrong_own_password_changes_nothing(cx: &mut TestAppContext) {
    let f = with_bots(cx, |server| {
        server.route_reply(
            "POST",
            "/api/v1/bots/b1/password",
            Reply::problem(403, "That password is not right."),
        );
    });
    listed(&f, cx);
    type_into(&f, cx, "bots-new-password", "a-new-password");
    click(&f, cx, "bots-change-password");
    type_into(&f, cx, "bots-proof-password", "wrong");
    click(&f, cx, "bots-proof-confirm");
    shows(&f, cx, "bots-error");
    assert_eq!(
        label(&f, cx, "bots-error").as_deref(),
        Some("That password is not right.")
    );
    // A refusal is not a sign-out, and the new password is still typed.
    assert!(cx.update(|cx| f.session.read(cx).client().is_some()));
    assert!(!disabled(&f, cx, "bots-change-password"));
}

#[gpui_kit::test]
fn a_short_bot_password_cannot_be_sent(cx: &mut TestAppContext) {
    let f = with_bots(cx, |_| {});
    listed(&f, cx);
    type_into(&f, cx, "bots-new-password", "short");
    shows(&f, cx, "bots-password-problem");
    assert!(disabled(&f, cx, "bots-change-password"));
    assert!(
        f.server
            .requests_to("POST", "/api/v1/bots/b1/password")
            .is_empty()
    );
}
