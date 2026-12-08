//! `Request`, and `fetch()` itself (`WindowOrWorkerGlobalScope.fetch`,
//! which `window.rs` hands here).

use std::cell::RefCell;
use std::rc::Rc;

use url::Url;

use super::Impl;
use super::generated::*;
use super::headers::{self, Guard};
use super::response::{self, ResponseData};
use crate::fetch::{self, Answer, Body, BodyState, Consume, Credentials, HeaderList, Outgoing};
use crate::host::RealmId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

#[derive(Clone)]
pub(crate) struct RequestData {
    pub method: String,
    pub url: Url,
    pub headers: Rc<RefCell<HeaderList>>,
    pub headers_obj: Option<PlatformRef>,
    pub body: Option<Body>,
    pub credentials: Credentials,
    pub mode: String,
    pub cache: String,
    pub redirect: String,
    pub referrer: String,
    pub referrer_policy: String,
    pub integrity: String,
    pub keepalive: bool,
}

fn get<'s>(
    scope: &mut Scope<'s, '_>,
    obj: Option<v8::Local<'s, v8::Object>>,
    key: &str,
) -> Result<Option<Value<'s>>> {
    let Some(obj) = obj else { return Ok(None) };
    let k = glue::name(scope, key);
    let v = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
    Ok((!v.is_undefined()).then_some(v))
}

fn get_string<'s>(
    scope: &mut Scope<'s, '_>,
    obj: Option<v8::Local<'s, v8::Object>>,
    key: &str,
) -> Result<Option<String>> {
    match get(scope, obj, key)? {
        Some(v) => Ok(Some(glue::to_string(scope, v)?)),
        None => Ok(None),
    }
}

