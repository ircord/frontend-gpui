//! Tests for package AD1: Administration, against the canned server. Each
//! section has a test; the entry shows only to server owners.

use std::time::Duration;

#[allow(unused_imports)]
use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext, ScrollDelta, TestAppContext, point, px};
use ircord_app::features::admin;
use ircord_app::route::Route;
use ircord_client::contract as c;
use ircord_client::testing::{CannedServer, Reply};
use serde_json::{Value, json};

use crate::fixture::{Fixture, bootstrap, open_with, wait};

const WAIT: Duration = crate::fixture::HANG_GUARD;

fn user(id: &str, name: &str, owner: bool, source: Option<&str>) -> Value {
    let mut u = json!({"id": id, "username": name, "owner": owner,
                       "createdAt": "2026-01-02T10:00:00Z", "lastSeenAt": "2026-11-20T10:00:00Z",
                       "sessions": 2, "networks": 1});
    if let Some(source) = source {
        u["ownerSource"] = json!(source);
    }
    u
}

/// An owner's server: every Administration route answered.
fn serve(server: &CannedServer) {
    server.route(
        "GET",
        "/api/v1/administration/access",
        200,
        json!({"owner": true}),
    );
    server.route(
        "GET",
        "/api/v1/auth/session",
        200,
        json!({"account": {"id": "a-me", "username": "me", "createdAt": "2026-01-01T00:00:00Z",
                           "expiresAt": "2027-01-01T00:00:00Z", "lastSeenAt": "2026-11-21T00:00:00Z"}}),
    );
    server.route(
        "GET",
        "/api/v1/administration/status",
        200,
        json!({
            "status": "ok", "database": "available", "version": "1.4.0", "commit": "abcdef123456",
            "goVersion": "go1.25", "startedAt": "2026-11-19T08:00:00Z",
            "uptimeSeconds": 2 * 86_400 + 3 * 3_600 + 4 * 60,
            "overview": {"accounts": 1234, "sessions": 3, "networks": 5, "ircConnections": 4,
                         "messages": 98765, "databaseBytes": 8_808_038},
            "ergo": {"server": "irc.example", "state": "ok", "checkedAt": "2026-11-21T10:00:00Z",
                     "statistics": {"version": "ergo-2.14", "channels": 12, "servers": 1,
                                    "goVersion": "go1.25", "startedAt": "2026-11-01T00:00:00Z",
                                    "uptimeSeconds": 3_600,
                                    "users": {"total": 42, "invisible": 0, "operators": 1,
                                              "peak": 50, "unknown": 0}}}
        }),
    );
    server.route(
        "GET",
        "/api/v1/administration/audit",
        200,
        json!({"items": [
            {"action": "owner-grant", "actor": "me", "target": "bob", "outcome": "granted",
             "at": "2026-11-21T09:00:00Z", "reason": "helps out"},
            {"action": "bot-mark", "actor": "me", "target": "eve", "outcome": "refused",
             "at": "2026-11-21T09:30:00Z"},
            {"action": "encryption-mode", "actor": "me", "target": "experimental",
             "outcome": "saved", "at": "2026-11-21T09:45:00Z"},
            {"action": "bot-link", "actor": "me", "target": "robo", "outcome": "linked",
             "at": "2026-11-21T09:50:00Z"},
            {"action": "bot-handover", "actor": "me", "target": "robo", "outcome": "offered",
             "at": "2026-11-21T09:51:00Z", "reason": "to: bob"},
            {"action": "bot-password", "actor": "me", "target": "robo", "outcome": "refused",
             "at": "2026-11-21T09:52:00Z"},
            {"action": "bot-assign", "actor": "me", "target": "robo", "outcome": "assigned",
             "at": "2026-11-21T09:53:00Z"},
            {"action": "bot-unlink", "actor": "me", "target": "robo", "outcome": "removed",
             "at": "2026-11-21T09:54:00Z"},
            {"action": "bot-handover", "actor": "me", "target": "robo", "outcome": "cancelled",
             "at": "2026-11-21T09:55:00Z"},
            {"action": "bot-handover", "actor": "me", "target": "robo", "outcome": "declined",
             "at": "2026-11-21T09:56:00Z"},
            {"action": "bot-handover", "actor": "bob", "target": "robo", "outcome": "accepted",
             "at": "2026-11-21T09:57:00Z"},
            {"action": "bot-password", "actor": "me", "target": "robo", "outcome": "pending",
             "at": "2026-11-21T09:58:00Z"},
            {"action": "bot-profile", "actor": "me", "target": "robo", "outcome": "saved",
             "at": "2026-11-21T09:59:00Z"},
            {"action": "bot-delete", "actor": "me", "target": "robo", "outcome": "deleted",
             "at": "2026-11-21T10:00:00Z"}
        ]}),
    );
    server.route(
        "GET",
        "/api/v1/administration/users",
        200,
        json!({"items": [user("a-me", "me", true, Some("environment")),
                         user("a-bob", "bob", true, Some("owner")),
                         user("a-eve", "eve", false, None)],
               "more": true}),
    );
}

