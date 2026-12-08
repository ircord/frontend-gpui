//! What `fetch`, `XMLHttpRequest`, `Blob` and `URL.createObjectURL` share:
//! bytes in and out of script, request bodies, header lists, `blob:` URLs,
//! and `fetch()` itself (Fetch Standard, cut to what the player uses).
//!
//! Requests go through [`Host::fetch`], so they carry the engine's own
//! User-Agent and the Referer rules of [`crate::net`]; nothing here adds,
//! removes or rewrites what a page asks for beyond what the standard says a
//! browser does (forbidden request headers are the network's own).
//!
//! CORS: cross-origin answers are read only as `Access-Control-Allow-Origin`
//! allows ([`cors_allows`], [`cors_filter`]); no preflight is sent.
//!
//! Not here: streams (`Response.body` is absent, so the player reads
//! answers whole or through `XMLHttpRequest`), `AbortSignal` (the DOM
//! stream's), `data:` URLs, and the HTTP cache.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use url::Url;

use crate::bindings::generated::iface;
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::net::{NetEvent, Referrer, Request};

// Bytes.

/// The bytes of an `ArrayBuffer` or a view on one (`BufferSource`), copied.
pub fn buffer_bytes(v: Value<'_>) -> Option<Vec<u8>> {
    if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(v) {
        let mut out = vec![0; view.byte_length()];
        view.copy_contents(&mut out);
        return Some(out);
    }
    if let Ok(buf) = v8::Local::<v8::ArrayBuffer>::try_from(v) {
        let store = buf.get_backing_store();
        let len = buf.byte_length();
        let out = match store.data() {
            // Safety: the store holds `len` bytes and lives while `store`
            // does; script cannot run during the copy.
            Some(p) if len > 0 => unsafe {
                std::slice::from_raw_parts(p.as_ptr() as *const u8, len).to_vec()
            },
            _ => Vec::new(),
        };
        return Some(out);
    }
    None
}

pub fn array_buffer<'s>(
    scope: &mut Scope<'s, '_>,
    bytes: Vec<u8>,
) -> v8::Local<'s, v8::ArrayBuffer> {
    if bytes.is_empty() {
        return v8::ArrayBuffer::new(scope, 0);
    }
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    v8::ArrayBuffer::with_backing_store(scope, &store)
}

pub fn uint8_array<'s>(scope: &mut Scope<'s, '_>, bytes: Vec<u8>) -> Result<Value<'s>> {
    let len = bytes.len();
    let buf = array_buffer(scope, bytes);
    v8::Uint8Array::new(scope, buf, 0, len)
        .map(Into::into)
        .ok_or(Error::Thrown)
}

/// UTF-8 decoded as the Encoding Standard's "UTF-8 decode": a leading BOM
/// is dropped, bad sequences become U+FFFD.
pub fn utf8_decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

// Blobs.

/// A `Blob`'s contents; `File`s and slices share the bytes.
#[derive(Clone, Debug, Default)]
pub struct BlobData {
    pub bytes: Rc<Vec<u8>>,
    pub ty: String,
}

/// The blob a value wraps, if it is one.
pub fn blob_of(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Option<BlobData> {
    let r = glue::to_platform(scope, v, iface::Blob, "Blob").ok()?;
    glue::host(scope).object::<BlobData>(r).map(|b| b.clone())
}

pub fn new_blob(scope: &mut Scope<'_, '_>, data: BlobData) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface::Blob, Box::new(data))
}

/// A `type` as `Blob` keeps it: lower case, or empty when it has a
/// character outside U+0020 to U+007E.
pub fn blob_type(t: &str) -> String {
    if t.chars().all(|c| (' '..='~').contains(&c)) {
        t.to_ascii_lowercase()
    } else {
        String::new()
    }
}