/// The request `new Request(input, init)` and `fetch(input, init)` make.
pub(crate) fn make_request<'s>(
    scope: &mut Scope<'s, '_>,
    input: Value<'s>,
    init: Value<'s>,
) -> Result<RequestData> {
    let mut req = if let Ok(r) = glue::to_platform(scope, input, iface::Request, "Request") {
        let host = glue::host(scope);
        let r = host
            .object::<RequestData>(r)
            .map(|d| d.clone())
            .ok_or(Error::Thrown)?;
        if r.body.as_ref().is_some_and(|b| b.borrow().used) {
            return Err(Error::Type(
                "Failed to construct 'Request': Cannot construct a Request with a Request object that has already been used.".into(),
            ));
        }
        RequestData {
            headers: Rc::new(RefCell::new(r.headers.borrow().clone())),
            headers_obj: None,
            ..r
        }
    } else {
        let s = glue::to_string(scope, input)?;
        let url = fetch::parse_url(scope, &s).ok_or_else(|| {
            Error::Type(format!("Failed to construct 'Request': Invalid URL '{s}'"))
        })?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Error::Type(
                "Failed to construct 'Request': Request cannot be constructed from a URL that includes credentials".into(),
            ));
        }
        RequestData {
            method: "GET".into(),
            url,
            headers: Rc::default(),
            headers_obj: None,
            body: None,
            credentials: Credentials::SameOrigin,
            mode: "cors".into(),
            cache: "default".into(),
            redirect: "follow".into(),
            referrer: "about:client".into(),
            referrer_policy: String::new(),
            integrity: String::new(),
            keepalive: false,
        }
    };
    let init = v8::Local::<v8::Object>::try_from(init).ok();
    if let Some(m) = get_string(scope, init, "method")? {
        req.method = fetch::normalize_method(&m)?;
    }
    if let Some(c) = get_string(scope, init, "credentials")? {
        req.credentials = Credentials::parse(&c).ok_or_else(|| {
            Error::Type(format!(
                "Failed to construct 'Request': '{c}' is not a valid credentials mode."
            ))
        })?;
    }
    if let Some(m) = get_string(scope, init, "mode")? {
        if m == "navigate" {
            return Err(Error::Type("Failed to construct 'Request': Cannot construct a Request with a RequestInit whose mode member is set as 'navigate'.".into()));
        }
        req.mode = one_of(m, "RequestMode", &["same-origin", "no-cors", "cors"])?;
    }
    for (key, slot, ty, values) in [
        ("cache", &mut req.cache, "RequestCache", CACHE),
        ("redirect", &mut req.redirect, "RequestRedirect", REDIRECT),
        (
            "referrerPolicy",
            &mut req.referrer_policy,
            "ReferrerPolicy",
            POLICY,
        ),
    ] {
        if let Some(v) = get_string(scope, init, key)? {
            *slot = one_of(v, ty, values)?;
        }
    }
    for (key, slot) in [
        ("referrer", &mut req.referrer),
        ("integrity", &mut req.integrity),
    ] {
        if let Some(v) = get_string(scope, init, key)? {
            *slot = v;
        }
    }
    if let Some(k) = get(scope, init, "keepalive")? {
        req.keepalive = k.boolean_value(scope);
    }
    // What the engine keeps on the request but does not act on.
    let ignored = [
        ("RequestInit.cache", req.cache != "default"),
        ("RequestInit.redirect", req.redirect != "follow"),
        ("RequestInit.referrer", req.referrer != "about:client"),
        (
            "RequestInit.referrerPolicy",
            !req.referrer_policy.is_empty(),
        ),
        ("RequestInit.integrity", !req.integrity.is_empty()),
        ("RequestInit.keepalive", req.keepalive),
    ];
    for (what, set) in ignored {
        if set {
            glue::host(scope)
                .diagnostics
                .borrow_mut()
                .unimplemented(what);
        }
    }
    if let Some(h) = get(scope, init, "headers")? {
        let pairs = headers::headers_init(scope, h)?;
        let mut list = Vec::new();
        for (k, v) in pairs {
            headers::append(&mut list, Guard::Request, &k, &v)?;
        }
        *req.headers.borrow_mut() = list;
    }
    if let Some(b) = get(scope, init, "body")? {
        if matches!(req.method.as_str(), "GET" | "HEAD") && !b.is_null() {
            return Err(Error::Type(
                "Failed to construct 'Request': Request with GET/HEAD method cannot have body."
                    .into(),
            ));
        }
        req.body = match fetch::extract_body(scope, b)? {
            Some(e) => {
                if let Some(ct) = e.content_type
                    && fetch::header_get(&req.headers.borrow(), "content-type").is_none()
                {
                    req.headers.borrow_mut().push(("Content-Type".into(), ct));
                }
                Some(BodyState::complete(e.bytes, String::new()))
            }
            None => None,
        };
    }
    Ok(req)
}

fn data(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<RequestData> {
    glue::host(scope)
        .object::<RequestData>(this)
        .map(|d| d.clone())
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

fn read<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, how: Consume) -> Result<Value<'s>> {
    let body = data(scope, this)?.body;
    let body = match body {
        Some(b) => b,
        None => {
            // A request without a body reads as empty, once.
            let b = BodyState::complete(Vec::new(), String::new());
            if let Some(mut d) = glue::host(scope).object_mut::<RequestData>(this) {
                d.body = Some(b.clone());
            }
            b
        }
    };
    if body.borrow().mime.is_empty() {
        let host = glue::host(scope);
        let mime = host
            .object::<RequestData>(this)
            .and_then(|d| fetch::header_get(&d.headers.borrow(), "content-type"))
            .unwrap_or_default();
        body.borrow_mut().mime = mime;
    }
    fetch::consume(scope, &body, how)
}

/// `fetch(input, init)`: a promise for the answer's head; its body keeps
/// arriving into the `Response`.
const CACHE: &[&str] = &[
    "default",
    "no-store",
    "reload",
    "no-cache",
    "force-cache",
    "only-if-cached",
];
const REDIRECT: &[&str] = &["follow", "error", "manual"];
const POLICY: &[&str] = &[
    "",
    "no-referrer",
    "no-referrer-when-downgrade",
    "same-origin",
    "origin",
    "strict-origin",
    "origin-when-cross-origin",
    "strict-origin-when-cross-origin",
    "unsafe-url",
];