fn open(cx: &mut TestAppContext, setup: impl FnOnce(&CannedServer)) -> Fixture {
    let f = open_with(cx, true, |server| {
        serve(server);
        setup(server);
    });
    bootstrap(&f, cx);
    f
}

fn frame(
    f: &Fixture,
    cx: &mut TestAppContext,
    run: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        run(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    reveal(f, cx, id);
    frame(f, cx, |window, cx| window.click(id, cx));
}

/// Wait for `id`, then scroll the section until it is in view.
fn reveal(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    let window = f.window;
    wait(cx, id, move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(id).is_some()
            })
            .unwrap_or(false)
    });
    // Scroll the section until the element sits inside it.
    for _ in 0..10 {
        let mut by = 0.0;
        frame(f, cx, |window, _| {
            let (Some(e), Some(pane)) = (window.try_find(id), window.try_find("admin-content"))
            else {
                return;
            };
            let (e, pane) = (e.bounds(), pane.bounds());
            if e.top() < pane.top() || e.bottom() > pane.bottom() {
                by = f32::from(pane.center().y - e.center().y);
            }
        });
        if by == 0.0 {
            return;
        }
        frame(f, cx, |window, cx| {
            window.scroll(
                "admin-content",
                ScrollDelta::Pixels(point(px(0.), px(by))),
                cx,
            )
        });
    }
}

fn type_into(f: &Fixture, cx: &mut TestAppContext, id: &'static str, text: &str) {
    click(f, cx, id);
    frame(f, cx, |window, cx| {
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    });
}

/// Wait until the window shows `id`.
fn shows(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    let window = f.window;
    wait(cx, id, move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(id).is_some_and(|e| e.visible())
            })
            .unwrap_or(false)
    });
}

/// Wait until `id` reads `want`.
fn reads(f: &Fixture, cx: &mut TestAppContext, id: &'static str, want: &str) {
    let window = f.window;
    let want = want.to_string();
    wait(cx, &format!("{id} reading {want:?}"), move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(id)
                    .is_some_and(|e| e.label() == Some(want.as_str()))
            })
            .unwrap_or(false)
    });
}

/// Wait, running the app, for a request to `method path` (one sent after
/// a pause in typing).
fn asked(f: &Fixture, cx: &mut TestAppContext, method: &'static str, path: &'static str) {
    wait(cx, path, |_| !f.server.requests_to(method, path).is_empty());
}

fn gone(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    let mut gone = false;
    frame(f, cx, |window, _| gone = window.try_find(id).is_none());
    gone
}

fn page(f: &Fixture, cx: &mut TestAppContext) {
    click(f, cx, "sidebar-administration");
    assert_eq!(
        cx.update(|cx| f.session.read(cx).route()),
        Some(Route::Page(admin::PAGE.into()))
    );
}

#[gpui_kit::test]
fn the_entry_is_hidden_from_people_who_are_not_owners(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/access",
            200,
            json!({"owner": false}),
        );
    });
    // The question is asked from the UI once the workspace is live, so run
    // it while waiting rather than blocking on the server.
    wait(cx, "the ownership question", |_| {
        !f.server
            .requests_to("GET", "/api/v1/administration/access")
            .is_empty()
    });
    assert!(gone(&f, cx, "sidebar-administration"));
    click(&f, cx, "self-menu");
    frame(&f, cx, |window, _| {
        assert!(window.try_find_by_label("Administration").is_none());
    });
    // Reached anyway (an old key), the page says why it shows nothing.
    let session = f.session.clone();
    cx.update(|cx| admin::open(&session, cx));
    shows(&f, cx, "admin-not-owner");
}