/// Keep `child`'s wrapper alive as long as `parent`'s: an object a getter
/// hands out once (`[SameObject]`, a response's headers) must not be freed
/// while its owner is reachable.
pub fn pin(
    scope: &mut Scope<'_, '_>,
    parent: PlatformRef,
    key: &str,
    child: PlatformRef,
) -> Result<()> {
    let p = glue::wrap_platform(scope, parent)?;
    let c = glue::wrap_platform(scope, child)?;
    let name = glue::name(scope, &format!("ircord-web:{key}"));
    let k = v8::Private::for_api(scope, Some(name));
    p.set_private(scope, k, c.into());
    Ok(())
}

// `blob:` URLs.

/// What a `blob:` URL stands for. A media source is kept alive by its
/// wrapper while the URL exists, as in a browser.
pub enum BlobUrl {
    Blob(BlobData),
    MediaSource(PlatformRef, v8::Global<v8::Object>),
}

#[derive(Default)]
pub struct BlobUrls {
    next: u64,
    urls: HashMap<String, BlobUrl>,
}

type Shared<T> = Rc<RefCell<T>>;

/// This page's per-isolate state of type `T`, made on first use. Each
/// is taken down with the page (`Page::drop` through [`drop_state`]).
pub fn slot<T: Default + 'static>(scope: &mut Scope<'_, '_>) -> Shared<T> {
    if let Some(s) = scope.get_slot::<Shared<T>>() {
        return s.clone();
    }
    let s: Shared<T> = Rc::default();
    scope.set_slot(s.clone());
    s
}

/// Drop what [`slot`] made for fetch and media before the isolate goes:
/// it holds handles into it.
pub fn drop_state(isolate: &mut v8::Isolate) {
    isolate.remove_slot::<Shared<BlobUrls>>();
    isolate.remove_slot::<Shared<crate::media::MediaState>>();
}

/// `URL.createObjectURL`: `blob:<origin>/<uuid-like id>`.
pub fn create_object_url(scope: &mut Scope<'_, '_>, what: Value<'_>) -> Result<String> {
    let entry = if let Some(b) = blob_of(scope, what) {
        BlobUrl::Blob(b)
    } else if let Ok(r) = glue::to_platform(scope, what, iface::MediaSource, "URL.createObjectURL")
    {
        let obj = v8::Local::<v8::Object>::try_from(what).map_err(|_| Error::Thrown)?;
        BlobUrl::MediaSource(r, v8::Global::new(scope, obj))
    } else {
        return Err(Error::Type(
            "Failed to execute 'createObjectURL' on 'URL': Overload resolution failed.".into(),
        ));
    };
    let origin = document_url(scope)
        .map(|u| u.origin().ascii_serialization())
        .filter(|o| o != "null")
        .unwrap_or_else(|| "null".into());
    let state = slot::<BlobUrls>(scope);
    let mut s = state.borrow_mut();
    s.next += 1;
    // Unique within the page, which is all a blob URL needs to be; the
    // shape is a UUID's, as pages sometimes parse it.
    let n = s.next;
    let t = glue::host(scope).now_ms() as u64;
    let url = format!(
        "blob:{origin}/{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        t as u32,
        (n >> 16) as u16,
        (n & 0xfff) as u16,
        (t >> 32) as u16 & 0xfff,
        n
    );
    s.urls.insert(url.clone(), entry);
    Ok(url)
}

/// Only the exact URL is revoked, a fragment included, as the web
/// platform tests ask ("Only exact matches should revoke URLs").
pub fn revoke_object_url(scope: &mut Scope<'_, '_>, url: &str) {
    slot::<BlobUrls>(scope).borrow_mut().urls.remove(url);
}

/// The blob a `blob:` URL names (without its fragment).
pub fn blob_for_url(scope: &mut Scope<'_, '_>, url: &str) -> Option<BlobData> {
    let url = url.split('#').next().unwrap_or(url);
    match slot::<BlobUrls>(scope).borrow().urls.get(url) {
        Some(BlobUrl::Blob(b)) => Some(b.clone()),
        _ => None,
    }
}

/// The media source a `blob:` URL names (without its fragment).
pub fn media_source_for_url(scope: &mut Scope<'_, '_>, url: &str) -> Option<PlatformRef> {
    let url = url.split('#').next().unwrap_or(url);
    match slot::<BlobUrls>(scope).borrow().urls.get(url) {
        Some(BlobUrl::MediaSource(r, _)) => Some(*r),
        _ => None,
    }
}

