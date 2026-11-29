//! Signing in through the system browser, where passkeys live.
//!
//! The app makes a random secret (the verifier), listens on a loopback
//! port, and opens `{server}/desktop/sign-in?challenge=&port=` in the
//! browser, where `challenge` is the verifier's SHA-256, base64url without
//! padding. The person signs in there (with a passkey or the password) and
//! confirms; the server's web client then asks the backend for a one-time
//! code tied to the challenge and sends the browser to
//! `http://127.0.0.1:<port>/callback?code=<code>`, or `?error=cancelled`
//! when the person declines. The app trades the code and the verifier for a
//! session of its own (`POST /api/v1/auth/handoff/exchange`), which shows up
//! as its own device.
//!
//! The listener takes connections on 127.0.0.1 only and serves them side by
//! side, so a connection that sends nothing (a browser's preconnect, another
//! local program) cannot hold up the browser's return. It answers anything
//! but the browser's own navigation to `GET /callback` with 404 and keeps
//! waiting: the `Host` must be this port on 127.0.0.1 (no DNS rebinding),
//! and a request the browser marks as fetched for something other than a
//! document (an `<img>` on some page guessing the port) does not count. It
//! gives up after [`WAIT`]. Only the app knows the verifier, so a code that
//! reached the port from anywhere else is useless without it.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::ServerAddress;
use crate::api::{Api, ApiError};

/// Where the browser page lives on the server.
pub const PAGE: &str = "/desktop/sign-in";
/// Where the page sends the browser back to, on the loopback port.
pub const CALLBACK: &str = "/callback";
/// How long the app waits for the browser.
pub const WAIT: Duration = Duration::from_secs(5 * 60);
/// How long one connection may take to send its request.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// The most of a request the listener reads.
const MAX_REQUEST: usize = 8 * 1024;

/// Why a browser sign-in ended without a session.
#[derive(Debug, Clone, thiserror::Error)]
pub enum BrowserSignInError {
    /// The person declined on the page: nothing to show.
    #[error("The sign-in was cancelled.")]
    Cancelled,
    #[error("The browser did not finish signing in. Try again.")]
    TimedOut,
    #[error("Could not wait for the browser: {0}")]
    Listen(String),
    /// Signed in, but the session could not be kept in the credential store.
    #[error("{0}")]
    Store(String),
    #[error(transparent)]
    Api(#[from] ApiError),
}

/// The text of the page the browser shows once it has handed over, given
/// by the app so it can be translated. Plain text; it is escaped here.
#[derive(Debug, Clone)]
pub struct ReturnPage {
    pub title: String,
    pub body: String,
}

/// A browser sign-in waiting for the browser to come back.
pub struct BrowserSignIn {
    listener: TcpListener,
    verifier: String,
    page: url::Url,
}

impl BrowserSignIn {
    /// Make the secret and start listening. Runs on the tokio runtime.
    pub async fn start(server: &ServerAddress) -> Result<Self, BrowserSignInError> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .await
            .map_err(|e| BrowserSignInError::Listen(e.to_string()))?;
        let port = listener
            .local_addr()
            .map_err(|e| BrowserSignInError::Listen(e.to_string()))?
            .port();
        let verifier = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
        let mut page = server.join(PAGE);
        page.query_pairs_mut()
            .append_pair("challenge", &challenge(&verifier))
            .append_pair("port", &port.to_string());
        Ok(Self {
            listener,
            verifier,
            page,
        })
    }

    /// The page to open in the browser.
    pub fn page(&self) -> &str {
        self.page.as_str()
    }

    /// The loopback port the browser comes back to.
    pub fn port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    /// Wait for the browser, then trade its code for this app's session.
    /// Returns the cookie pair (also set on `api`), to store as a password
    /// sign-in's is.
    pub async fn finish(self, api: &Api, done: &ReturnPage) -> Result<String, BrowserSignInError> {
        self.finish_within(WAIT, api, done).await
    }

    /// [`finish`](Self::finish), giving up after `wait`.
    pub async fn finish_within(
        self,
        wait: Duration,
        api: &Api,
        done: &ReturnPage,
    ) -> Result<String, BrowserSignInError> {
        let answer = tokio::time::timeout(wait, self.callback(done))
            .await
            .map_err(|_| BrowserSignInError::TimedOut)??;
        match answer {
            Callback::Code(code) => Ok(api.exchange_handoff(&code, &self.verifier).await?),
            Callback::Cancelled => Err(BrowserSignInError::Cancelled),
        }
    }

    /// Take connections until one is `GET /callback` with a code or an error.
    /// Connections are served side by side, so a slow one holds up no other.
    async fn callback(&self, done: &ReturnPage) -> Result<Callback, BrowserSignInError> {
        use futures::StreamExt as _;
        let host = format!("127.0.0.1:{}", self.port());
        let mut serving = futures::stream::FuturesUnordered::new();
        let mut failures = 0;
        loop {
            tokio::select! {
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, _)) => serving.push(serve(stream, &host, done)),
                    Err(e) => {
                        failures += 1;
                        if failures > 8 {
                            return Err(BrowserSignInError::Listen(e.to_string()));
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                },
                Some(answer) = serving.next(), if !serving.is_empty() => {
                    if let Some(answer) = answer {
                        return Ok(answer);
                    }
                }
            }
        }
    }
}

