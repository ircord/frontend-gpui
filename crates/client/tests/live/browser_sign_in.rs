//! Live cases for signing in through the browser: the app's loopback
//! listener and code exchange against the backend's hand-off routes. The
//! browser page is played by plain HTTP with the browser's session cookie.
//!
//! Start each case with `let Some((server, irc)) = crate::support::environment() else { return };`.

use ircord_client::ServerAddress;
use ircord_client::api::{Api, ApiError};
use ircord_client::browser_sign_in::{BrowserSignIn, BrowserSignInError, ReturnPage};
use ircord_client::client::{random_id, runtime};

use crate::support::{environment, setup_account, unique, wait_for_backend};

fn return_page() -> ReturnPage {
    ReturnPage {
        title: "Return to IRCord".into(),
        body: "You can close this tab.".into(),
    }
}

fn param(page: &str, name: &str) -> String {
    url::Url::parse(page)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// What the browser page does: ask the backend for a code with the
/// browser's session, then send the browser to the app's port with it.
async fn browser_hands_over(
    address: &ServerAddress,
    browser_cookie: &str,
    page: &str,
    body: serde_json::Value,
) -> reqwest::Response {
    let mut body = body;
    body["challenge"] = param(page, "challenge").into();
    reqwest::Client::new()
        .post(address.join("/api/v1/auth/handoff"))
        .header("Origin", address.origin())
        .header("Cookie", browser_cookie)
        .json(&body)
        .send()
        .await
        .unwrap()
}

async fn come_back(page: &str, query: &str) -> u16 {
    let port = param(page, "port");
    reqwest::get(format!("http://127.0.0.1:{port}/callback?{query}"))
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn the_browser_signs_this_app_in_as_a_device_of_its_own() {
    let Some((server, irc)) = environment() else {
        return;
    };
    let rt = runtime().unwrap();
    let address = ServerAddress::parse(&server).unwrap();
    wait_for_backend(&rt, &address);
    let username = unique("gpui");
    let password = random_id();
    let channel = format!("#{}", unique("hand"));
    // The browser's session: just signed up, so it needs no further proof.
    let browser = rt.block_on(setup_account(
        &address, &username, &password, &irc, &channel,
    ));

    let handoff = rt.block_on(BrowserSignIn::start(&address)).unwrap();
    let page = handoff.page().to_string();
    let api = Api::new(address.clone());
    let app = api.clone();
    let waiting = rt.spawn(async move { handoff.finish(&app, &return_page()).await });

    let issued = rt.block_on(browser_hands_over(
        &address,
        &browser,
        &page,
        serde_json::json!({}),
    ));
    assert_eq!(issued.status(), 200);
    let code: serde_json::Value = rt.block_on(issued.json()).unwrap();
    let code = code["code"].as_str().unwrap().to_string();
    assert_eq!(rt.block_on(come_back(&page, &format!("code={code}"))), 200);

    let cookie = rt.block_on(waiting).unwrap().expect("signed in");
    assert!(cookie.starts_with("ircord_session="));
    assert_ne!(cookie, browser, "a session of its own");
    let account = rt.block_on(api.account()).unwrap().expect("signed in");
    assert_eq!(account.username, username);
    let devices = rt.block_on(api.devices()).unwrap();
    assert!(devices[0].current, "this app is a device");
    assert!(devices.len() >= 2, "beside the browser's session");

    // The code worked once: a second exchange is refused.
    let again = rt
        .block_on(api.exchange_handoff(&code, "x".repeat(43).as_str()))
        .unwrap_err();
    assert!(
        matches!(again, ApiError::Http { status: 401, .. }),
        "{again:?}"
    );
}

#[test]
fn a_code_without_this_apps_secret_signs_nobody_in() {
    let Some((server, irc)) = environment() else {
        return;
    };
    let rt = runtime().unwrap();
    let address = ServerAddress::parse(&server).unwrap();
    wait_for_backend(&rt, &address);
    let username = unique("gpui");
    let password = random_id();
    let channel = format!("#{}", unique("hand"));
    let browser = rt.block_on(setup_account(
        &address, &username, &password, &irc, &channel,
    ));

    // A code issued for another app's challenge, delivered to this one.
    let other = rt.block_on(BrowserSignIn::start(&address)).unwrap();
    let handoff = rt.block_on(BrowserSignIn::start(&address)).unwrap();
    let page = handoff.page().to_string();
    let api = Api::new(address.clone());
    let app = api.clone();
    let waiting = rt.spawn(async move { handoff.finish(&app, &return_page()).await });
    let issued = rt.block_on(browser_hands_over(
        &address,
        &browser,
        other.page(),
        serde_json::json!({"password": password}),
    ));
    assert_eq!(issued.status(), 200, "the password is proof enough");
    let code: serde_json::Value = rt.block_on(issued.json()).unwrap();
    rt.block_on(come_back(
        &page,
        &format!("code={}", code["code"].as_str().unwrap()),
    ));
    let refused = rt.block_on(waiting).unwrap().unwrap_err();
    assert!(
        matches!(
            refused,
            BrowserSignInError::Api(ApiError::Http { status: 401, .. })
        ),
        "{refused:?}"
    );
    assert_eq!(api.cookie(), None);

    // A wrong password gets no code at all.
    let wrong = rt.block_on(browser_hands_over(
        &address,
        &browser,
        &page,
        serde_json::json!({"password": "not the password"}),
    ));
    assert_eq!(wrong.status(), 403);
}