// Headers.

/// A header list: names as given, compared without case.
pub type HeaderList = Vec<(String, String)>;

/// Leading and trailing HTTP whitespace off a value.
pub fn normalize_value(v: &str) -> String {
    v.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
        .to_string()
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

pub fn valid_value(v: &str) -> bool {
    !v.contains(['\0', '\r', '\n'])
}

/// Headers a page may not set on a request: the network sets them, or
/// they would let a page speak for the engine.
pub fn forbidden_request_header(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    const FORBIDDEN: &[&str] = &[
        "accept-charset",
        "accept-encoding",
        "access-control-request-headers",
        "access-control-request-method",
        "connection",
        "content-length",
        "cookie",
        "cookie2",
        "date",
        "dnt",
        "expect",
        "host",
        "keep-alive",
        "origin",
        "referer",
        "set-cookie",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "user-agent",
        "via",
    ];
    FORBIDDEN.contains(&l.as_str()) || l.starts_with("proxy-") || l.starts_with("sec-")
}

/// Response headers script may not read.
pub fn forbidden_response_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("set-cookie") || name.eq_ignore_ascii_case("set-cookie2")
}

/// `get`: the values of `name`, joined with ", ".
pub fn header_get(list: &HeaderList, name: &str) -> Option<String> {
    let values: Vec<&str> = list
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect();
    (!values.is_empty()).then(|| values.join(", "))
}

/// The list as iteration and `getAllResponseHeaders` give it: lower-case
/// names, sorted, values of one name combined (`set-cookie` stays apart).
pub fn sort_and_combine(list: &HeaderList) -> Vec<(String, String)> {
    let mut names: Vec<String> = list.iter().map(|(k, _)| k.to_ascii_lowercase()).collect();
    names.sort();
    names.dedup();
    let mut out = Vec::new();
    for n in names {
        if n == "set-cookie" {
            for (k, v) in list {
                if k.eq_ignore_ascii_case(&n) {
                    out.push((n.clone(), v.clone()));
                }
            }
        } else if let Some(v) = header_get(list, &n) {
            out.push((n, v));
        }
    }
    out
}

// Bodies.

/// A request or response body as script gives it (`BodyInit`), with the
/// `Content-Type` it implies.
pub struct Extracted {
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
}

pub fn extract_body(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Result<Option<Extracted>> {
    if v.is_null_or_undefined() {
        return Ok(None);
    }
    if let Some(b) = blob_of(scope, v) {
        return Ok(Some(Extracted {
            bytes: b.bytes.to_vec(),
            content_type: (!b.ty.is_empty()).then(|| b.ty.clone()),
        }));
    }
    if let Some(bytes) = buffer_bytes(v) {
        return Ok(Some(Extracted {
            bytes,
            content_type: None,
        }));
    }
    if let Ok(r) = glue::to_platform(scope, v, iface::URLSearchParams, "body") {
        let text = crate::bindings::url_search_params::serialize_ref(scope, r);
        return Ok(Some(Extracted {
            bytes: text.into_bytes(),
            content_type: Some("application/x-www-form-urlencoded;charset=UTF-8".into()),
        }));
    }
    if v.is_object() && !v.is_string_object() {
        // FormData, ReadableStream and the rest are not implemented here:
        // say so rather than send "[object FormData]".
        let name = v8::Local::<v8::Object>::try_from(v)
            .ok()
            .map(|o| o.get_constructor_name().to_rust_string_lossy(scope))
            .unwrap_or_default();
        if name != "Object" && name != "String" {
            host_unimplemented(scope, "body of this type");
            return Err(Error::Type(format!(
                "a {name} body is not implemented by this engine"
            )));
        }
    }
    let text = glue::to_string(scope, v)?;
    Ok(Some(Extracted {
        bytes: text.into_bytes(),
        content_type: Some("text/plain;charset=UTF-8".into()),
    }))
}

fn host_unimplemented(scope: &mut Scope<'_, '_>, what: &str) {
    glue::host(scope)
        .diagnostics
        .borrow_mut()
        .unimplemented(what);
}

/// How script reads a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consume {
    ArrayBuffer,
    Blob,
    Bytes,
    Json,
    Text,
}