#[gpui_kit::test]
fn the_overview_shows_the_backend_ircord_and_the_irc_server(cx: &mut TestAppContext) {
    let f = open(cx, |_| {});
    page(&f, cx);
    reads(&f, cx, "admin-health", "Health: Healthy");
    reads(&f, cx, "admin-version", "Version: 1.4.0 (abcdef1)");
    reads(&f, cx, "admin-uptime", "Up for: 2 days 3 hours 4 minutes");
    reads(&f, cx, "admin-overview-accounts", "Active accounts: 1,234");
    reads(&f, cx, "admin-overview-size", "Database size: 8.4 MB");
    reads(&f, cx, "admin-irc-users", "Users online: 42");
    reads(&f, cx, "admin-irc-uptime", "Up for: 1 hour 0 minutes");
    reads(&f, cx, "admin-audit-0", "me bob made an owner — helps out");
    reads(
        &f,
        cx,
        "admin-audit-1",
        "me tried: eve marked as a bot (refused)",
    );
    reads(
        &f,
        cx,
        "admin-audit-2",
        "me: encrypted direct messages set to Experimental",
    );
    // What happens to a bot's owner reads as it does for the other actions.
    reads(&f, cx, "admin-audit-3", "me robo linked to an owner");
    reads(
        &f,
        cx,
        "admin-audit-4",
        "me robo offered to a new owner — to: bob",
    );
    reads(
        &f,
        cx,
        "admin-audit-5",
        "me tried: robo bot password changed (refused)",
    );
    reads(&f, cx, "admin-audit-6", "me robo owner assigned");
    reads(&f, cx, "admin-audit-7", "me robo owner removed");
    reads(&f, cx, "admin-audit-8", "me robo offer cancelled");
    reads(&f, cx, "admin-audit-9", "me robo offer declined");
    // The new owner's act, not the old one's.
    reads(&f, cx, "admin-audit-10", "bob robo took the bot over");
    reads(
        &f,
        cx,
        "admin-audit-11",
        "me robo bot password change started",
    );
    reads(&f, cx, "admin-audit-12", "me robo bot profile changed");
    reads(&f, cx, "admin-audit-13", "me robo bot deleted");

    // Refresh reads both again.
    let before = f
        .server
        .requests_to("GET", "/api/v1/administration/status")
        .len();
    click(&f, cx, "admin-status-refresh");
    wait(cx, "the status read again", |_| {
        f.server
            .requests_to("GET", "/api/v1/administration/status")
            .len()
            > before
    });

    // Without an IRC server the section says so.
    f.server.route(
        "GET",
        "/api/v1/administration/status",
        200,
        json!({"status": "degraded", "database": "unavailable", "version": "1.4.0", "commit": "",
               "goVersion": "go1.25", "startedAt": "2026-11-21T08:00:00Z", "uptimeSeconds": 60}),
    );
    click(&f, cx, "admin-status-refresh");
    reads(&f, cx, "admin-health", "Health: Degraded");
    reads(&f, cx, "admin-database-state", "Database: Unavailable");
}

#[gpui_kit::test]
fn the_database_section_compares_two_samples(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/database",
            200,
            json!({"available": true, "engine": "sqlite", "version": "3.50.1",
                   "journalMode": "wal", "synchronous": "normal", "foreignKeys": true,
                   "busyTimeoutMs": 5000, "autoCheckpointPages": 1000,
                   "allocatedBytes": 125_829_120, "reusableBytes": 1024, "fileBytes": 125_829_120,
                   "walBytes": null, "startedAt": "2026-11-21T08:00:00Z",
                   "sampledAt": "2026-11-21T10:00:00Z",
                   "pool": {"inUse": 1, "idle": 2, "open": 3, "maxOpen": 0,
                            "waitCount": 10, "waitTotalMs": 100.0}}),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-database");
    reads(&f, cx, "admin-db-pool-limit", "Connection limit: No limit");
    reads(
        &f,
        cx,
        "admin-db-pool-recent-waits",
        "Recent waits per minute: Not measured",
    );
    reads(
        &f,
        cx,
        "admin-db-storage-allocated",
        "Allocated pages: 120 MB",
    );
    reads(
        &f,
        cx,
        "admin-db-storage-wal",
        "Write-ahead log file: Not measured",
    );
    reads(&f, cx, "admin-db-config-engine", "Engine: SQLite 3.50.1");
    reads(&f, cx, "admin-db-config-journal", "Journal mode: WAL");
    reads(
        &f,
        cx,
        "admin-db-config-checkpoint",
        "Automatic checkpoint threshold: 1,000 pages",
    );

    // A second sample thirty seconds later gives the recent waits.
    f.server.route(
        "GET",
        "/api/v1/administration/database",
        200,
        json!({"available": true, "engine": "sqlite", "startedAt": "2026-11-21T08:00:00Z",
               "sampledAt": "2026-11-21T10:00:30Z",
               "pool": {"inUse": 0, "idle": 3, "open": 3, "maxOpen": 8,
                        "waitCount": 13, "waitTotalMs": 160.0}}),
    );
    click(&f, cx, "admin-db-refresh");
    reads(
        &f,
        cx,
        "admin-db-pool-recent-waits",
        "Recent waits per minute: 6",
    );
    reads(
        &f,
        cx,
        "admin-db-pool-recent-wait-time",
        "Wait time since last sample: 60 ms",
    );
    reads(&f, cx, "admin-db-pool-limit", "Connection limit: 8");
    click(&f, cx, "admin-db-live");
}