/// `base64url(SHA-256(verifier))` without padding: what the page and the
/// backend know the app's secret by.
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Callback {
    Code(String),
    Cancelled,
}

/// What a request's target asks of the app, if it is the callback.
fn parse_target(target: &str) -> Option<Callback> {
    let url = url::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if url.path() != CALLBACK {
        return None;
    }
    let param = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .filter(|v| !v.is_empty())
    };
    if let Some(code) = param("code") {
        return Some(Callback::Code(code));
    }
    param("error").map(|_| Callback::Cancelled)
}

/// What a request head asks of the app: the callback only when it is the
/// browser's navigation to `host`.
fn parse_head(head: &str, host: &str) -> Option<Callback> {
    let mut lines = head.split("\r\n");
    let mut parts = lines.next()?.split(' ');
    let target = match (parts.next(), parts.next()) {
        (Some("GET"), Some(target)) => target,
        _ => return None,
    };
    let header = |name: &str| {
        head.split("\r\n").skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    };
    if header("host").as_deref() != Some(host) {
        return None;
    }
    if header("sec-fetch-dest").is_some_and(|d| !d.eq_ignore_ascii_case("document")) {
        return None;
    }
    parse_target(target)
}

/// Read one request and answer it; `Some` when it was the callback.
async fn serve(mut stream: TcpStream, host: &str, done: &ReturnPage) -> Option<Callback> {
    let head = tokio::time::timeout(READ_TIMEOUT, read_head(&mut stream))
        .await
        .ok()
        .flatten();
    let answer = head.as_deref().and_then(|h| parse_head(h, host));
    let response = match answer {
        Some(_) => {
            let body = return_page(done);
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        }
        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    };
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
    answer
}

/// The request line and headers, up to the blank line.
async fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || buf.len() + n > MAX_REQUEST {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8(buf).ok()
}

