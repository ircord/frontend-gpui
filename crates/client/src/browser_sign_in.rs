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
//!
//! **Encrypted chats.** The app also sends `unlock`, the public half of a
//! one-time key pair (the core's `HandoffKey`). When one of the account's
//! passkeys can add devices, the page offers to add the app to the encrypted
//! chats with it, and returns the passkey's secret sealed to that key as
//! `unlock` beside the code (the core's `docs/wire.md` 12.5; the web client's
//! `docs/desktop-sign-in.md`). The key pair opens one result and is gone; the
//! result waits in [`crate::e2ee::passkey::hold`] for the encryption engine,
//! which uses it only to open a wrap the server stores. An app that is
//! signed in already opens [`UNLOCK_PAGE`] instead ([`BrowserUnlock`]).
//! The same page turns a passkey on from this app ([`BrowserTurnOn`]), with
//! a hand-off secret from the server that a result must carry before this
//! app seals the identity key under it.
//!
//! **Confirming with a passkey.** Changing the password or deleting the
//! account takes the current password or a passkey confirmation, and a
//! confirmation belongs to the session that made it. [`BrowserConfirm`]
//! starts a confirmation hand-off on this app's session for one action
//! (`POST /api/v1/auth/passkeys/confirmation-handoffs`, `{action}`; the
//! confirmation then works only for that action's route) and opens
//! [`CONFIRM_PAGE`]`?handoff=&action=&port=`; the page, signed in to the same
//! account, confirms with a passkey and completes the hand-off, then sends
//! the browser to `/callback?confirmed=1` (or `?error=cancelled`). The app
//! collects a confirmation of its own session
//! (`…/confirmation-handoffs/{id}/collect`). It also asks every
//! [`COLLECT_EVERY`] while it waits, so a page that never comes back to the
//! port still works; the port only makes it quicker.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::ServerAddress;
use crate::api::{Api, ApiError};
use crate::e2ee::core::{AuthenticatedUnlock, HandoffKey, PasskeyUnlock};
pub use zeroize::Zeroizing;

/// Where the browser page lives on the server.
pub const PAGE: &str = "/desktop/sign-in";
/// The page that asks a passkey for its secret for an app signed in already.
pub const UNLOCK_PAGE: &str = "/desktop/unlock";
/// The page that confirms with a passkey for this app's session.
pub const CONFIRM_PAGE: &str = "/desktop/confirm";
/// How often a confirmation wait asks the server whether the browser is done.
pub const COLLECT_EVERY: Duration = Duration::from_secs(2);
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
    /// The page's sealed answer does not open with this app's key.
    #[error("The browser's answer could not be opened.")]
    Unlock(String),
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
    /// The one-time key a passkey's secret comes back sealed to.
    unlock: Option<HandoffKey>,
}

async fn listen() -> Result<(TcpListener, u16), BrowserSignInError> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .await
        .map_err(|e| BrowserSignInError::Listen(e.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|e| BrowserSignInError::Listen(e.to_string()))?
        .port();
    Ok((listener, port))
}

fn handoff_key() -> Result<HandoffKey, BrowserSignInError> {
    HandoffKey::generate().map_err(|e| BrowserSignInError::Unlock(e.to_string()))
}

impl BrowserSignIn {
    /// Make the secret and start listening. Runs on the tokio runtime.
    pub async fn start(server: &ServerAddress) -> Result<Self, BrowserSignInError> {
        Self::start_inner(server, false).await
    }

    /// [`start`](Self::start), and let the page add this app to the
    /// encrypted chats with a passkey (see the module docs).
    pub async fn start_with_unlock(server: &ServerAddress) -> Result<Self, BrowserSignInError> {
        Self::start_inner(server, true).await
    }