#[gpui_kit::test]
fn owners_are_added_and_removed_with_a_reason(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/identities",
            200,
            json!({"items": [
                {"nickname": "Ghost", "eligible": false, "note": "No IRCord account uses this nickname"},
                {"nickname": "Evie", "account": "eve", "eligible": true,
                 "user": user("a-eve", "eve", false, None)}
            ]}),
        );
        server.route(
            "POST",
            "/api/v1/administration/owners",
            200,
            user("a-eve", "eve", true, Some("owner")),
        );
        server.route(
            "DELETE",
            "/api/v1/administration/owners/*",
            200,
            user("a-bob", "bob", false, None),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-users");
    // Owners first, you marked, the configured owner locked.
    reads(
        &f,
        cx,
        "admin-user-0",
        "me · Owner (you). Joined 2 January 2026 · last seen 20 November 2026 · 2 sessions · 1 network",
    );
    assert!(gone(&f, cx, "admin-user-0-revoke"));
    shows(&f, cx, "admin-user-1-revoke");
    shows(&f, cx, "admin-users-more");

    // Find eve by her nickname; the ineligible match says why.
    type_into(&f, cx, "admin-add-owner-input", "evie");
    asked(&f, cx, "GET", "/api/v1/administration/identities");
    reads(
        &f,
        cx,
        "admin-add-owner-match-0",
        "Ghost, No IRCord account uses this nickname",
    );
    reads(&f, cx, "admin-add-owner-match-1", "Evie → eve");
    click(&f, cx, "admin-add-owner-match-1");
    type_into(&f, cx, "prompt-input", "runs events");
    click(&f, cx, "ok");
    let grant = f
        .server
        .wait_for("POST", "/api/v1/administration/owners", WAIT);
    assert_eq!(
        grant.json(),
        json!({"account": "a-eve", "reason": "runs events"})
    );
    reads(&f, cx, "admin-users-notice", "eve is now an owner.");
    shows(&f, cx, "admin-user-2-revoke");

    // Remove bob, without a reason.
    click(&f, cx, "admin-user-1-revoke");
    shows(&f, cx, "prompt-input");
    click(&f, cx, "ok");
    let revoke = f
        .server
        .wait_for("DELETE", "/api/v1/administration/owners/*", WAIT);
    assert_eq!(revoke.path, "/api/v1/administration/owners/a-bob");
    assert_eq!(revoke.query_param("reason"), None);
    reads(&f, cx, "admin-users-notice", "bob is no longer an owner.");

    // The filter reads the list again, from the start.
    type_into(&f, cx, "admin-users-filter", "bo");
    wait(cx, "the filtered list", |_| {
        f.server
            .requests_to("GET", "/api/v1/administration/users")
            .iter()
            .any(|r| r.query_param("query").as_deref() == Some("bo"))
    });
}

fn bot(id: &str, name: &str, owner: &str, extra: Value) -> Value {
    let mut b = json!({"id": id, "username": name, "createdAt": "2026-11-01T10:00:00Z",
                       "sessions": 0,
                       "owner": {"id": format!("a-{owner}"), "username": owner,
                                 "source": "password", "grantedAt": "2026-11-01T10:00:00Z"}});
    for (k, v) in extra.as_object().unwrap() {
        b[k] = v.clone();
    }
    b
}

#[gpui_kit::test]
fn bots_are_listed_and_an_owner_is_assigned_changed_and_removed(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/bots",
            200,
            json!({"items": [
                bot("b1", "robo", "bob", json!({
                    "offer": {"id": "a-eve", "username": "eve",
                              "offeredAt": "2026-11-30T10:00:00Z",
                              "expiresAt": "2026-12-07T10:00:00Z"}})),
                bot("b2", "maia", "zed", json!({
                    "owner": {"id": "a-zed", "username": "zed", "source": "admin",
                              "grantedBy": "me", "grantedAt": "2026-11-02T10:00:00Z"}}))
            ]}),
        );
        server.route(
            "POST",
            "/api/v1/administration/bots",
            200,
            bot("b3", "kit", "bob", json!({})),
        );
        server.route_reply(
            "DELETE",
            "/api/v1/administration/bots/*/owner",
            Reply::empty(),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-bots");
    reads(
        &f,
        cx,
        "admin-bot-0",
        "robo. Managed by bob · added with the password · Offered to eve",
    );
    reads(
        &f,
        cx,
        "admin-bot-1",
        "maia. Managed by zed · assigned by me",
    );

    // Assign an owner from the form, with a reason.
    type_into(&f, cx, "admin-bots-bot", "robo");
    type_into(&f, cx, "admin-bots-owner", "bob");
    type_into(&f, cx, "admin-bots-reason", "asked");
    click(&f, cx, "admin-bots-assign");
    let sent = f
        .server
        .wait_for("POST", "/api/v1/administration/bots", WAIT);
    assert_eq!(
        sent.json(),
        json!({"bot": "robo", "owner": "bob", "reason": "asked"})
    );
    reads(&f, cx, "admin-bots-notice", "bob now manages robo.");

    // Change an owner: the prompt asks for the new one.
    click(&f, cx, "admin-bot-0-change");
    type_into(&f, cx, "prompt-input", "eve");
    click(&f, cx, "ok");
    let sent = f
        .server
        .wait_for_nth("POST", "/api/v1/administration/bots", 2, WAIT);
    assert_eq!(sent.json(), json!({"bot": "robo", "owner": "eve"}));

    // Remove an owner, with a reason.
    click(&f, cx, "admin-bot-0-remove");
    type_into(&f, cx, "prompt-input", "left the team");
    click(&f, cx, "ok");
    let sent = f
        .server
        .wait_for("DELETE", "/api/v1/administration/bots/*/owner", WAIT);
    assert_eq!(sent.path, "/api/v1/administration/bots/b1/owner");
    assert_eq!(sent.query_param("reason").as_deref(), Some("left the team"));
    reads(&f, cx, "admin-bots-notice", "robo has no owner now.");
}