fn return_page(page: &ReturnPage) -> String {
    let title = escape(&page.title);
    let body = escape(&page.body);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{title}</title>\
<style>body{{font-family:system-ui,sans-serif;display:grid;place-items:center;min-height:90vh;margin:0;color-scheme:light dark}}main{{max-width:28rem;text-align:center}}</style>\
</head><body><main><h1>{title}</h1><p>{body}</p></main></body></html>"
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::runtime;
    use crate::testing::{CannedServer, Reply};
    use serde_json::json;

    fn return_text() -> ReturnPage {
        ReturnPage {
            title: "Signed in".into(),
            body: "Return to <IRCord>.".into(),
        }
    }

    /// The browser coming back: a GET to the loopback port.
    async fn visit(port: u16, target: &str) -> (u16, String) {
        let response = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}{target}"))
            .send()
            .await
            .unwrap();
        (response.status().as_u16(), response.text().await.unwrap())
    }

    #[test]
    fn the_challenge_is_the_verifiers_sha256_in_base64url() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn only_get_callback_with_a_code_or_an_error_counts() {
        assert_eq!(
            parse_target("/callback?code=abc"),
            Some(Callback::Code("abc".into()))
        );
        assert_eq!(
            parse_target("/callback?error=cancelled"),
            Some(Callback::Cancelled)
        );
        assert_eq!(parse_target("/callback?code="), None);
        assert_eq!(parse_target("/callback"), None);
        assert_eq!(parse_target("/favicon.ico"), None);
        assert_eq!(parse_target("/callbackx?code=abc"), None);
    }

    #[test]
    fn only_the_browsers_own_navigation_to_this_port_counts() {
        let host = "127.0.0.1:4000";
        let get = |headers: &str| format!("GET /callback?code=c HTTP/1.1\r\n{headers}\r\n");
        let code = Some(Callback::Code("c".into()));
        assert_eq!(parse_head(&get("Host: 127.0.0.1:4000\r\n"), host), code);
        assert_eq!(
            parse_head(
                &get("host: 127.0.0.1:4000\r\nSec-Fetch-Dest: document\r\n"),
                host
            ),
            code
        );
        // Another name for the port (DNS rebinding), or none.
        assert_eq!(parse_head(&get("Host: evil.example:4000\r\n"), host), None);
        assert_eq!(parse_head(&get(""), host), None);
        // An image or script some page points at the port.
        assert_eq!(
            parse_head(
                &get("Host: 127.0.0.1:4000\r\nSec-Fetch-Dest: image\r\n"),
                host
            ),
            None
        );
        assert_eq!(
            parse_head(
                "POST /callback?code=c HTTP/1.1\r\nHost: 127.0.0.1:4000\r\n\r\n",
                host
            ),
            None
        );
    }

    #[test]
    fn an_idle_connection_does_not_hold_up_the_browser() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route_reply(
            "POST",
            "/api/v1/auth/handoff/exchange",
            Reply::json(200, json!({"account": {"id": "a1", "username": "me"}}))
                .with_header("Set-Cookie", "ircord_session=s; Path=/"),
        );
        let handoff = rt
            .block_on(BrowserSignIn::start(&server.address()))
            .unwrap();
        let api = Api::new(server.address());
        let port = handoff.port();
        let done = return_text();
        let waiting = rt.spawn(async move { handoff.finish(&api, &done).await });
        let _idle = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let started = std::time::Instant::now();
        let image = rt.block_on(async {
            reqwest::Client::new()
                .get(format!("http://127.0.0.1:{port}/callback?error=cancelled"))
                .header("Sec-Fetch-Dest", "image")
                .send()
                .await
                .unwrap()
                .status()
        });
        assert_eq!(image, 404, "an image does not end the wait");
        assert_eq!(rt.block_on(visit(port, "/callback?code=c")).0, 200);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(rt.block_on(waiting).unwrap().unwrap(), "ircord_session=s");
    }

    #[test]
    fn gives_up_when_the_browser_never_comes_back() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        let handoff = rt
            .block_on(BrowserSignIn::start(&server.address()))
            .unwrap();
        let api = Api::new(server.address());
        let result =
            rt.block_on(handoff.finish_within(Duration::from_millis(100), &api, &return_text()));
        assert!(
            matches!(result, Err(BrowserSignInError::TimedOut)),
            "{result:?}"
        );
    }

    #[test]
    fn opens_the_page_waits_for_the_code_and_exchanges_it() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        let handoff = rt
            .block_on(BrowserSignIn::start(&server.address()))
            .unwrap();
        let opened = url::Url::parse(handoff.page()).unwrap();
        assert_eq!(opened.path(), PAGE);
        assert_eq!(opened.origin(), server.address().url().origin());
        let query: std::collections::HashMap<_, _> = opened.query_pairs().into_owned().collect();
        let challenge_sent = query["challenge"].clone();
        assert_eq!(challenge_sent.len(), 43);
        assert_eq!(query["port"], handoff.port().to_string());
        assert_eq!(challenge(&handoff.verifier), challenge_sent);

        server.route_fn("POST", "/api/v1/auth/handoff/exchange", move |r| {
            let body = r.json();
            let verifier = body["verifier"].as_str().unwrap_or_default();
            if body["code"] == "the-code" && challenge(verifier) == challenge_sent {
                Reply::json(
                    200,
                    json!({"account": {"id": "a1", "username": "me", "createdAt": "", "expiresAt": "", "lastSeenAt": ""}}),
                )
                .with_header("Set-Cookie", "ircord_session=from-browser; Path=/; HttpOnly")
            } else {
                Reply::problem(401, "nope")
            }
        });
        let api = Api::new(server.address());
        let port = handoff.port();
        let done = return_text();
        let waiting = rt.spawn(async move { handoff.finish(&api, &done).await.map(|c| (c, api)) });
        rt.block_on(async {
            // Stray requests (a favicon, something else on the port) are
            // turned away and the app keeps waiting.
            assert_eq!(visit(port, "/favicon.ico").await.0, 404);
            assert_eq!(visit(port, "/callback").await.0, 404);
            let (status, body) = visit(port, "/callback?code=the-code").await;
            assert_eq!(status, 200);
            assert!(body.contains("Return to &lt;IRCord&gt;."), "{body}");
        });
        let (cookie, api) = rt.block_on(waiting).unwrap().unwrap();
        assert_eq!(cookie, "ircord_session=from-browser");
        assert_eq!(api.cookie().as_deref(), Some("ircord_session=from-browser"));
        assert_eq!(
            server
                .requests_to("POST", "/api/v1/auth/handoff/exchange")
                .len(),
            1
        );
    }

    #[test]
    fn a_cancelled_page_ends_the_wait_without_asking_the_server() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        let handoff = rt
            .block_on(BrowserSignIn::start(&server.address()))
            .unwrap();
        let api = Api::new(server.address());
        let port = handoff.port();
        let done = return_text();
        let waiting = rt.spawn(async move { handoff.finish(&api, &done).await });
        assert_eq!(rt.block_on(visit(port, "/callback?error=cancelled")).0, 200);
        let result = rt.block_on(waiting).unwrap();
        assert!(
            matches!(result, Err(BrowserSignInError::Cancelled)),
            "{result:?}"
        );
        assert!(
            server
                .requests_to("POST", "/api/v1/auth/handoff/exchange")
                .is_empty()
        );
    }

    #[test]
    fn an_expired_code_says_so() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route_reply(
            "POST",
            "/api/v1/auth/handoff/exchange",
            Reply::problem(401, "expired"),
        );
        let handoff = rt
            .block_on(BrowserSignIn::start(&server.address()))
            .unwrap();
        let api = Api::new(server.address());
        let port = handoff.port();
        let done = return_text();
        let waiting = rt.spawn(async move { handoff.finish(&api, &done).await });
        rt.block_on(visit(port, "/callback?code=old"));
        let error = rt.block_on(waiting).unwrap().unwrap_err();
        assert!(
            matches!(
                &error,
                BrowserSignInError::Api(ApiError::Http { status: 401, .. })
            ),
            "{error:?}"
        );
        assert!(error.to_string().contains("expired"), "{error}");
    }
}
