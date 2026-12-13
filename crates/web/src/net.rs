//! The network: HTTP/1.1 and HTTP/2 through reqwest, one cookie jar per
//! page, and the headers that say who is asking.
//!
//! The engine names itself in its User-Agent ([`user_agent`]) and never
//! borrows a browser's name, and the page it loads is told it is embedded
//! in IRCord through the Referer ([`EMBEDDER`]); both are rules of
//! YouTube's terms for embedded players, not settings.
//!
//! Requests run on a small tokio runtime of their own; what happens to
//! them comes back to the page's event loop as [`NetEvent`]s, in pieces
//! as the body arrives, so a script can read a long media answer as it
//! streams.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use reqwest_cookie_store::CookieStoreMutex;
use url::Url;

/// Who embeds the player: the Referer of the page load and the
/// `document.referrer` the page sees.
pub const EMBEDDER: &str = "https://com.ircord.gpui/";

/// The operating system and processor, as the User-Agent names them and
/// as `navigator.platform` gives them; the two always agree, and say what
/// the machine is.
fn system() -> (String, String) {
    let arch = std::env::consts::ARCH;
    if cfg!(target_os = "windows") {
        let cpu = match arch {
            "x86_64" => "Win64; x64",
            "aarch64" => "ARM64",
            _ => "Win32",
        };
        (format!("Windows NT 10.0; {cpu}"), "Win32".into())
    } else if cfg!(target_os = "macos") {
        // macOS's version in the User-Agent is frozen at 10_15_7 by every
        // engine; the processor is not.
        match arch {
            "aarch64" => ("Macintosh; ARM Mac OS X 10_15_7".into(), "MacARM".into()),
            _ => (
                "Macintosh; Intel Mac OS X 10_15_7".into(),
                "MacIntel".into(),
            ),
        }
    } else {
        (format!("X11; Linux {arch}"), format!("Linux {arch}"))
    }
}

/// `navigator.platform`.
pub fn platform() -> String {
    system().1
}