/// A body that may still be arriving, with the reads waiting for it.
#[derive(Default)]
pub struct BodyState {
    pub bytes: Vec<u8>,
    pub done: bool,
    pub error: Option<String>,
    pub used: bool,
    /// The body's MIME type, for `blob()`.
    pub mime: String,
    pub(crate) waiting: Vec<(v8::Global<v8::PromiseResolver>, Consume)>,
    /// Clones made while the body was arriving: they get what arrives.
    pub(crate) tees: Vec<Body>,
}

pub type Body = Rc<RefCell<BodyState>>;

impl BodyState {
    pub fn complete(bytes: Vec<u8>, mime: String) -> Body {
        Rc::new(RefCell::new(BodyState {
            bytes,
            done: true,
            mime,
            ..Default::default()
        }))
    }
}

/// `text()`, `json()`… on a body: a promise for its contents, now if it is
/// all there, else when it is.
pub fn consume<'s>(scope: &mut Scope<'s, '_>, body: &Body, how: Consume) -> Result<Value<'s>> {
    let resolver = v8::PromiseResolver::new(scope).ok_or(Error::Thrown)?;
    let promise = resolver.get_promise(scope);
    let used = std::mem::replace(&mut body.borrow_mut().used, true);
    if used {
        let e = type_error(
            scope,
            "Failed to execute on 'Response': body stream already read",
        );
        resolver.reject(scope, e);
        return Ok(promise.into());
    }
    let ready = {
        let b = body.borrow();
        b.done || b.error.is_some()
    };
    if ready {
        settle(scope, body, resolver, how);
    } else {
        let g = v8::Global::new(scope, resolver);
        body.borrow_mut().waiting.push((g, how));
    }
    Ok(promise.into())
}

fn type_error<'s>(scope: &mut Scope<'s, '_>, msg: &str) -> Value<'s> {
    let m = glue::string(scope, msg);
    v8::Exception::type_error(scope, m)
}

fn settle(
    scope: &mut Scope<'_, '_>,
    body: &Body,
    resolver: v8::Local<v8::PromiseResolver>,
    how: Consume,
) {
    let (bytes, mime, error) = {
        let mut b = body.borrow_mut();
        (
            std::mem::take(&mut b.bytes),
            b.mime.clone(),
            b.error.clone(),
        )
    };
    if let Some(e) = error {
        let e = type_error(scope, &format!("Failed to fetch: {e}"));
        resolver.reject(scope, e);
        return;
    }
    let value: Option<Value> = match how {
        Consume::ArrayBuffer => Some(array_buffer(scope, bytes).into()),
        Consume::Bytes => uint8_array(scope, bytes).ok(),
        Consume::Text => Some(glue::string(scope, &utf8_decode(&bytes)).into()),
        Consume::Blob => {
            let r = new_blob(
                scope,
                BlobData {
                    bytes: Rc::new(bytes),
                    ty: blob_type(&mime),
                },
            );
            glue::ToJs::to_js(r, scope).ok()
        }
        Consume::Json => {
            v8::tc_scope!(let tc, scope);
            let text = glue::string(tc, &utf8_decode(&bytes));
            match v8::json::parse(tc, text) {
                Some(v) => {
                    let v = v8::Local::new(tc, v);
                    resolver.resolve(tc, v);
                }
                None => {
                    let e = tc.exception().unwrap_or_else(|| v8::undefined(tc).into());
                    tc.reset();
                    resolver.reject(tc, e);
                }
            }
            return;
        }
    };
    match value {
        Some(v) => resolver.resolve(scope, v),
        None => resolver.reject(scope, v8::undefined(scope).into()),
    };
}

/// Let `copy` (a clone's body) receive what still arrives for `body`.
pub fn tee(body: &Body, copy: &Body) {
    body.borrow_mut().tees.push(copy.clone());
}