/// A member of an IDL enum, or the TypeError a browser throws.
fn one_of(v: String, ty: &str, values: &[&str]) -> Result<String> {
    if values.contains(&v.as_str()) {
        Ok(v)
    } else {
        Err(Error::Type(format!(
            "Failed to construct 'Request': The provided value '{v}' is not a valid enum value of type {ty}."
        )))
    }
}

pub(crate) fn fetch<'s>(
    scope: &mut Scope<'s, '_>,
    realm: RealmId,
    input: Value<'s>,
    init: Value<'s>,
) -> Result<Value<'s>> {
    let resolver = v8::PromiseResolver::new(scope).ok_or(Error::Thrown)?;
    let promise = resolver.get_promise(scope);
    let req = match make_request(scope, input, init) {
        Ok(r) => r,
        Err(e) => {
            let msg = match e {
                Error::Type(m) => m.replace("construct 'Request'", "execute 'fetch' on 'Window'"),
                Error::Unimplemented(w) => format!("{w} is not implemented by this engine"),
                _ => return Err(e),
            };
            let m = glue::string(scope, &msg);
            let ex = v8::Exception::type_error(scope, m);
            resolver.reject(scope, ex);
            return Ok(promise.into());
        }
    };
    if let Some(b) = &req.body {
        b.borrow_mut().used = true;
    }
    let host = glue::host(scope);
    let from = fetch::document_url_of(&host, realm);
    let cross = from.as_ref().is_none_or(|f| f.origin() != req.url.origin());
    let mode = req.mode.clone();
    if mode == "same-origin" && cross && req.url.scheme() != "blob" {
        let m = glue::string(scope, "Failed to fetch");
        let ex = v8::Exception::type_error(scope, m);
        resolver.reject(scope, ex);
        return Ok(promise.into());
    }
    let credentials = req.credentials;
    let with_credentials = credentials.applies(from.as_ref(), &req.url);
    let origin = from
        .as_ref()
        .map(|f| f.origin().ascii_serialization())
        .unwrap_or_else(|| "null".into());
    let out = Outgoing {
        method: req.method.clone(),
        url: req.url.clone(),
        headers: req.headers.borrow().clone(),
        body: req.body.as_ref().map(|b| b.borrow().bytes.clone()),
        credentials,
        no_referrer: req.referrer.is_empty() || req.referrer_policy == "no-referrer",
        cors: req.mode != "no-cors",
    };
    let pending = Rc::new(RefCell::new(Some(v8::Global::new(scope, resolver))));
    let body: Rc<RefCell<Option<Body>>> = Rc::default();
    let reject = |scope: &mut Scope<'_, '_>,
                  pending: &Rc<RefCell<Option<v8::Global<v8::PromiseResolver>>>>,
                  msg: &str| {
        if let Some(r) = pending.borrow_mut().take() {
            let r = v8::Local::new(scope, &r);
            let m = glue::string(scope, msg);
            let ex = v8::Exception::type_error(scope, m);
            r.reject(scope, ex);
        }
    };
    let is_blob = req.url.scheme() == "blob";
    let id_cell: Rc<std::cell::Cell<Option<crate::net::RequestId>>> = Rc::default();
    let own_id = id_cell.clone();
    let id = fetch::start(
        scope,
        realm,
        out,
        Box::new(move |scope, answer| match answer {
            Answer::Head {
                status,
                status_text,
                url,
                redirected,
                headers,
            } => {
                if cross
                    && !is_blob
                    && mode != "no-cors"
                    && !fetch::cors_allows(&headers, &origin, with_credentials)
                {
                    if let Some(id) = own_id.get() {
                        glue::host(scope).cancel(id);
                    }
                    log::debug!("fetch: {url} does not allow {origin} to read it");
                    reject(scope, &pending, "Failed to fetch");
                    return;
                }
                let opaque = cross && !is_blob && mode == "no-cors";
                let (ty, list, status, status_text) = if opaque {
                    ("opaque", Vec::new(), 0, String::new())
                } else if cross && !is_blob {
                    (
                        "cors",
                        fetch::cors_filter(&headers, with_credentials),
                        status,
                        status_text,
                    )
                } else {
                    let list = headers
                        .into_iter()
                        .filter(|(k, _)| !fetch::forbidden_response_header(k))
                        .collect();
                    ("basic", list, status, status_text)
                };
                let mime = fetch::essence(&list);
                let b: Body = Rc::new(RefCell::new(BodyState {
                    mime,
                    // An opaque answer's body is not script's to read.
                    done: opaque,
                    ..Default::default()
                }));
                *body.borrow_mut() = (!opaque).then(|| b.clone());
                let r = response::new_response(
                    scope,
                    ResponseData {
                        ty: ty.into(),
                        url: if opaque {
                            String::new()
                        } else {
                            url.to_string()
                        },
                        redirected,
                        status,
                        status_text,
                        headers: Rc::new(RefCell::new(list)),
                        headers_obj: None,
                        guard: Guard::Immutable,
                        body: b,
                    },
                );
                if let Some(p) = pending.borrow_mut().take() {
                    let p = v8::Local::new(scope, &p);
                    if let Ok(v) = glue::ToJs::to_js(r, scope) {
                        p.resolve(scope, v);
                    }
                }
            }
            Answer::Data(bytes) => {
                if let Some(b) = body.borrow().as_ref() {
                    fetch::push_body(b, &bytes);
                }
            }
            Answer::Done => {
                let b = body.borrow_mut().take();
                if let Some(b) = b {
                    fetch::end_body(scope, &b, None);
                }
            }
            Answer::Failed(e) => {
                log::debug!("fetch failed: {e}");
                reject(scope, &pending, "Failed to fetch");
                let b = body.borrow_mut().take();
                if let Some(b) = b {
                    fetch::end_body(scope, &b, Some(e));
                }
            }
        }),
    );
    id_cell.set(id);
    Ok(promise.into())
}