/// The engine's own name and version, after the `Mozilla/5.0` token every
/// engine sends for compatibility and the operating system. It names no
/// browser.
pub fn user_agent() -> String {
    format!(
        "Mozilla/5.0 ({}) IRCordWeb/{}",
        system().0,
        env!("CARGO_PKG_VERSION")
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Referrer {
    /// The page load itself: the embedder.
    Embedder,
    /// A request a document makes: its URL under the
    /// `strict-origin-when-cross-origin` policy.
    Document(Url),
    None,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub url: Url,
    /// Headers besides User-Agent, Referer and Cookie, which the network
    /// sets itself.
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub referrer: Referrer,
    /// Send and store cookies.
    pub credentials: bool,
}

impl Request {
    pub fn get(url: Url, referrer: Referrer) -> Self {
        Self {
            method: "GET".into(),
            url,
            headers: Vec::new(),
            body: None,
            referrer,
            credentials: true,
        }
    }
}

#[derive(Debug)]
pub enum NetEvent {
    /// The answer's head, after redirects.
    Head {
        id: RequestId,
        status: u16,
        status_text: String,
        url: Url,
        headers: Vec<(String, String)>,
    },
    /// Part of the body, decompressed.
    Data {
        id: RequestId,
        bytes: Vec<u8>,
    },
    Done {
        id: RequestId,
    },
    Failed {
        id: RequestId,
        error: String,
    },
}

impl NetEvent {
    pub fn id(&self) -> RequestId {
        match self {
            NetEvent::Head { id, .. }
            | NetEvent::Data { id, .. }
            | NetEvent::Done { id }
            | NetEvent::Failed { id, .. } => *id,
        }
    }
}

/// `strict-origin-when-cross-origin`: the full URL without its fragment
/// to the same origin, only the origin to another, nothing from HTTPS to
/// HTTP.
pub fn referrer_for(from: &Url, to: &Url) -> Option<String> {
    if from.scheme() == "https" && to.scheme() == "http" {
        return None;
    }
    if !matches!(from.scheme(), "http" | "https") {
        return None;
    }
    if from.origin() == to.origin() {
        let mut u = from.clone();
        u.set_fragment(None);
        let _ = u.set_username("");
        let _ = u.set_password(None);
        Some(u.to_string())
    } else {
        Some(format!("{}/", from.origin().ascii_serialization()))
    }
}

pub struct Net {
    client: reqwest::Client,
    /// The same client without cookies, for requests that must not carry
    /// them.
    anonymous: reqwest::Client,
    cookies: Arc<CookieStoreMutex>,
    runtime: tokio::runtime::Runtime,
    next: Mutex<u64>,
    running: Arc<Mutex<HashMap<RequestId, tokio::task::AbortHandle>>>,
}

impl Net {
    pub fn new() -> anyhow::Result<Self> {
        // reqwest is built without a crypto provider of its own; ring is the
        // one the rest of the app already compiles. rustls deprecates it for
        // lacking post-quantum key exchange; aws-lc-rs is a build change.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let cookies = Arc::new(CookieStoreMutex::default());
        // Redirects are followed in `fetch`, which sets the Referer again
        // for every hop; reqwest's own following would put the previous
        // URL there.
        let builder = || {
            reqwest::Client::builder()
                .user_agent(user_agent())
                .redirect(reqwest::redirect::Policy::none())
                .referer(false)
        };
        let client = builder().cookie_provider(cookies.clone()).build()?;
        let anonymous = builder().build()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("ircord-web-net")
            .enable_all()
            .build()?;
        Ok(Self {
            client,
            anonymous,
            cookies,
            runtime,
            next: Mutex::new(1),
            running: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Start `request`; its events go to `events`.
    pub fn start(
        &self,
        request: Request,
        events: impl Fn(NetEvent) + Send + Sync + 'static,
    ) -> RequestId {
        let id = {
            let mut n = self.next.lock().unwrap();
            *n += 1;
            RequestId(*n)
        };
        let client = if request.credentials {
            self.client.clone()
        } else {
            self.anonymous.clone()
        };
        let running = self.running.clone();
        // Held across the spawn, so the task's own `remove` comes after
        // this `insert` however fast it finishes.
        let mut table = self.running.lock().unwrap();
        let task = self.runtime.spawn(async move {
            if let Err(e) = fetch(client, id, request, &events).await {
                events(NetEvent::Failed {
                    id,
                    error: e.to_string(),
                });
            }
            running.lock().unwrap().remove(&id);
        });
        table.insert(id, task.abort_handle());
        id
    }

    /// Stop a request; no more of its events arrive after this returns,
    /// except ones already sent.
    pub fn cancel(&self, id: RequestId) {
        if let Some(h) = self.running.lock().unwrap().remove(&id) {
            h.abort();
        }
    }

    /// `document.cookie` for a document at `url`: the cookies a script may
    /// read (not `HttpOnly`).
    pub fn document_cookie(&self, url: &Url) -> String {
        let store = self.cookies.lock().unwrap();
        store
            .matches(url)
            .into_iter()
            .filter(|c| c.http_only() != Some(true))
            .map(|c| format!("{}={}", c.name(), c.value()))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The `Cookie` header a request to `url` carries: every cookie the jar
    /// holds for it, `HttpOnly` ones included (a `Secure` one only over
    /// HTTPS). For requests the network does not make itself, such as the
    /// system player's for a `<video>`.
    pub fn request_cookie(&self, url: &Url) -> Option<String> {
        let store = self.cookies.lock().unwrap();
        let header = store
            .matches(url)
            .into_iter()
            .map(|c| format!("{}={}", c.name(), c.value()))
            .collect::<Vec<_>>()
            .join("; ");
        (!header.is_empty()).then_some(header)
    }

    /// `document.cookie = value`: scripts may not set `HttpOnly` cookies.
    pub fn set_document_cookie(&self, url: &Url, value: &str) {
        let Ok(cookie) = cookie_store::Cookie::parse(value.to_string(), url) else {
            return;
        };
        if cookie.http_only() == Some(true) {
            return;
        }
        let _ = self.cookies.lock().unwrap().insert(cookie, url);
    }
}

/// The most redirects one request follows, as browsers allow.
const MAX_REDIRECTS: usize = 20;

/// The Referer for a request to `to`.
fn referer(referrer: &Referrer, to: &Url) -> Option<String> {
    match referrer {
        // The embedder is an origin that names the app, not a page anyone
        // visited: it goes with every hop, as YouTube's terms ask.
        Referrer::Embedder => Some(EMBEDDER.to_string()),
        Referrer::Document(from) => referrer_for(from, to),
        Referrer::None => None,
    }
}

async fn fetch(
    client: reqwest::Client,
    id: RequestId,
    request: Request,
    events: &(impl Fn(NetEvent) + Send + Sync),
) -> anyhow::Result<()> {
    let mut method = reqwest::Method::from_bytes(request.method.as_bytes())?;
    let mut url = request.url.clone();
    let mut body = request.body;
    let origin = request.url.origin();
    let mut hops = 0;
    let mut response = loop {
        let mut builder = client.request(method.clone(), url.clone());
        for (k, v) in &request.headers {
            let lower = k.to_ascii_lowercase();
            // The network's own headers, which a page may not set.
            if matches!(
                lower.as_str(),
                "user-agent" | "referer" | "cookie" | "host" | "content-length" | "connection"
            ) {
                continue;
            }
            // A page's credentials do not follow it to another origin.
            if lower == "authorization" && url.origin() != origin {
                continue;
            }
            builder = builder.header(k, v);
        }
        if let Some(r) = referer(&request.referrer, &url) {
            builder = builder.header(reqwest::header::REFERER, r);
        }
        if let Some(b) = &body {
            builder = builder.body(b.clone());
        }
        let response = builder.send().await?;
        let status = response.status();
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|l| l.to_str().ok())
            .and_then(|l| url.join(l).ok());
        let next = match location {
            Some(next) if status.is_redirection() && status != 304 => next,
            _ => break response,
        };
        hops += 1;
        if hops > MAX_REDIRECTS {
            anyhow::bail!("{} redirected too many times", request.url);
        }
        if !matches!(next.scheme(), "http" | "https") {
            anyhow::bail!("{url} redirected to {next}, which is not HTTP");
        }
        // HTML's fetch: 303 turns into GET, and so do 301 and 302 after a
        // POST; 307 and 308 keep the method and body.
        let to_get = (status == 303 && method != reqwest::Method::HEAD)
            || (matches!(status.as_u16(), 301 | 302) && method == reqwest::Method::POST);
        if to_get {
            method = reqwest::Method::GET;
            body = None;
        }
        url = next;
    };
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect();
    events(NetEvent::Head {
        id,
        status: response.status().as_u16(),
        status_text: response
            .status()
            .canonical_reason()
            .unwrap_or("")
            .to_string(),
        url: response.url().clone(),
        headers,
    });
    while let Some(chunk) = response.chunk().await? {
        events(NetEvent::Data {
            id,
            bytes: chunk.to_vec(),
        });
    }
    events(NetEvent::Done { id });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agent_and_platform_name_the_same_machine() {
        let arch = std::env::consts::ARCH;
        if cfg!(target_os = "linux") {
            assert!(user_agent().contains(&platform()), "{}", user_agent());
            assert_eq!(platform(), format!("Linux {arch}"));
        }
        if cfg!(target_os = "macos") && arch == "aarch64" {
            assert!(user_agent().contains("ARM Mac OS X"));
            assert_eq!(platform(), "MacARM");
        }
    }

    #[test]
    fn user_agent_names_the_engine_and_no_browser() {
        let ua = user_agent();
        assert!(ua.contains("IRCordWeb/"));
        for browser in ["Chrome", "Safari", "Firefox", "Edg", "HeadlessChrome"] {
            assert!(!ua.contains(browser), "{ua} names {browser}");
        }
    }

    #[test]
    fn referrer_policy() {
        let page = Url::parse("https://www.youtube.com/embed/x?a=1#t").unwrap();
        let same = Url::parse("https://www.youtube.com/s/player.js").unwrap();
        let other = Url::parse("https://www.google.com/js/th/x.js").unwrap();
        let insecure = Url::parse("http://example.com/").unwrap();
        assert_eq!(
            referrer_for(&page, &same).as_deref(),
            Some("https://www.youtube.com/embed/x?a=1")
        );
        assert_eq!(
            referrer_for(&page, &other).as_deref(),
            Some("https://www.youtube.com/")
        );
        assert_eq!(referrer_for(&page, &insecure), None);
        assert_eq!(Url::parse(EMBEDDER).unwrap().as_str(), EMBEDDER);
    }

    #[test]
    fn document_cookies_hide_http_only() {
        let net = Net::new().unwrap();
        let url = Url::parse("https://www.youtube.com/embed/x").unwrap();
        net.set_document_cookie(&url, "a=1; Path=/");
        net.set_document_cookie(&url, "b=2; HttpOnly");
        net.cookies
            .lock()
            .unwrap()
            .parse("c=3; HttpOnly; Path=/", &url)
            .unwrap();
        assert_eq!(net.document_cookie(&url), "a=1");
    }
}
