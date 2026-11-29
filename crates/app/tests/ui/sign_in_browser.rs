//! Signing in through the system browser (passkeys): the button on the
//! sign-in screen, the page it opens, the loopback port the page comes back
//! to, and the code exchanged for this app's own session.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext};
use ircord_app::session::Phase;
use ircord_client::browser_sign_in::{PAGE, challenge};
use ircord_client::testing::{CANNED_COOKIE, CannedServer, Reply};
use serde_json::json;

use crate::fixture::{Fixture, open_with, wait};

const WAIT: Duration = crate::fixture::HANG_GUARD;

fn find<T>(
    f: &Fixture,
    cx: &mut TestAppContext,
    id: &str,
    read: impl FnOnce(&gpui_kit::test::ElementSnapshot) -> T,
) -> Option<T> {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(gpui_kit::ElementId::Name(id.to_string().into()))
            .map(|e| read(&e))
    })
    .unwrap()
}

fn shows(f: &Fixture, cx: &mut TestAppContext, id: &str) {
    let deadline = Instant::now() + WAIT;
    while find(f, cx, id, |e| e.visible()) != Some(true) {
        assert!(Instant::now() < deadline, "timed out waiting for {id}");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &str) {
    shows(f, cx, id);
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(gpui_kit::ElementId::Name(id.to_string().into()), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn type_into(f: &Fixture, cx: &mut TestAppContext, id: &str, text: &str) {
    shows(f, cx, id);
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(gpui_kit::ElementId::Name(id.to_string().into()), cx);
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// A signed-out server whose registration policy says whether it has
/// passkeys, and whose hand-off exchange takes `code` with the verifier of
/// the challenge the app opened the page with.
fn serve(server: &CannedServer, passkeys: bool) {
    server.route_fn("GET", "/api/v1/auth/session", |r| {
        if r.header("cookie") == Some(CANNED_COOKIE) {
            Reply::json(
                200,
                json!({"account": {"id": "a1", "username": "me", "createdAt": "2026-11-21T10:00:00Z",
                    "expiresAt": "2027-11-21T10:00:00Z", "lastSeenAt": "2026-11-21T10:00:00Z"}}),
            )
        } else {
            Reply::json(200, json!({"account": null}))
        }
    });
    server.route(
        "GET",
        "/api/v1/auth/registration",
        200,
        json!({"registrationEnabled": true, "registrationKeyRequired": false, "passkeys": passkeys}),
    );
}

/// No shown control on the sign-in screen lacks a role, a name or keyboard reach.
fn audited(f: &Fixture, cx: &mut TestAppContext) {
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit("sign-in", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn choose_server(f: &Fixture, cx: &mut TestAppContext) {
    let address = f.server.address().origin();
    let session = f.session.clone();
    cx.update(|cx| session.update(cx, |s, cx| s.choose_server(&address, cx)));
    shows(f, cx, "sign-in-title");
}

/// The page the app opened in the browser.
fn opened(cx: &mut TestAppContext) -> url::Url {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(page) = cx.opened_url() {
            return url::Url::parse(&page).unwrap();
        }
        assert!(Instant::now() < deadline, "no page opened");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn param(url: &url::Url, name: &str) -> String {
    url.query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// What the browser does once the page is done: `GET` the loopback port.
fn come_back(port: u16, target: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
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
fn signs_in_through_the_browser_with_the_code_the_page_hands_back(cx: &mut TestAppContext) {
    let f = open_with(cx, false, |s| serve(s, true));
    choose_server(&f, cx);
    shows(&f, cx, "browser-sign-in");
    audited(&f, cx);
    click(&f, cx, "browser-sign-in");

    let page = opened(cx);
    assert_eq!(page.origin(), f.server.address().url().origin());
    assert_eq!(page.path(), PAGE);
    let sent = param(&page, "challenge");
    assert_eq!(sent.len(), 43);
    let port: u16 = param(&page, "port").parse().unwrap();
    shows(&f, cx, "browser-waiting");
    shows(&f, cx, "browser-reopen");
    audited(&f, cx);

    f.server.route_fn("POST", "/api/v1/auth/handoff/exchange", move |r| {
        let body = r.json();
        if body["code"] == "c1" && challenge(body["verifier"].as_str().unwrap_or("")) == sent {
            Reply::json(
                200,
                json!({"account": {"id": "a1", "username": "me", "createdAt": "", "expiresAt": "", "lastSeenAt": ""}}),
            )
            .with_header("Set-Cookie", &format!("{CANNED_COOKIE}; Path=/; HttpOnly"))
        } else {
            Reply::problem(401, "no")
        }
    });
    let answer = std::thread::spawn(move || come_back(port, "/callback?code=c1"))
        .join()
        .unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("Return to IRCord"), "{answer}");

    wait(cx, "signed in", |cx| {
        matches!(f.session.read(cx).phase, Phase::SignedIn { .. })
    });
    let stored = cx.update(|cx| {
        let s = f.session.read(cx);
        s.credentials.load(s.server().unwrap()).unwrap()
    });
    assert_eq!(stored.as_deref(), Some(CANNED_COOKIE));
}

#[gpui_kit::test]
fn cancelling_stops_waiting_and_offers_the_browser_again(cx: &mut TestAppContext) {
    let f = open_with(cx, false, |s| serve(s, true));
    choose_server(&f, cx);
    click(&f, cx, "browser-sign-in");
    let port: u16 = param(&opened(cx), "port").parse().unwrap();
    click(&f, cx, "browser-cancel");
    shows(&f, cx, "browser-sign-in");
    assert_eq!(find(&f, cx, "browser-waiting", |_| ()), None);
    // The port closes with the wait.
    let deadline = Instant::now() + WAIT;
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < deadline, "the port stayed open");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(cx.update(|cx| f.session.read(cx).error.clone()).is_none());
}

#[gpui_kit::test]
fn declining_on_the_page_shows_no_error(cx: &mut TestAppContext) {
    let f = open_with(cx, false, |s| serve(s, true));
    choose_server(&f, cx);
    click(&f, cx, "browser-sign-in");
    let port: u16 = param(&opened(cx), "port").parse().unwrap();
    let answer = std::thread::spawn(move || come_back(port, "/callback?error=cancelled"))
        .join()
        .unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    shows(&f, cx, "browser-sign-in");
    assert_eq!(find(&f, cx, "sign-in-error", |_| ()), None);
    assert!(
        f.server
            .requests_to("POST", "/api/v1/auth/handoff/exchange")
            .is_empty()
    );
}

#[gpui_kit::test]
fn a_server_without_passkeys_offers_only_the_password(cx: &mut TestAppContext) {
    let f = open_with(cx, false, |s| serve(s, false));
    choose_server(&f, cx);
    shows(&f, cx, "password");
    f.server.wait_for("GET", "/api/v1/auth/registration", WAIT);
    // Give the answer time to land: the button never shows.
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        cx.run_until_parked();
        assert_eq!(find(&f, cx, "browser-sign-in", |_| ()), None);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn signing_in_with_the_password_stops_the_browser_wait(cx: &mut TestAppContext) {
    let f = open_with(cx, false, |s| {
        serve(s, true);
        s.route_reply(
            "POST",
            "/api/v1/auth/login",
            Reply::json(
                200,
                json!({"account": {"id": "a1", "username": "me", "createdAt": "", "expiresAt": "", "lastSeenAt": ""}}),
            )
            .with_header("Set-Cookie", &format!("{CANNED_COOKIE}; Path=/; HttpOnly")),
        );
    });
    choose_server(&f, cx);
    click(&f, cx, "browser-sign-in");
    let port: u16 = param(&opened(cx), "port").parse().unwrap();
    shows(&f, cx, "browser-waiting");
    type_into(&f, cx, "username", "me");
    type_into(&f, cx, "password", "secret");
    click(&f, cx, "submit");
    // The wait ends as the password is sent, so only one sign-in runs.
    let deadline = Instant::now() + WAIT;
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < deadline, "the port stayed open");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    wait(cx, "signed in", |cx| {
        matches!(f.session.read(cx).phase, Phase::SignedIn { .. })
    });
}