impl RequestImpl for Impl {
    fn construct<'s>(
        scope: &mut Scope<'s, '_>,
        input: Value<'s>,
        init: Value<'s>,
    ) -> Result<PlatformRef> {
        let req = make_request(scope, input, init)?;
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::Request, Box::new(req)))
    }

    fn get_method(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.method)
    }

    fn get_url(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.url.to_string())
    }

    fn get_headers(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let d = data(scope, this)?;
        if let Some(h) = d.headers_obj {
            return Ok(h);
        }
        let h = headers::new_headers(scope, d.headers.clone(), Guard::Request);
        if let Some(mut d) = glue::host(scope).object_mut::<RequestData>(this) {
            d.headers_obj = Some(h);
        }
        fetch::pin(scope, this, "headers", h)?;
        Ok(h)
    }

    fn get_destination(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<String> {
        Ok(String::new())
    }

    fn get_referrer(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.referrer)
    }

    fn get_referrer_policy(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.referrer_policy)
    }

    fn get_mode(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.mode)
    }

    fn get_credentials(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.credentials.as_str().into())
    }

    fn get_cache(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.cache)
    }

    fn get_redirect(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.redirect)
    }

    fn get_integrity(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.integrity)
    }

    fn get_keepalive(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        Ok(data(scope, this)?.keepalive)
    }

    fn clone(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let d = data(scope, this)?;
        if d.body.as_ref().is_some_and(|b| b.borrow().used) {
            return Err(Error::Type(
                "Failed to execute 'clone' on 'Request': Request body is already used".into(),
            ));
        }
        let copy = RequestData {
            headers: Rc::new(RefCell::new(d.headers.borrow().clone())),
            headers_obj: None,
            body: d.body.as_ref().map(|b| {
                let b = b.borrow();
                BodyState::complete(b.bytes.clone(), b.mime.clone())
            }),
            ..d
        };
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::Request, Box::new(copy)))
    }

    fn get_body_used(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        Ok(data(scope, this)?.body.is_some_and(|b| b.borrow().used))
    }

    fn array_buffer<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        read(scope, this, Consume::ArrayBuffer)
    }

    fn blob<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        read(scope, this, Consume::Blob)
    }

    fn bytes<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        read(scope, this, Consume::Bytes)
    }

    fn json<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        read(scope, this, Consume::Json)
    }

    fn text<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        read(scope, this, Consume::Text)
    }
}
