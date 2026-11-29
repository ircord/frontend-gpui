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
//! The listener takes connections on 127.0.0.1 only, answers anything but
//! `GET /callback` with 404 and keeps waiting, and gives up after
//! [`WAIT`]. Only the app knows the verifier, so a code that reached the
//! port from anywhere else is useless without it.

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
const READ_TIMEOUT: Duration = Duration::from_secs(10);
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
        let answer = tokio::time::timeout(WAIT, self.callback(done))
            .await
            .map_err(|_| BrowserSignInError::TimedOut)??;
        match answer {
            Callback::Code(code) => Ok(api.exchange_handoff(&code, &self.verifier).await?),
            Callback::Cancelled => Err(BrowserSignInError::Cancelled),
        }
    }

    /// Take connections until one is `GET /callback` with a code or an error.
    async fn callback(&self, done: &ReturnPage) -> Result<Callback, BrowserSignInError> {
        loop {
            let (stream, _) = self
                .listener
                .accept()
                .await
                .map_err(|e| BrowserSignInError::Listen(e.to_string()))?;
            if let Some(answer) = serve(stream, done).await {
                return Ok(answer);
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

/// Read one request and answer it; `Some` when it was the callback.
async fn serve(mut stream: TcpStream, done: &ReturnPage) -> Option<Callback> {
    let head = tokio::time::timeout(READ_TIMEOUT, read_head(&mut stream))
        .await
        .ok()
        .flatten();
    let line = head.as_deref().and_then(|h| h.lines().next()).unwrap_or("");
    let mut parts = line.split(' ');
    let answer = match (parts.next(), parts.next()) {
        (Some("GET"), Some(target)) => parse_target(target),
        _ => None,
    };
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