/// More of the body arrived.
pub fn push_body(body: &Body, bytes: &[u8]) {
    let tees = {
        let mut b = body.borrow_mut();
        b.bytes.extend_from_slice(bytes);
        b.tees.clone()
    };
    for t in tees {
        push_body(&t, bytes);
    }
}

/// The body arrived in full, or failed with `error`: answer the reads
/// waiting for it.
pub fn end_body(scope: &mut Scope<'_, '_>, body: &Body, error: Option<String>) {
    let (waiting, tees) = {
        let mut b = body.borrow_mut();
        b.done = true;
        b.error = error.clone();
        (std::mem::take(&mut b.waiting), std::mem::take(&mut b.tees))
    };
    for (g, how) in waiting {
        let r = v8::Local::new(scope, &g);
        settle(scope, body, r, how);
    }
    for t in tees {
        end_body(scope, &t, error.clone());
    }
}

// The request side.

/// The URL of the document of the current realm.
pub fn document_url(scope: &mut Scope<'_, '_>) -> Option<Url> {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    document_url_of(&host, realm)
}

pub fn document_url_of(host: &Host, realm: RealmId) -> Option<Url> {
    let doc = host.document_of(realm);
    host.dom
        .borrow()
        .document_data(doc)
        .and_then(|d| d.url.clone())
}

/// Parse `url` against the current document's URL.
pub fn parse_url(scope: &mut Scope<'_, '_>, url: &str) -> Option<Url> {
    match document_url(scope) {
        Some(base) => base.join(url).ok(),
        None => Url::parse(url).ok(),
    }
}

/// `credentials` in the fetch sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Credentials {
    Omit,
    SameOrigin,
    Include,
}

impl Credentials {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "omit" => Some(Self::Omit),
            "same-origin" => Some(Self::SameOrigin),
            "include" => Some(Self::Include),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Omit => "omit",
            Self::SameOrigin => "same-origin",
            Self::Include => "include",
        }
    }

    /// Whether a request to `url` from a document at `from` sends and keeps
    /// cookies.
    pub fn applies(self, from: Option<&Url>, url: &Url) -> bool {
        match self {
            Self::Omit => false,
            Self::Include => true,
            Self::SameOrigin => from.is_some_and(|f| f.origin() == url.origin()),
        }
    }
}

/// What a script request asks for, before it goes to the network.
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub method: String,
    pub url: Url,
    pub headers: HeaderList,
    pub body: Option<Vec<u8>>,
    pub credentials: Credentials,
    /// `no-referrer` and friends: the engine sends the document's URL under
    /// its default policy unless the page asks for none.
    pub no_referrer: bool,
    /// A CORS request (fetch other than `no-cors`, XMLHttpRequest, media
    /// with `crossorigin`): it names its origin when it leaves it.
    pub cors: bool,
}

/// Normalize a method: the standard's six are upper-cased.
pub fn normalize_method(m: &str) -> Result<String> {
    if !valid_name(m) {
        return Err(Error::Type(format!("'{m}' is not a valid HTTP method.")));
    }
    let upper = m.to_ascii_uppercase();
    if matches!(upper.as_str(), "CONNECT" | "TRACE" | "TRACK") {
        return Err(Error::Type(format!("'{m}' HTTP method is unsupported.")));
    }
    Ok(
        if matches!(
            upper.as_str(),
            "DELETE" | "GET" | "HEAD" | "OPTIONS" | "POST" | "PUT"
        ) {
            upper
        } else {
            m.to_string()
        },
    )
}

/// What happens to a request, for whoever started it.
pub enum Answer {
    Head {
        status: u16,
        status_text: String,
        url: Url,
        redirected: bool,
        headers: HeaderList,
    },
    Data(Vec<u8>),
    Done,
    Failed(String),
}

pub type AnswerFn = Box<dyn for<'s, 'i> FnMut(&mut v8::PinScope<'s, 'i>, Answer)>;