    async fn start_inner(server: &ServerAddress, unlock: bool) -> Result<Self, BrowserSignInError> {
        let (listener, port) = listen().await?;
        let verifier = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
        // Without a key the sign-in still works; only the passkey offer goes.
        let key = unlock
            .then(handoff_key)
            .and_then(|k| k.map_err(|e| log::warn!("browser sign-in: {e}")).ok());
        let mut page = server.join(PAGE);
        page.query_pairs_mut()
            .append_pair("challenge", &challenge(&verifier))
            .append_pair("port", &port.to_string());
        if let Some(key) = &key {
            page.query_pairs_mut()
                .append_pair("unlock", &URL_SAFE_NO_PAD.encode(key.public_key()));
        }
        Ok(Self {
            listener,
            verifier,
            page,
            unlock: key,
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
        let answer = tokio::time::timeout(wait, callback(&self.listener, Want::Code, done))
            .await
            .map_err(|_| BrowserSignInError::TimedOut)??;
        match answer {
            Callback::Code { code, unlock } => {
                let cookie = api.exchange_handoff(&code, &self.verifier).await?;
                // The key opens one answer, and goes with it.
                if let (Some(key), Some(sealed)) = (self.unlock, unlock) {
                    match open_unlock(key, &sealed) {
                        Ok(unlock) => crate::e2ee::passkey::hold(&api.server().origin(), unlock),
                        Err(e) => log::warn!("browser sign-in: the passkey's answer: {e}"),
                    }
                }
                Ok(cookie)
            }
            Callback::Unlock(_) | Callback::Confirmed | Callback::Cancelled => {
                Err(BrowserSignInError::Cancelled)
            }
        }
    }
}

/// Asking a passkey for its secret in the browser, for an app that is
/// signed in already (`/desktop/unlock`): the page needs no session and
/// sends nothing from the prompt to the server; it returns the secret sealed
/// to this app's one-time key.
pub struct BrowserUnlock {
    listener: TcpListener,
    page: url::Url,
    key: HandoffKey,
}

impl BrowserUnlock {
    /// Make the one-time key and start listening. `rp` is the passkeys'
    /// relying-party ID when it is not the server's host name.
    pub async fn start(
        server: &ServerAddress,
        rp: Option<&str>,
    ) -> Result<Self, BrowserSignInError> {
        let (listener, port) = listen().await?;
        let key = handoff_key()?;
        let mut page = server.join(UNLOCK_PAGE);
        page.query_pairs_mut()
            .append_pair("port", &port.to_string())
            .append_pair("unlock", &URL_SAFE_NO_PAD.encode(key.public_key()));
        if let Some(rp) = rp.filter(|rp| Some(*rp) != server.url().host_str()) {
            page.query_pairs_mut().append_pair("rp", rp);
        }
        Ok(Self {
            listener,
            page,
            key,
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

    /// Wait for the browser and open what it returned, giving up after
    /// [`WAIT`]: the core's [`PasskeyUnlock`], which keeps the secret inside.
    pub async fn finish(self, done: &ReturnPage) -> Result<PasskeyUnlock, BrowserSignInError> {
        self.finish_within(WAIT, done).await
    }

    /// [`finish`](Self::finish), giving up after `wait`.
    pub async fn finish_within(
        self,
        wait: Duration,
        done: &ReturnPage,
    ) -> Result<PasskeyUnlock, BrowserSignInError> {
        let answer = tokio::time::timeout(wait, callback(&self.listener, Want::Unlock, done))
            .await
            .map_err(|_| BrowserSignInError::TimedOut)??;
        match answer {
            Callback::Unlock(sealed) => open_unlock(self.key, &sealed),
            Callback::Code { .. } | Callback::Confirmed | Callback::Cancelled => {
                Err(BrowserSignInError::Cancelled)
            }
        }
    }
}

/// Turning one of the account's passkeys on from this app (the core's
/// `docs/wire.md` 12.5.1; the web client's `docs/desktop-sign-in.md`,
/// "Turning a passkey on from the app"). The app asks its server for a
/// hand-off for that passkey, and keeps its secret and the passkey's
/// credential ID; the page gets only the hand-off's ID. The page, signed in
/// to the same account, prompts for that passkey alone, and the server gives
/// it the secret only for a valid assertion of it. The page seals the secret
/// with the passkey's output, so a result this app opens came from that
/// prompt, not from someone who read the public key in the address.
pub struct BrowserTurnOn {
    listener: TcpListener,
    page: url::Url,
    key: HandoffKey,
    passkey: String,
    /// Wiped when this goes.
    secret: Zeroizing<Vec<u8>>,
    credential: Vec<u8>,
}

/// What a turn-on page returned, opened with the hand-off's secret.
#[derive(Debug)]
pub struct TurnOnResult {
    /// The backend's ID of the passkey being turned on.
    pub passkey: String,
    /// Keeps the passkey's output inside; only it may seal a wrap.
    pub unlock: AuthenticatedUnlock,
}

impl BrowserTurnOn {
    /// Ask the server for a hand-off for `passkey`, make the one-time key
    /// and start listening.
    pub async fn start(api: &Api, passkey: &str) -> Result<Self, BrowserSignInError> {
        let mut handoff = api.e2ee_passkey_handoff(passkey).await?;
        let encoded = Zeroizing::new(std::mem::take(&mut handoff.secret));
        let secret = Zeroizing::new(crate::api::e2ee::bytes(&encoded)?);
        drop(encoded);
        // The switch the person used names the passkey: a hand-off for
        // another one would turn that one on instead.
        if handoff.passkey_id != passkey {
            return Err(
                ApiError::Decode("the server's hand-off is for another passkey".into()).into(),
            );
        }
        // base64url, as `allowCredentials` lists it.
        let credential = crate::e2ee::from_b64url(handoff.credential_id.trim_end_matches('='))
            .map_err(ApiError::Decode)?;
        let (listener, port) = listen().await?;
        let key = handoff_key()?;
        let mut page = api.server().join(UNLOCK_PAGE);
        page.query_pairs_mut()
            .append_pair("port", &port.to_string())
            .append_pair("unlock", &URL_SAFE_NO_PAD.encode(key.public_key()))
            .append_pair("handoff", &handoff.id)
            .append_pair("passkey", passkey);
        Ok(Self {
            listener,
            page,
            key,
            passkey: passkey.to_string(),
            secret,
            credential,
        })
    }

    /// The page to open in the browser. It never carries the secret.
    pub fn page(&self) -> &str {
        self.page.as_str()
    }

    /// The loopback port the browser comes back to.
    pub fn port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    /// Wait for the browser, giving up after [`WAIT`], and open what it
    /// returned with the secret and the passkey's credential ID: a result
    /// without that secret, or of another passkey, does not open.
    pub async fn finish(self, done: &ReturnPage) -> Result<TurnOnResult, BrowserSignInError> {
        self.finish_within(WAIT, done).await
    }

    /// [`finish`](Self::finish), giving up after `wait`.
    pub async fn finish_within(
        self,
        wait: Duration,
        done: &ReturnPage,
    ) -> Result<TurnOnResult, BrowserSignInError> {
        let answer = tokio::time::timeout(wait, callback(&self.listener, Want::Unlock, done))
            .await
            .map_err(|_| BrowserSignInError::TimedOut)??;
        let sealed = match answer {
            Callback::Unlock(sealed) => sealed,
            Callback::Code { .. } | Callback::Confirmed | Callback::Cancelled => {
                return Err(BrowserSignInError::Cancelled);
            }
        };
        let bytes = URL_SAFE_NO_PAD
            .decode(sealed.trim_end_matches('='))
            .map_err(|e| BrowserSignInError::Unlock(e.to_string()))?;
        let unlock = self
            .key
            .open_with_secret(&bytes, &self.secret, &self.credential)
            .map_err(|e| BrowserSignInError::Unlock(e.to_string()))?;
        Ok(TurnOnResult {
            passkey: self.passkey,
            unlock,
        })
    }
}

/// What a passkey confirmation is for, so the page can say what the app
/// asks (`action=` in its address).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmFor {
    /// Changing the password.
    Password,
    /// Deleting the account.
    DeleteAccount,
    /// Changing the password of a bot you manage.
    BotPassword,
    /// Offering a bot you manage to another account.
    BotHandover,
    /// Deleting a bot you manage.
    BotDelete,
}

impl ConfirmFor {
    /// What the server binds the confirmation to: it is accepted only by
    /// that action's route.
    fn action(self) -> ircord_contract::ConfirmHandoffStartAction {
        use ircord_contract::ConfirmHandoffStartAction as A;
        match self {
            ConfirmFor::Password => A::Password,
            ConfirmFor::DeleteAccount => A::DeleteMinusAccount,
            ConfirmFor::BotPassword => A::BotMinusPassword,
            ConfirmFor::BotHandover => A::BotMinusHandover,
            ConfirmFor::BotDelete => A::BotMinusDelete,
        }
    }

    fn param(self) -> &'static str {
        match self {
            ConfirmFor::Password => "password",
            ConfirmFor::DeleteAccount => "delete-account",
            ConfirmFor::BotPassword => "bot-password",
            ConfirmFor::BotHandover => "bot-handover",
            ConfirmFor::BotDelete => "bot-delete",
        }
    }
}

/// Confirming with a passkey in the browser, for this app's session (see
/// the module docs): the result stands in for the current password once.
pub struct BrowserConfirm {
    listener: TcpListener,
    page: url::Url,
    handoff: String,
}

impl BrowserConfirm {
    /// Start a confirmation hand-off on `api`'s session and listen for the
    /// browser. 409: the account has no passkey, or too many hand-offs are
    /// waiting; 404: the server has passkeys off or no hand-off for
    /// confirmations.
    pub async fn start(api: &Api, purpose: ConfirmFor) -> Result<Self, BrowserSignInError> {
        let handoff = api.start_confirm_handoff(purpose.action()).await?;
        if handoff.id.is_empty() {
            return Err(ApiError::Decode("the server's hand-off has no ID".into()).into());
        }
        let (listener, port) = listen().await?;
        let mut page = api.server().join(CONFIRM_PAGE);
        page.query_pairs_mut()
            .append_pair("handoff", &handoff.id)
            .append_pair("action", purpose.param())
            .append_pair("port", &port.to_string());
        Ok(Self {
            listener,
            page,
            handoff: handoff.id,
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

    /// Wait for the browser to confirm, giving up after [`WAIT`], and
    /// collect the confirmation for this session.
    pub async fn finish(
        self,
        api: &Api,
        done: &ReturnPage,
    ) -> Result<Zeroizing<String>, BrowserSignInError> {
        self.finish_within(WAIT, COLLECT_EVERY, api, done).await
    }

    /// [`finish`](Self::finish), giving up after `wait` and asking the
    /// server every `every`.
    pub async fn finish_within(
        self,
        wait: Duration,
        every: Duration,
        api: &Api,
        done: &ReturnPage,
    ) -> Result<Zeroizing<String>, BrowserSignInError> {
        let collect = async {
            let browser = callback(&self.listener, Want::Confirm, done);
            tokio::pin!(browser);
            let mut back = false;
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // The first tick is now; the browser has not been opened yet.
            tick.tick().await;
            loop {
                tokio::select! {
                    answer = &mut browser, if !back => match answer? {
                        Callback::Confirmed => back = true,
                        _ => return Err(BrowserSignInError::Cancelled),
                    },
                    _ = tick.tick() => {}
                }
                match api.collect_confirm_handoff(&self.handoff).await {
                    Ok(Some(confirmation)) => return Ok(Zeroizing::new(confirmation)),
                    Ok(None) => {}
                    // A dropped connection: ask again next time, until `wait` ends.
                    Err(ApiError::Network(e)) => log::debug!("confirm hand-off: {e}"),
                    Err(e) => return Err(e.into()),
                }
            }
        };
        tokio::time::timeout(wait, collect)
            .await
            .map_err(|_| BrowserSignInError::TimedOut)?
    }
}

fn open_unlock(key: HandoffKey, sealed: &str) -> Result<PasskeyUnlock, BrowserSignInError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(sealed.trim_end_matches('='))
        .map_err(|e| BrowserSignInError::Unlock(e.to_string()))?;
    key.open(&bytes)
        .map_err(|e| BrowserSignInError::Unlock(e.to_string()))
}

/// Which answer a listener waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Want {
    /// A sign-in's code (perhaps with a passkey's secret beside it).
    Code,
    /// A passkey's secret alone.
    Unlock,
    /// Word that a passkey confirmation is made.
    Confirm,
}

/// Take connections until one is `GET /callback` with what `want` asks for,
/// or an error. Connections are served side by side, so a slow one holds up
/// no other.
async fn callback(
    listener: &TcpListener,
    want: Want,
    done: &ReturnPage,
) -> Result<Callback, BrowserSignInError> {
    use futures::StreamExt as _;
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let host = format!("127.0.0.1:{port}");
    let mut serving = futures::stream::FuturesUnordered::new();
    let mut failures = 0;
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => serving.push(serve(stream, &host, want, done)),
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

/// `base64url(SHA-256(verifier))` without padding: what the page and the
/// backend know the app's secret by.
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Callback {
    /// A sign-in's code, and a passkey's sealed secret when the page asked.
    Code {
        code: String,
        unlock: Option<String>,
    },
    /// A passkey's sealed secret, from the unlock page.
    Unlock(String),
    /// The confirm page completed its hand-off.
    Confirmed,
    Cancelled,
}

/// What a request's target asks of the app, if it is the callback for
/// `want`.
fn parse_target(target: &str, want: Want) -> Option<Callback> {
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
    if want == Want::Confirm && param("confirmed").is_some() {
        return Some(Callback::Confirmed);
    }
    match (want, param("code"), param("unlock")) {
        (Want::Code, Some(code), unlock) => return Some(Callback::Code { code, unlock }),
        (Want::Unlock, None, Some(unlock)) => return Some(Callback::Unlock(unlock)),
        _ => {}
    }
    param("error").map(|_| Callback::Cancelled)
}

/// What a request head asks of the app: the callback only when it is the
/// browser's navigation to `host`.
fn parse_head(head: &str, host: &str, want: Want) -> Option<Callback> {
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
    parse_target(target, want)
}

/// Read one request and answer it; `Some` when it was the callback.
async fn serve(
    mut stream: TcpStream,
    host: &str,
    want: Want,
    done: &ReturnPage,
) -> Option<Callback> {
    let head = tokio::time::timeout(READ_TIMEOUT, read_head(&mut stream))
        .await
        .ok()
        .flatten();
    let answer = head.as_deref().and_then(|h| parse_head(h, host, want));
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
        let code = |c: &str| Callback::Code {
            code: c.into(),
            unlock: None,
        };
        assert_eq!(
            parse_target("/callback?code=abc", Want::Code),
            Some(code("abc"))
        );
        assert_eq!(
            parse_target("/callback?error=cancelled", Want::Code),
            Some(Callback::Cancelled)
        );
        assert_eq!(parse_target("/callback?code=", Want::Code), None);
        assert_eq!(parse_target("/callback", Want::Code), None);
        assert_eq!(parse_target("/favicon.ico", Want::Code), None);
        assert_eq!(parse_target("/callbackx?code=abc", Want::Code), None);
        // A passkey's secret comes beside the code, or alone from the
        // unlock page; each listener takes only its own.
        assert_eq!(
            parse_target("/callback?code=abc&unlock=s3al", Want::Code),
            Some(Callback::Code {
                code: "abc".into(),
                unlock: Some("s3al".into())
            })
        );
        assert_eq!(parse_target("/callback?unlock=s3al", Want::Code), None);
        assert_eq!(
            parse_target("/callback?unlock=s3al", Want::Unlock),
            Some(Callback::Unlock("s3al".into()))
        );
        assert_eq!(parse_target("/callback?code=abc", Want::Unlock), None);
        assert_eq!(
            parse_target("/callback?error=cancelled", Want::Unlock),
            Some(Callback::Cancelled)
        );
    }

    fn parse_head_code(head: &str, host: &str) -> Option<Callback> {
        parse_head(head, host, Want::Code)
    }

    #[test]
    fn only_the_browsers_own_navigation_to_this_port_counts() {
        let host = "127.0.0.1:4000";
        let get = |headers: &str| format!("GET /callback?code=c HTTP/1.1\r\n{headers}\r\n");
        let code = Some(Callback::Code {
            code: "c".into(),
            unlock: None,
        });
        assert_eq!(
            parse_head_code(&get("Host: 127.0.0.1:4000\r\n"), host),
            code
        );
        assert_eq!(
            parse_head_code(
                &get("host: 127.0.0.1:4000\r\nSec-Fetch-Dest: document\r\n"),
                host
            ),
            code
        );
        // Another name for the port (DNS rebinding), or none.
        assert_eq!(
            parse_head_code(&get("Host: evil.example:4000\r\n"), host),
            None
        );
        assert_eq!(parse_head_code(&get(""), host), None);
        // An image or script some page points at the port.
        assert_eq!(
            parse_head_code(
                &get("Host: 127.0.0.1:4000\r\nSec-Fetch-Dest: image\r\n"),
                host
            ),
            None
        );
        assert_eq!(
            parse_head_code(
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

    /// What the page seals for the app: a passkey's credential ID and
    /// secret, to the `unlock` key in the address.
    fn sealed_for(page: &str, credential: &[u8], prf: &[u8; 32]) -> String {
        let url = url::Url::parse(page).unwrap();
        let key = url
            .query_pairs()
            .find(|(k, _)| k == "unlock")
            .map(|(_, v)| v.into_owned())
            .expect("the page address carries the app's key");
        let key: [u8; 32] = URL_SAFE_NO_PAD.decode(key).unwrap().try_into().unwrap();
        URL_SAFE_NO_PAD.encode(crate::e2ee::core::seal_handoff(&key, credential, prf).unwrap())
    }

    #[test]
    fn a_passkeys_secret_comes_back_beside_the_code_for_the_engine() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route_reply(
            "POST",
            "/api/v1/auth/handoff/exchange",
            Reply::json(200, json!({"account": {"id": "a1", "username": "me"}}))
                .with_header("Set-Cookie", "ircord_session=s; Path=/"),
        );
        let plain = rt
            .block_on(BrowserSignIn::start(&server.address()))
            .unwrap();
        assert!(!plain.page().contains("unlock="), "{}", plain.page());
        let handoff = rt
            .block_on(BrowserSignIn::start_with_unlock(&server.address()))
            .unwrap();
        let page = handoff.page().to_string();
        let port = handoff.port();
        let api = Api::new(server.address());
        let origin = api.server().origin();
        let done = return_text();
        let waiting = rt.spawn(async move { handoff.finish(&api, &done).await });
        let sealed = sealed_for(&page, b"credential-1", &[7u8; 32]);
        let target = format!("/callback?code=c&unlock={sealed}");
        assert_eq!(rt.block_on(visit(port, &target)).0, 200);
        assert_eq!(rt.block_on(waiting).unwrap().unwrap(), "ircord_session=s");
        let held = crate::e2ee::passkey::take(&origin).expect("the engine finds it");
        assert_eq!(held.credential_id, b"credential-1");
        assert!(
            crate::e2ee::passkey::take(&origin).is_none(),
            "it is used once"
        );
    }

    #[test]
    fn the_unlock_page_returns_the_secret_and_a_forged_one_does_not_open() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        let unlock = rt
            .block_on(BrowserUnlock::start(&server.address(), Some("example.org")))
            .unwrap();
        let page = url::Url::parse(unlock.page()).unwrap();
        assert_eq!(page.path(), UNLOCK_PAGE);
        let query: std::collections::HashMap<_, _> = page.query_pairs().into_owned().collect();
        assert_eq!(query["port"], unlock.port().to_string());
        assert_eq!(query["rp"], "example.org");
        assert_eq!(URL_SAFE_NO_PAD.decode(&query["unlock"]).unwrap().len(), 32);
        let sealed = sealed_for(unlock.page(), b"credential-2", &[9u8; 32]);
        let port = unlock.port();
        let done = return_text();
        let waiting = rt.spawn(async move { unlock.finish(&done).await });
        // A sign-in's code is not what this page returns.
        assert_eq!(rt.block_on(visit(port, "/callback?code=c")).0, 404);
        assert_eq!(
            rt.block_on(visit(port, &format!("/callback?unlock={sealed}")))
                .0,
            200
        );
        let opened = rt.block_on(waiting).unwrap().unwrap();
        assert_eq!(opened.credential_id, b"credential-2");

        // Sealed to some other key: nothing opens.
        let other = rt
            .block_on(BrowserUnlock::start(&server.address(), None))
            .unwrap();
        assert!(!other.page().contains("rp="));
        let port = other.port();
        let done = return_text();
        let waiting = rt.spawn(async move { other.finish(&done).await });
        rt.block_on(visit(port, &format!("/callback?unlock={sealed}")));
        assert!(matches!(
            rt.block_on(waiting).unwrap(),
            Err(BrowserSignInError::Unlock(_))
        ));
    }

    #[test]
    fn a_hand_off_for_another_passkey_than_the_one_chosen_is_refused() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route_reply(
            "POST",
            "/api/v1/e2ee/passkey-handoffs",
            Reply::json(
                200,
                json!({"id": "h".repeat(22), "passkeyId": "pk2", "secret": crate::api::e2ee::encode(&[1; 32]),
                    "credentialId": crate::e2ee::b64url(b"other"), "expiresAt": "2026-11-29T10:05:00Z"}),
            ),
        );
        let api = Api::new(server.address());
        let result = rt.block_on(BrowserTurnOn::start(&api, "pk1"));
        assert!(
            matches!(result, Err(BrowserSignInError::Api(ApiError::Decode(_)))),
            "{:?}",
            result.err()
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

    // ---- Confirming with a passkey ----

    const HANDOFFS: &str = "/api/v1/auth/passkeys/confirmation-handoffs";
    const COLLECT: &str = "/api/v1/auth/passkeys/confirmation-handoffs/h1/collect";

    /// A server with a hand-off `h1` whose collect answers `collect`.
    fn confirm_server(rt: &tokio::runtime::Runtime, collect: Reply) -> CannedServer {
        let server = CannedServer::start(rt);
        server.route_reply(
            "POST",
            HANDOFFS,
            Reply::json(
                201,
                json!({"id": "h1", "expiresAt": "2026-11-30T10:05:00Z"}),
            ),
        );
        server.route_reply("POST", COLLECT, collect);
        server
    }

    fn confirmed(confirmation: &str) -> Reply {
        Reply::json(
            200,
            json!({"confirmation": confirmation, "expiresAt": "2026-11-30T10:05:00Z"}),
        )
    }

    const NEVER: Duration = Duration::from_secs(3600);
    /// Long enough for the browser's return in a test, short enough that a
    /// return the app missed fails quickly.
    const SHORT: Duration = Duration::from_secs(5);

    #[test]
    fn only_the_confirm_pages_word_counts_for_a_confirmation() {
        assert_eq!(
            parse_target("/callback?confirmed=1", Want::Confirm),
            Some(Callback::Confirmed)
        );
        assert_eq!(
            parse_target("/callback?error=cancelled", Want::Confirm),
            Some(Callback::Cancelled)
        );
        assert_eq!(parse_target("/callback?confirmed=", Want::Confirm), None);
        assert_eq!(parse_target("/callback?code=abc", Want::Confirm), None);
        assert_eq!(parse_target("/callback?unlock=s3al", Want::Confirm), None);
        // The other listeners take no confirmation.
        assert_eq!(parse_target("/callback?confirmed=1", Want::Code), None);
        assert_eq!(parse_target("/callback?confirmed=1", Want::Unlock), None);
    }

    #[test]
    fn a_confirmation_opens_the_page_and_is_collected_when_the_browser_comes_back() {
        let rt = runtime().unwrap();
        let server = confirm_server(&rt, confirmed("c0nf"));
        let api = Api::new(server.address());
        let confirm = rt
            .block_on(BrowserConfirm::start(&api, ConfirmFor::DeleteAccount))
            .unwrap();
        let page = url::Url::parse(confirm.page()).unwrap();
        assert_eq!(page.path(), CONFIRM_PAGE);
        assert_eq!(page.origin(), server.address().url().origin());
        let query: std::collections::HashMap<_, _> = page.query_pairs().into_owned().collect();
        assert_eq!(query["handoff"], "h1");
        assert_eq!(query["port"], confirm.port().to_string());
        assert_eq!(query["action"], "delete-account");
        let port = confirm.port();
        let done = return_text();
        let waiting =
            rt.spawn(async move { confirm.finish_within(SHORT, NEVER, &api, &done).await });
        rt.block_on(async {
            assert_eq!(visit(port, "/callback?code=abc").await.0, 404);
            let (status, body) = visit(port, "/callback?confirmed=1").await;
            assert_eq!(status, 200);
            assert!(body.contains("Return to &lt;IRCord&gt;."), "{body}");
        });
        let confirmation = rt.block_on(waiting).unwrap().unwrap();
        assert_eq!(confirmation.as_str(), "c0nf");
        let started = server.requests_to("POST", HANDOFFS);
        assert_eq!(started.len(), 1);
        // The server binds the confirmation to the action named here.
        assert_eq!(started[0].json(), json!({"action": "delete-account"}));
        assert_eq!(server.requests_to("POST", COLLECT).len(), 1);
    }

    #[test]
    fn a_bot_confirmation_names_its_action_to_the_page_and_the_server() {
        let rt = runtime().unwrap();
        for (purpose, action) in [
            (ConfirmFor::BotPassword, "bot-password"),
            (ConfirmFor::BotHandover, "bot-handover"),
            (ConfirmFor::BotDelete, "bot-delete"),
        ] {
            let server = confirm_server(&rt, confirmed("c0nf"));
            let api = Api::new(server.address());
            let confirm = rt.block_on(BrowserConfirm::start(&api, purpose)).unwrap();
            let page = url::Url::parse(confirm.page()).unwrap();
            let query: std::collections::HashMap<_, _> = page.query_pairs().into_owned().collect();
            assert_eq!(query["action"], action);
            let started = server.requests_to("POST", HANDOFFS);
            assert_eq!(started[0].json(), json!({"action": action}));
        }
    }

    #[test]
    fn a_confirmation_is_collected_without_the_browser_coming_back() {
        let rt = runtime().unwrap();
        let server = confirm_server(&rt, Reply::problem(409, "not yet"));
        let api = Api::new(server.address());
        let confirm = rt
            .block_on(BrowserConfirm::start(&api, ConfirmFor::Password))
            .unwrap();
        assert!(
            confirm.page().contains("action=password"),
            "{}",
            confirm.page()
        );
        let done = return_text();
        let every = Duration::from_millis(20);
        let waiting =
            rt.spawn(async move { confirm.finish_within(SHORT, every, &api, &done).await });
        // The page has not confirmed yet: the app keeps asking.
        server.wait_for_nth("POST", COLLECT, 2, Duration::from_secs(5));
        assert!(!waiting.is_finished());
        server.route_reply("POST", COLLECT, confirmed("later"));
        let confirmation = rt.block_on(waiting).unwrap().unwrap();
        assert_eq!(confirmation.as_str(), "later");
    }

    #[test]
    fn a_cancelled_confirmation_ends_the_wait_without_collecting() {
        let rt = runtime().unwrap();
        let server = confirm_server(&rt, confirmed("c0nf"));
        let api = Api::new(server.address());
        let confirm = rt
            .block_on(BrowserConfirm::start(&api, ConfirmFor::Password))
            .unwrap();
        let port = confirm.port();
        let done = return_text();
        let waiting =
            rt.spawn(async move { confirm.finish_within(SHORT, NEVER, &api, &done).await });
        assert_eq!(rt.block_on(visit(port, "/callback?error=cancelled")).0, 200);
        let result = rt.block_on(waiting).unwrap();
        assert!(
            matches!(result, Err(BrowserSignInError::Cancelled)),
            "{result:?}"
        );
        assert!(server.requests_to("POST", COLLECT).is_empty());
    }

    #[test]
    fn an_expired_confirmation_or_one_never_made_says_so() {
        let rt = runtime().unwrap();
        let server = confirm_server(&rt, Reply::problem(404, "expired"));
        let api = Api::new(server.address());
        let confirm = rt
            .block_on(BrowserConfirm::start(&api, ConfirmFor::Password))
            .unwrap();
        let port = confirm.port();
        let done = return_text();
        let waiting =
            rt.spawn(async move { confirm.finish_within(SHORT, NEVER, &api, &done).await });
        rt.block_on(visit(port, "/callback?confirmed=1"));
        let error = rt.block_on(waiting).unwrap().unwrap_err();
        assert!(
            matches!(
                error,
                BrowserSignInError::Api(ApiError::Http { status: 404, .. })
            ),
            "{error:?}"
        );

        let server = confirm_server(&rt, Reply::problem(409, "not yet"));
        let api = Api::new(server.address());
        let confirm = rt
            .block_on(BrowserConfirm::start(&api, ConfirmFor::Password))
            .unwrap();
        let result = rt.block_on(confirm.finish_within(
            Duration::from_millis(100),
            Duration::from_millis(20),
            &api,
            &return_text(),
        ));
        assert!(
            matches!(result, Err(BrowserSignInError::TimedOut)),
            "{result:?}"
        );
    }

    #[test]
    fn no_passkey_or_no_hand_off_on_the_server_stops_at_the_start() {
        let rt = runtime().unwrap();
        for status in [404, 409] {
            let server = CannedServer::start(&rt);
            server.route_reply("POST", HANDOFFS, Reply::problem(status, "no"));
            let api = Api::new(server.address());
            let result = rt.block_on(BrowserConfirm::start(&api, ConfirmFor::Password));
            assert!(
                matches!(&result, Err(BrowserSignInError::Api(ApiError::Http { status: s, .. })) if *s == status),
                "{:?}",
                result.err()
            );
        }
    }

    #[test]
    fn the_collected_confirmation_stands_in_for_the_password() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route_reply("POST", "/api/v1/auth/password", Reply::empty());
        server.route_reply("DELETE", "/api/v1/auth/account", Reply::empty());
        let api = Api::new(server.address());
        rt.block_on(api.change_password_by(crate::api::auth::Proof::Passkey("c1"), "new password"))
            .unwrap();
        rt.block_on(api.delete_account_by(crate::api::auth::Proof::Passkey("c2")))
            .unwrap();
        let change = server.requests_to("POST", "/api/v1/auth/password")[0].json();
        assert_eq!(
            change,
            json!({"confirmation": "c1", "password": "new password"})
        );
        let deletion = server.requests_to("DELETE", "/api/v1/auth/account")[0].json();
        assert_eq!(deletion, json!({"confirmation": "c2"}));
    }
}