#[gpui_kit::test]
fn an_account_in_use_is_refused(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/bots",
            200,
            json!({"items": []}),
        );
        server.route_reply(
            "POST",
            "/api/v1/administration/bots",
            Reply::problem(
                409,
                "Someone uses this account: it is signed in or has a passkey. They can add it as a bot themselves, with its password.",
            ),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-bots");
    shows(&f, cx, "admin-bots-empty");
    type_into(&f, cx, "admin-bots-bot", "alice");
    type_into(&f, cx, "admin-bots-owner", "bob");
    click(&f, cx, "admin-bots-assign");
    reads(
        &f,
        cx,
        "admin-bots-error",
        "Someone uses this account: it is signed in or has a passkey. They can add it as a bot themselves, with its password.",
    );
    // The form keeps what was typed, so it can be corrected.
    frame(&f, cx, |window, _| {
        assert_eq!(window.find("admin-bots-bot").value(), Some("alice"));
        assert_eq!(window.find("admin-bots-owner").value(), Some("bob"));
    });
}

fn guide() -> Value {
    json!({
        "defaults": [], "directory": true, "revision": 3, "saved": true,
        "updatedAt": "2026-11-20T10:00:00Z", "updatedBy": "bob",
        "guide": {"groups": [{"name": "Games"}],
                  "entries": [{"channel": "#help", "state": "everyone", "description": "Ask here"},
                              {"channel": "#chess", "group": "Games", "state": "suggested"}]},
        "requests": [{"channel": "#go", "createdAt": "2026-11-20T09:00:00Z", "requester": "eve",
                      "group": "games", "description": "Baduk", "members": 4}],
        "warnings": [{"channel": "#chess", "kind": "unregistered"}]
    })
}