/// Start `req` from `realm`. A `blob:` URL is answered from the page's own
/// blobs, on the event loop like any answer; everything else goes to the
/// network. Returns the network's request id, if it went there.
pub fn start(
    scope: &mut Scope<'_, '_>,
    realm: RealmId,
    req: Outgoing,
    mut on: AnswerFn,
) -> Option<crate::net::RequestId> {
    let host = glue::host(scope);
    if req.url.scheme() == "blob" {
        let blob = blob_for_url(scope, req.url.as_str());
        let url = req.url.clone();
        let method = req.method.clone();
        host.queue_task(
            realm,
            Box::new(move |scope| match blob {
                Some(b) if method == "GET" => {
                    let mut headers = vec![("Content-Length".into(), b.bytes.len().to_string())];
                    if !b.ty.is_empty() {
                        headers.push(("Content-Type".into(), b.ty.clone()));
                    }
                    on(
                        scope,
                        Answer::Head {
                            status: 200,
                            status_text: "OK".into(),
                            url,
                            redirected: false,
                            headers,
                        },
                    );
                    on(scope, Answer::Data(b.bytes.to_vec()));
                    on(scope, Answer::Done);
                }
                _ => on(scope, Answer::Failed(format!("{url} names no blob"))),
            }),
        );
        return None;
    }
    if !matches!(req.url.scheme(), "http" | "https") {
        let url = req.url.clone();
        host.queue_task(
            realm,
            Box::new(move |scope| {
                on(
                    scope,
                    Answer::Failed(format!("{url}: scheme not fetched by this engine")),
                )
            }),
        );
        return None;
    }
    let from = document_url_of(&host, realm);
    let credentials = req.credentials.applies(from.as_ref(), &req.url);
    let referrer = match (&from, req.no_referrer) {
        (Some(f), false) => Referrer::Document(f.clone()),
        _ => Referrer::None,
    };
    let mut headers: HeaderList = req
        .headers
        .into_iter()
        .filter(|(k, _)| !forbidden_request_header(k))
        .collect();
    // The engine's own `Accept` default for script requests, as browsers
    // send.
    if header_get(&headers, "accept").is_none() {
        headers.push(("Accept".into(), "*/*".into()));
    }
    // A CORS request leaving the page's origin, and any request other
    // than GET or HEAD, names the page's origin, as Fetch says; the
    // embedder stays in the Referer of the top-level load.
    let cross = from.as_ref().is_none_or(|f| f.origin() != req.url.origin());
    if let Some(f) = &from
        && f.origin().is_tuple()
        && ((req.cors && cross) || (req.method != "GET" && req.method != "HEAD"))
    {
        headers.push(("Origin".into(), f.origin().ascii_serialization()));
    }
    let asked = req.url.clone();
    let request = Request {
        method: req.method,
        url: req.url,
        headers,
        body: req.body,
        referrer,
        credentials,
    };
    let id = host.fetch(
        realm,
        request,
        Box::new(move |scope, event| match event {
            NetEvent::Head {
                status,
                status_text,
                url,
                headers,
                ..
            } => {
                let redirected = url != asked;
                on(
                    scope,
                    Answer::Head {
                        status,
                        status_text,
                        url,
                        redirected,
                        headers,
                    },
                )
            }
            NetEvent::Data { bytes, .. } => on(scope, Answer::Data(bytes)),
            NetEvent::Done { .. } => on(scope, Answer::Done),
            NetEvent::Failed { error, .. } => on(scope, Answer::Failed(error)),
        }),
    );
    Some(id)
}

/// The MIME type of a header list's `Content-Type`, lower case, without
/// parameters.
pub fn essence(headers: &HeaderList) -> String {
    header_get(headers, "content-type")
        .and_then(|v| v.split(';').next().map(|s| s.trim().to_ascii_lowercase()))
        .unwrap_or_default()
}

// CORS, on the answer's side.

/// Whether a cross-origin answer lets the page at `origin` read it: its
/// `Access-Control-Allow-Origin` names the origin (or `*` without
/// credentials), and with credentials `Access-Control-Allow-Credentials`
/// is `true`. Preflight requests are not made.
pub fn cors_allows(headers: &HeaderList, origin: &str, credentials: bool) -> bool {
    let Some(allow) = header_get(headers, "access-control-allow-origin") else {
        return false;
    };
    let allow = allow.trim();
    if allow == "*" {
        return !credentials;
    }
    allow == origin
        && (!credentials
            || header_get(headers, "access-control-allow-credentials")
                .is_some_and(|v| v.trim() == "true"))
}

/// What script may read of a cross-origin answer's headers: the safelisted
/// ones and those it exposes.
pub fn cors_filter(headers: &HeaderList, credentials: bool) -> HeaderList {
    const SAFE: &[&str] = &[
        "cache-control",
        "content-language",
        "content-length",
        "content-type",
        "expires",
        "last-modified",
        "pragma",
    ];
    let exposed: Vec<String> = header_get(headers, "access-control-expose-headers")
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let all = !credentials && exposed.iter().any(|e| e == "*");
    headers
        .iter()
        .filter(|(k, _)| !forbidden_response_header(k))
        .filter(|(k, _)| {
            let l = k.to_ascii_lowercase();
            all || SAFE.contains(&l.as_str()) || exposed.contains(&l)
        })
        .cloned()
        .collect()
}

// Engine timers.

/// What an engine timer calls: its realm's scope and the number it was set
/// with.
pub type NativeTimer = for<'s, 'i> fn(&mut v8::PinScope<'s, 'i>, u32);

thread_local! {
    static NATIVE: RefCell<Vec<NativeTimer>> = const { RefCell::new(Vec::new()) };
}

fn native_timer_callback<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue<'s, v8::Value>,
) {
    let Ok(data) = v8::Local::<v8::Array>::try_from(args.data()) else {
        return;
    };
    let get = |scope: &mut v8::PinScope<'s, '_>, i| {
        data.get_index(scope, i)
            .and_then(|v| v.uint32_value(scope))
            .unwrap_or(0)
    };
    let which = get(scope, 0) as usize;
    let arg = get(scope, 1);
    if let Some(f) = NATIVE.with(|n| n.borrow().get(which).copied()) {
        f(scope, arg);
    }
}

/// Run `f(scope, arg)` in `realm` after `delay` (and every `delay` after
/// that when `repeat`), on the page's own timer list, so a navigation
/// drops it like any timer. Returns the timer's id.
pub fn set_native_timer(
    scope: &mut Scope<'_, '_>,
    realm: RealmId,
    delay: std::time::Duration,
    repeat: bool,
    f: NativeTimer,
    arg: u32,
) -> Result<i32> {
    let which = NATIVE.with(|n| {
        let mut n = n.borrow_mut();
        match n.iter().position(|g| std::ptr::fn_addr_eq(*g, f)) {
            Some(i) => i,
            None => {
                n.push(f);
                n.len() - 1
            }
        }
    });
    let a = v8::Integer::new_from_unsigned(scope, which as u32);
    let b = v8::Integer::new_from_unsigned(scope, arg);
    let data = v8::Array::new_with_elements(scope, &[a.into(), b.into()]);
    let func = v8::Function::builder(native_timer_callback)
        .data(data.into())
        .build(scope)
        .ok_or(Error::Thrown)?;
    let host = glue::host(scope);
    let mut timers = host.timers.borrow_mut();
    timers.next_id += 1;
    let id = timers.next_id;
    timers.timers.insert(
        id,
        crate::host::Timer {
            realm,
            due: std::time::Instant::now() + delay,
            repeat: repeat.then_some(delay.max(std::time::Duration::from_millis(1))),
            callback: Rc::new(crate::host::TimerCallback::Function(v8::Global::new(
                scope, func,
            ))),
            args: Rc::new(Vec::new()),
            nesting: 0,
        },
    );
    Ok(id)
}

pub fn clear_timer(host: &Host, id: i32) {
    host.timers.borrow_mut().timers.remove(&id);
}

pub fn timer_alive(host: &Host, id: i32) -> bool {
    host.timers.borrow().timers.contains_key(&id)
}