#[gpui_kit::test]
fn the_channel_guide_is_edited_previewed_and_saved(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route("GET", "/api/v1/administration/channel-guide", 200, guide());
        server.route_fn("PUT", "/api/v1/administration/channel-guide", |r| {
            let mut saved = guide();
            saved["guide"] = r.json()["guide"].clone();
            saved["revision"] = json!(4);
            saved["requests"] = json!([]);
            Reply::json(200, saved)
        });
        server.route(
            "GET",
            "/api/v1/administration/channel-guide/channels",
            200,
            json!({"items": [{"name": "#rust", "users": 7, "registered": true, "topic": "Crabs"}]}),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-welcome");
    reads(
        &f,
        cx,
        "admin-guide-1-warning",
        "Nobody registered this channel, so it could disappear or be taken over.",
    );
    // The preview: for everyone first and ticked, then the group, the
    // suggested channel ticked.
    reads(&f, cx, "admin-preview-0", "#help, ticked");
    reads(&f, cx, "admin-preview-1", "#chess, ticked");

    // Change #chess to listed; the preview leaves it unticked.
    click(&f, cx, "admin-guide-1-state-listed");
    reads(&f, cx, "admin-preview-1", "#chess");

    // Add a channel found on the IRC server, and a group.
    type_into(&f, cx, "admin-guide-add-input", "ru");
    asked(
        &f,
        cx,
        "GET",
        "/api/v1/administration/channel-guide/channels",
    );
    reads(&f, cx, "admin-directory-0", "#rust, 7 members");
    click(&f, cx, "admin-directory-0");
    shows(&f, cx, "admin-guide-2");
    type_into(&f, cx, "admin-new-group", "Code");
    click(&f, cx, "admin-add-group");
    click(&f, cx, "admin-guide-2-group-2");
    click(&f, cx, "admin-guide-save");
    let saved = f
        .server
        .wait_for("PUT", "/api/v1/administration/channel-guide", WAIT);
    let body = saved.json();
    assert_eq!(body["revision"], 3);
    assert_eq!(
        body["guide"]["groups"],
        json!([{"name": "Games"}, {"name": "Code"}])
    );
    assert_eq!(body["guide"]["entries"][1]["state"], "listed");
    assert_eq!(
        body["guide"]["entries"][2],
        json!({"channel": "#rust", "group": "Code", "state": "listed"})
    );
    reads(&f, cx, "admin-guide-notice", "Channel guide saved.");
}

#[gpui_kit::test]
fn listing_requests_are_approved_or_declined(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route("GET", "/api/v1/administration/channel-guide", 200, guide());
        server.route_reply(
            "DELETE",
            "/api/v1/administration/channel-guide/requests/*",
            Reply::empty(),
        );
        server.route_reply(
            "PUT",
            "/api/v1/administration/channel-guide",
            Reply::problem(409, "the guide changed"),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-welcome");
    reads(
        &f,
        cx,
        "admin-request-0",
        &format!(
            "#go. Asked by eve on {}. Baduk",
            chrono::DateTime::parse_from_rfc3339("2026-11-20T09:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Local)
                .format("%-d %B %Y %H:%M")
        ),
    );

    // Approving adds it to the existing group and saves; another owner
    // saved meanwhile, so the guide asks to be reloaded.
    click(&f, cx, "admin-request-0-approve");
    let put = f
        .server
        .wait_for("PUT", "/api/v1/administration/channel-guide", WAIT);
    assert_eq!(
        put.json()["guide"]["entries"][2],
        json!({"channel": "#go", "group": "Games", "description": "Baduk", "state": "listed"})
    );
    reads(
        &f,
        cx,
        "admin-guide-error",
        "Another owner changed the channel guide. Reload it to see their changes, then make yours again.",
    );
    click(&f, cx, "admin-guide-reload");
    shows(&f, cx, "admin-request-0");
    assert!(gone(&f, cx, "admin-guide-error"));

    click(&f, cx, "admin-request-0-decline");
    let declined = f.server.wait_for(
        "DELETE",
        "/api/v1/administration/channel-guide/requests/*",
        WAIT,
    );
    assert_eq!(
        declined.path,
        "/api/v1/administration/channel-guide/requests/%23go"
    );
    reads(
        &f,
        cx,
        "admin-guide-notice",
        "Declined the request for #go.",
    );
    assert!(gone(&f, cx, "admin-request-0"));
}

#[gpui_kit::test]
fn emoji_management_is_limited_to_chosen_accounts(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/emoji",
            200,
            json!({"restricted": false, "managers": []}),
        );
        server.route_fn("PUT", "/api/v1/administration/emoji", |r| {
            let body = r.json();
            let managers: Vec<Value> = body["managers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| user(id.as_str().unwrap(), "eve", false, None))
                .collect();
            Reply::json(
                200,
                json!({"restricted": body["restricted"], "managers": managers}),
            )
        });
        server.route(
            "GET",
            "/api/v1/administration/identities",
            200,
            json!({"items": [{"account": "eve", "eligible": true,
                              "user": user("a-eve", "eve", false, None)}]}),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-emoji");
    reads(
        &f,
        cx,
        "admin-emoji-none",
        "No managers yet. Server owners can still manage every emoji.",
    );
    click(&f, cx, "admin-emoji-restricted");
    let put = f
        .server
        .wait_for("PUT", "/api/v1/administration/emoji", WAIT);
    assert_eq!(put.json(), json!({"restricted": true, "managers": []}));

    type_into(&f, cx, "admin-emoji-add-input", "eve");
    reads(&f, cx, "admin-emoji-add-match-0", "eve");
    frame(&f, cx, |window, cx| window.press("enter", cx));
    let put = f
        .server
        .wait_for_nth("PUT", "/api/v1/administration/emoji", 2, WAIT);
    assert_eq!(
        put.json(),
        json!({"restricted": true, "managers": ["a-eve"]})
    );
    reads(&f, cx, "admin-emoji-manager-0", "eve");

    click(&f, cx, "admin-emoji-manager-0-remove");
    let put = f
        .server
        .wait_for_nth("PUT", "/api/v1/administration/emoji", 3, WAIT);
    assert_eq!(put.json(), json!({"restricted": true, "managers": []}));
}

fn tag_list(owner: &[(&str, &str, i64)]) -> Value {
    let mut tags = vec![
        json!({"id": "news", "builtIn": true, "channels": 2}),
        json!({"id": "gallery", "builtIn": true, "channels": 0}),
    ];
    for (id, name, channels) in owner {
        tags.push(json!({"id": id, "name": name, "builtIn": false, "channels": channels}));
    }
    json!({"maxOwnerTags": 32, "tags": tags})
}

#[gpui_kit::test]
fn channel_tags_are_added_renamed_and_removed(cx: &mut TestAppContext) {
    let path = "/api/v1/administration/channel-tags";
    let f = open(cx, |server| {
        server.route("GET", path, 200, tag_list(&[("food", "Food", 3)]));
        server.route(
            "POST",
            path,
            201,
            tag_list(&[("food", "Food", 3), ("retro-games", "Retro Games", 0)]),
        );
        server.route_reply(
            "PATCH",
            "/api/v1/administration/channel-tags/*",
            Reply::problem(422, "Another owner tag already has this name."),
        );
        server.route(
            "DELETE",
            "/api/v1/administration/channel-tags/*",
            200,
            tag_list(&[("retro-games", "Retro Games", 0)]),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-tags");
    // Built-in tags by their translated names, read-only.
    reads(&f, cx, "admin-tag-news", "News (news), 2 channels");
    reads(
        &f,
        cx,
        "admin-tag-gallery",
        "Gallery (gallery), No channels",
    );
    reads(&f, cx, "admin-tag-food", "Food (food), 3 channels");
    assert!(gone(&f, cx, "admin-tag-news-rename"));
    assert!(gone(&f, cx, "admin-tag-news-remove"));

    // The name suggests the ID.
    type_into(&f, cx, "admin-tags-new-name", "Retro Games");
    click(&f, cx, "admin-tags-add");
    let post = f.server.wait_for("POST", path, WAIT);
    assert_eq!(
        post.json(),
        json!({"id": "retro-games", "name": "Retro Games"})
    );
    reads(&f, cx, "admin-tags-notice", "Added Retro Games.");
    reads(
        &f,
        cx,
        "admin-tag-retro-games",
        "Retro Games (retro-games), No channels",
    );

    // A refusal shows the backend's reason.
    type_into(&f, cx, "admin-tag-food-name", "Retro games");
    click(&f, cx, "admin-tag-food-rename");
    let patch = f
        .server
        .wait_for("PATCH", "/api/v1/administration/channel-tags/*", WAIT);
    assert_eq!(patch.path, "/api/v1/administration/channel-tags/food");
    assert_eq!(patch.json(), json!({"name": "Retro games"}));
    reads(
        &f,
        cx,
        "admin-tags-error",
        "Another owner tag already has this name.",
    );

    // Removing asks first, saying how many channels lose the tag.
    click(&f, cx, "admin-tag-food-remove");
    reads(
        &f,
        cx,
        "admin-tags-remove-confirm",
        "Remove Food? It comes off 3 channels too.",
    );
    click(&f, cx, "admin-tags-remove-yes");
    let delete = f
        .server
        .wait_for("DELETE", "/api/v1/administration/channel-tags/*", WAIT);
    assert_eq!(delete.path, "/api/v1/administration/channel-tags/food");
    reads(&f, cx, "admin-tags-notice", "Removed Food.");
    assert!(gone(&f, cx, "admin-tag-food"));
}

/// Wait until field `id` holds `want`.
fn holds(f: &Fixture, cx: &mut TestAppContext, id: &'static str, want: &str) {
    let window = f.window;
    let want = want.to_string();
    wait(cx, &format!("{id} holding {want:?}"), move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(id)
                    .is_some_and(|e| e.value() == Some(want.as_str()))
            })
            .unwrap_or(false)
    });
}

#[gpui_kit::test]
fn a_refused_tag_keeps_what_was_typed(cx: &mut TestAppContext) {
    let path = "/api/v1/administration/channel-tags";
    let f = open(cx, |server| {
        server.route("GET", path, 200, tag_list(&[]));
        server.route_reply(
            "POST",
            path,
            Reply::problem(422, "IDs that start with nsfw- are reserved."),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-tags");
    type_into(&f, cx, "admin-tags-new-name", "NSFW art");
    holds(&f, cx, "admin-tags-new-id", "nsfw-art");
    click(&f, cx, "admin-tags-add");
    reads(
        &f,
        cx,
        "admin-tags-error",
        "IDs that start with nsfw- are reserved.",
    );
    holds(&f, cx, "admin-tags-new-name", "NSFW art");
    holds(&f, cx, "admin-tags-new-id", "nsfw-art");
}

#[gpui_kit::test]
fn renaming_one_tag_keeps_focus_and_other_rows_typing(cx: &mut TestAppContext) {
    let path = "/api/v1/administration/channel-tags";
    let f = open(cx, |server| {
        server.route(
            "GET",
            path,
            200,
            tag_list(&[("food", "Food", 1), ("games", "Games", 0)]),
        );
        server.route(
            "PATCH",
            "/api/v1/administration/channel-tags/*",
            200,
            tag_list(&[("food", "Cooking", 1), ("games", "Games", 0)]),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-tags");
    // Typed in one row and not saved.
    type_into(&f, cx, "admin-tag-games-name", "Retro Games");
    // Another row renamed with Enter.
    type_into(&f, cx, "admin-tag-food-name", "Cooking");
    frame(&f, cx, |window, cx| window.press("enter", cx));
    f.server
        .wait_for("PATCH", "/api/v1/administration/channel-tags/*", WAIT);
    reads(&f, cx, "admin-tags-notice", "Renamed to Cooking.");
    reads(&f, cx, "admin-tag-food", "Cooking (food), 1 channel");
    holds(&f, cx, "admin-tag-food-name", "Cooking");
    holds(&f, cx, "admin-tag-games-name", "Retro Games");
    frame(&f, cx, |window, _| {
        assert_eq!(
            window.find("admin-tag-food-name").focused(),
            Some(true),
            "the renamed field keeps focus"
        );
    });
}

#[gpui_kit::test]
fn a_slow_read_does_not_undo_a_change(cx: &mut TestAppContext) {
    let path = "/api/v1/administration/channel-tags";
    let f = open(cx, |server| {
        server.route("GET", path, 200, tag_list(&[]));
        server.route("POST", path, 201, tag_list(&[("food", "Food", 0)]));
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-tags");
    reads(&f, cx, "admin-tag-news", "News (news), 2 channels");
    // The next read is slow and answers with the list before the add.
    f.server.route_fn("GET", path, |_| {
        std::thread::sleep(Duration::from_millis(600));
        Reply::json(200, tag_list(&[]))
    });
    click(&f, cx, "admin-tab-status");
    click(&f, cx, "admin-tab-tags");
    asked(&f, cx, "GET", "/api/v1/administration/channel-tags");
    wait(cx, "the second read", |_| {
        f.server.requests_to("GET", path).len() == 2
    });
    type_into(&f, cx, "admin-tags-new-name", "Food");
    click(&f, cx, "admin-tags-add");
    reads(&f, cx, "admin-tags-notice", "Added Food.");
    // The slow read's answer arrives after the add and is dropped.
    std::thread::sleep(Duration::from_millis(800));
    cx.run_until_parked();
    reads(&f, cx, "admin-tag-food", "Food (food), No channels");
}

#[gpui_kit::test]
fn a_refused_request_closes_administration(cx: &mut TestAppContext) {
    let f = open(cx, |_| {});
    page(&f, cx);
    reads(&f, cx, "admin-health", "Health: Healthy");
    // Ownership was taken away elsewhere: the next request is refused, the
    // client asks again and the page and its entry go.
    f.server.route_reply(
        "GET",
        "/api/v1/administration/status",
        Reply::problem(403, "only server owners can do this"),
    );
    f.server.route(
        "GET",
        "/api/v1/administration/access",
        200,
        json!({"owner": false}),
    );
    click(&f, cx, "admin-status-refresh");
    shows(&f, cx, "admin-not-owner");
    assert!(gone(&f, cx, "sidebar-administration"));
}

#[gpui_kit::test]
fn encryption_is_switched_between_off_and_experimental(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/encryption",
            200,
            json!({"mode": "off", "locked": false}),
        );
        server.route_fn("PUT", "/api/v1/administration/encryption", |r| {
            Reply::json(
                200,
                json!({"mode": r.json()["mode"], "locked": false,
                       "updatedAt": "2026-11-28T09:00:00Z", "updatedBy": "me"}),
            )
        });
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-encryption");
    shows(&f, cx, "admin-encryption-off");
    assert!(gone(&f, cx, "admin-encryption-locked"));
    reads(&f, cx, "admin-encryption-about", "What this changes");

    // The server offers encryption once it is on: the client reads a fresh
    // snapshot rather than waiting for a reconnect.
    let mut snapshot = crate::fixture::snapshot();
    snapshot.capabilities.encryption = Some(c::EncryptionCapability {
        experimental: true,
        max_payload: 3800,
        ..Default::default()
    });
    f.server.snapshot(&snapshot);
    let bootstraps = f.server.requests_to("GET", "/api/v1/bootstrap").len();
    click(&f, cx, "admin-encryption-experimental");
    let put = f
        .server
        .wait_for("PUT", "/api/v1/administration/encryption", WAIT);
    assert_eq!(put.json(), json!({"mode": "experimental"}));
    reads(
        &f,
        cx,
        "admin-encryption-notice",
        "Encrypted direct messages are on (experimental).",
    );
    wait(cx, "the encryption capability", |cx| {
        f.server.requests_to("GET", "/api/v1/bootstrap").len() > bootstraps
            && f.session
                .read(cx)
                .client()
                .is_some_and(|c| c.read().capabilities.encryption.is_some())
    });

    click(&f, cx, "admin-encryption-off");
    let put = f
        .server
        .wait_for_nth("PUT", "/api/v1/administration/encryption", 2, WAIT);
    assert_eq!(put.json(), json!({"mode": "off"}));
    reads(
        &f,
        cx,
        "admin-encryption-notice",
        "Encrypted direct messages are off.",
    );
}

#[gpui_kit::test]
fn encryption_fixed_by_the_server_is_read_only_with_its_reason(cx: &mut TestAppContext) {
    let reason = "The server's IRCORD_E2EE setting fixes this mode.";
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/encryption",
            200,
            json!({"mode": "experimental", "locked": true, "lockReason": reason}),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-encryption");
    reads(
        &f,
        cx,
        "admin-encryption-locked",
        &format!("Set by the server configuration: {reason}"),
    );
    click(&f, cx, "admin-encryption-off");
    frame(&f, cx, |_, _| {});
    assert!(
        f.server
            .requests_to("PUT", "/api/v1/administration/encryption")
            .is_empty(),
        "a locked mode is not sent"
    );
}

#[gpui_kit::test]
fn encryption_locked_after_the_page_loaded_explains_the_refusal(cx: &mut TestAppContext) {
    let f = open(cx, |server| {
        server.route(
            "GET",
            "/api/v1/administration/encryption",
            200,
            json!({"mode": "off", "locked": false}),
        );
        server.route_reply(
            "PUT",
            "/api/v1/administration/encryption",
            Reply::problem(409, "locked"),
        );
    });
    page(&f, cx);
    click(&f, cx, "admin-tab-encryption");
    shows(&f, cx, "admin-encryption-off");
    f.server.route(
        "GET",
        "/api/v1/administration/encryption",
        200,
        json!({"mode": "off", "locked": true}),
    );
    click(&f, cx, "admin-encryption-experimental");
    reads(
        &f,
        cx,
        "admin-encryption-notice",
        "The server configuration now sets this mode. Change it there.",
    );
    reads(
        &f,
        cx,
        "admin-encryption-locked",
        "Set by the server configuration: The server configuration sets this mode. Change it there.",
    );
    assert!(gone(&f, cx, "admin-encryption-error"));
}
