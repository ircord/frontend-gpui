//! `XMLHttpRequest`, asynchronous only. Through the same network as
//! `fetch` (`fetch::start`); the object stays alive while its request runs,
//! as in a browser, even when script keeps no reference to it.

use std::rc::Rc;
use std::time::Duration;

use url::Url;

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use super::progress_event;
use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::fetch::{self, Answer, BlobData, Credentials, HeaderList, Outgoing};
use crate::js::glue::{self, Args, Error, PlatformRef, Result, Scope, ToJs, Value};
use crate::net::RequestId;

const UNSENT: u16 = 0;
const OPENED: u16 = 1;
const HEADERS_RECEIVED: u16 = 2;
const LOADING: u16 = 3;
const DONE: u16 = 4;

#[derive(Default)]
pub(crate) struct XhrData {
    state: u16,
    send: bool,
    method: String,
    url: Option<Url>,
    headers: HeaderList,
    timeout: u32,
    with_credentials: bool,
    upload: Option<PlatformRef>,
    upload_listened: bool,
    response_type: String,
    override_mime: Option<String>,
    status: u16,
    status_text: String,
    response_url: String,
    response_headers: HeaderList,
    bytes: Vec<u8>,
    total: Option<u64>,
    /// The request failed (network error, abort, timeout): the response
    /// reads as empty.
    failed: bool,
    request: Option<RequestId>,
    timer: Option<i32>,
    /// Bumped whenever the request in flight is given up: answers for an
    /// older one find a different number.
    generation: u32,
    /// The value `response` gave, kept so it gives the same object again.
    response: Option<v8::Global<v8::Value>>,
    last_progress: f64,
}

fn with<R>(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&mut XhrData) -> R,
) -> Result<R> {
    let host = glue::host(scope);
    let mut d = host
        .object_mut::<XhrData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&mut d))
}

fn invalid_state(what: &str) -> Error {
    Error::Dom(
        "InvalidStateError",
        format!(
            "Failed to execute '{what}' on 'XMLHttpRequest': The object's state must be OPENED."
        ),
    )
}

fn fire(scope: &mut Scope<'_, '_>, this: PlatformRef, ty: &str) {
    events::fire(scope, Target::from_platform(this), ty, false, false);
}

/// Stop the request in flight, if any; its answers are ignored from now.
fn terminate(scope: &mut Scope<'_, '_>, this: PlatformRef) {
    let host = glue::host(scope);
    let (request, timer) = with(scope, this, |d| {
        d.generation = d.generation.wrapping_add(1);
        (d.request.take(), d.timer.take())
    })
    .unwrap_or((None, None));
    if let Some(r) = request {
        host.cancel(r);
    }
    if let Some(t) = timer {
        fetch::clear_timer(&host, t);
    }
}

/// The "request error steps": `ty` is `error`, `abort` or `timeout`.
fn request_error(scope: &mut Scope<'_, '_>, this: PlatformRef, ty: &str) {
    let upload = with(scope, this, |d| {
        d.state = DONE;
        d.send = false;
        d.failed = true;
        d.response = None;
        d.bytes.clear();
        d.response_headers.clear();
        d.status = 0;
        d.status_text.clear();
        d.upload.filter(|_| d.upload_listened)
    })
    .unwrap_or(None);
    fire(scope, this, "readystatechange");
    if let Some(u) = upload {
        let t = Target::from_platform(u);
        progress_event::fire(scope, t, ty, 0, Some(0));
        progress_event::fire(scope, t, "loadend", 0, Some(0));
    }
    let t = Target::from_platform(this);
    progress_event::fire(scope, t, ty, 0, Some(0));
    progress_event::fire(scope, t, "loadend", 0, Some(0));
}

fn on_timeout(scope: &mut v8::PinScope<'_, '_>, id: u32) {
    let host = glue::host(scope);
    let iface = host
        .objects
        .borrow()
        .get(id as usize)
        .and_then(|o| o.as_ref().map(|o| o.iface));
    if iface != Some(iface::XMLHttpRequest) {
        return;
    }
    let this = PlatformRef {
        iface: iface::XMLHttpRequest,
        id,
    };
    let running = with(scope, this, |d| d.send && d.state != DONE).unwrap_or(false);
    if running {
        with(scope, this, |d| d.timer = None).ok();
        terminate(scope, this);
        request_error(scope, this, "timeout");
    }
}

fn text(d: &XhrData) -> String {
    // The charset is UTF-8 unless a page overrides the type with another,
    // which the player does not; other charsets decode as UTF-8 too.
    fetch::utf8_decode(&d.bytes)
}

impl XMLHttpRequestImpl for Impl {
    handlers!(Target::from_platform, PlatformRef;
        get_onreadystatechange set_onreadystatechange "readystatechange",
    );

    fn construct(scope: &mut Scope<'_, '_>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::XMLHttpRequest, Box::new(XhrData::default())))
    }

    fn get_ready_state(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |d| d.state as u32)
    }

    fn open<'s>(
        scope: &mut Scope<'s, '_>,
        this: PlatformRef,
        args: &Args<'s>,
    ) -> Result<Value<'s>> {
        glue::require_args(args, 2, "XMLHttpRequest.open")?;
        let method = glue::to_string(scope, args.get(0))?;
        let url = glue::to_string(scope, args.get(1))?;
        if args.length() >= 3 && !args.get(2).boolean_value(scope) {
            glue::host(scope)
                .diagnostics
                .borrow_mut()
                .unimplemented("XMLHttpRequest synchronous");
            return Err(Error::Dom(
                "NotSupportedError",
                "Failed to execute 'open' on 'XMLHttpRequest': synchronous requests are not supported by this engine.".into(),
            ));
        }
        let method = fetch::normalize_method(&method).map_err(|_| {
            Error::Dom("SyntaxError", format!("Failed to execute 'open' on 'XMLHttpRequest': '{method}' is not a valid HTTP method."))
        })?;
        let mut parsed = fetch::parse_url(scope, &url).ok_or_else(|| {
            Error::Dom(
                "SyntaxError",
                format!("Failed to execute 'open' on 'XMLHttpRequest': Invalid URL '{url}'"),
            )
        })?;
        if args.length() >= 4 {
            let user = args.get(3);
            if !user.is_null_or_undefined() {
                let u = glue::to_string(scope, user)?;
                let _ = parsed.set_username(&u);
            }
        }
        if args.length() >= 5 {
            let pass = args.get(4);
            if !pass.is_null_or_undefined() {
                let p = glue::to_string(scope, pass)?;
                let _ = parsed.set_password(Some(&p));
            }
        }
        terminate(scope, this);
        let changed = with(scope, this, |d| {
            d.send = false;
            d.method = method;
            d.url = Some(parsed);
            d.headers.clear();
            d.response = None;
            d.bytes.clear();
            d.response_headers.clear();
            d.status = 0;
            d.status_text.clear();
            d.response_url.clear();
            d.failed = false;
            d.total = None;
            let changed = d.state != OPENED;
            d.state = OPENED;
            changed
        })?;
        if changed {
            fire(scope, this, "readystatechange");
        }
        Ok(v8::undefined(scope).into())
    }

    fn set_request_header(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        name: String,
        value: String,
    ) -> Result<()> {
        let value = fetch::normalize_value(&value);
        if !fetch::valid_name(&name) || !fetch::valid_value(&value) {
            return Err(Error::Dom(
                "SyntaxError",
                format!(
                    "Failed to execute 'setRequestHeader' on 'XMLHttpRequest': '{name}' is not a valid HTTP header field name."
                ),
            ));
        }
        with(scope, this, |d| {
            if d.state != OPENED || d.send {
                return Err(invalid_state("setRequestHeader"));
            }
            if fetch::forbidden_request_header(&name) {
                return Ok(());
            }
            match d
                .headers
                .iter_mut()
                .find(|(k, _)| k.eq_ignore_ascii_case(&name))
            {
                Some((_, v)) => {
                    v.push_str(", ");
                    v.push_str(&value);
                }
                None => d.headers.push((name, value)),
            }
            Ok(())
        })?
    }

    fn get_timeout(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |d| d.timeout)
    }

    fn set_timeout(scope: &mut Scope<'_, '_>, this: PlatformRef, value: u32) -> Result<()> {
        with(scope, this, |d| d.timeout = value)
    }

    fn get_with_credentials(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |d| d.with_credentials)
    }

    fn set_with_credentials(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        value: bool,
    ) -> Result<()> {
        with(scope, this, |d| {
            if d.state > OPENED || d.send {
                return Err(Error::Dom(
                    "InvalidStateError",
                    "Failed to set the 'withCredentials' property on 'XMLHttpRequest': The value may only be set if the object's state is UNSENT or OPENED.".into(),
                ));
            }
            d.with_credentials = value;
            Ok(())
        })?
    }

    fn get_upload(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        if let Some(u) = with(scope, this, |d| d.upload)? {
            return Ok(u);
        }
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        let u = host.new_object(realm, iface::XMLHttpRequestUpload, Box::new(()));
        with(scope, this, |d| d.upload = Some(u))?;
        fetch::pin(scope, this, "upload", u)?;
        Ok(u)
    }

    fn send<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, body: Value<'s>) -> Result<()> {
        let (method, url, mut headers, with_credentials, timeout, upload) =
            with(scope, this, |d| {
                if d.state != OPENED || d.send {
                    return Err(invalid_state("send"));
                }
                Ok((
                    d.method.clone(),
                    d.url.clone(),
                    d.headers.clone(),
                    d.with_credentials,
                    d.timeout,
                    d.upload,
                ))
            })??;
        let url = url.ok_or_else(|| invalid_state("send"))?;
        let mut bytes = None;
        if !matches!(method.as_str(), "GET" | "HEAD")
            && let Some(e) = fetch::extract_body(scope, body)?
        {
            if let Some(ct) = e.content_type
                && fetch::header_get(&headers, "content-type").is_none()
            {
                headers.push(("Content-Type".into(), ct));
            }
            bytes = Some(e.bytes);
        }
        let host = glue::host(scope);
        let upload_listened = bytes.is_some()
            && upload.is_some_and(|u| {
                host.listeners
                    .borrow()
                    .get(&Target::from_platform(u))
                    .is_some_and(|l| !l.is_empty())
            });
        let upload_size = bytes.as_ref().map_or(0, |b| b.len() as u64);
        let generation = with(scope, this, |d| {
            d.send = true;
            d.failed = false;
            d.upload_listened = upload_listened;
            d.last_progress = host.now_ms();
            d.generation
        })?;
        let t = Target::from_platform(this);
        progress_event::fire(scope, t, "loadstart", 0, Some(0));
        if let Some(u) = upload.filter(|_| upload_listened) {
            progress_event::fire(
                scope,
                Target::from_platform(u),
                "loadstart",
                0,
                Some(upload_size),
            );
        }
        // Something in a listener may have started over.
        if with(scope, this, |d| d.generation != generation || !d.send)? {
            return Ok(());
        }
        let realm = glue::current_realm(scope);
        let from = fetch::document_url_of(&host, realm);
        let cross = from.as_ref().is_none_or(|f| f.origin() != url.origin());
        let is_blob = url.scheme() == "blob";
        let origin = from
            .as_ref()
            .map(|f| f.origin().ascii_serialization())
            .unwrap_or_else(|| "null".into());
        let credentials = if with_credentials {
            Credentials::Include
        } else {
            Credentials::SameOrigin
        };
        let sends_cookies = credentials.applies(from.as_ref(), &url);
        // The request keeps the object alive until it is over.
        let keep = glue::wrap_platform(scope, this)?;
        let keep = v8::Global::new(scope, keep);
        let out = Outgoing {
            method,
            url,
            headers,
            body: bytes,
            credentials,
            no_referrer: false,
            cors: true,
        };
        let id = fetch::start(
            scope,
            realm,
            out,
            Box::new(move |scope, answer| {
                let _alive = &keep;
                let current =
                    with(scope, this, |d| d.generation == generation && d.send).unwrap_or(false);
                if !current {
                    return;
                }
                match answer {
                    Answer::Head {
                        status,
                        status_text,
                        url,
                        headers,
                        ..
                    } => {
                        if cross
                            && !is_blob
                            && !fetch::cors_allows(&headers, &origin, sends_cookies)
                        {
                            log::debug!("XMLHttpRequest: {url} does not allow {origin} to read it");
                            terminate(scope, this);
                            request_error(scope, this, "error");
                            return;
                        }
                        let list = if cross && !is_blob {
                            fetch::cors_filter(&headers, sends_cookies)
                        } else {
                            headers
                                .into_iter()
                                .filter(|(k, _)| !fetch::forbidden_response_header(k))
                                .collect()
                        };
                        let total = fetch::header_get(&list, "content-length")
                            .and_then(|v| v.trim().parse().ok());
                        let upload = with(scope, this, |d| {
                            d.status = status;
                            d.status_text = status_text;
                            d.response_url = {
                                let mut u = url.clone();
                                u.set_fragment(None);
                                u.to_string()
                            };
                            d.response_headers = list;
                            d.total = total;
                            d.state = HEADERS_RECEIVED;
                            d.upload.filter(|_| d.upload_listened)
                        })
                        .unwrap_or(None);
                        // The request body has gone by the time the answer
                        // comes.
                        if let Some(u) = upload {
                            let ut = Target::from_platform(u);
                            progress_event::fire(
                                scope,
                                ut,
                                "progress",
                                upload_size,
                                Some(upload_size),
                            );
                            progress_event::fire(scope, ut, "load", upload_size, Some(upload_size));
                            progress_event::fire(
                                scope,
                                ut,
                                "loadend",
                                upload_size,
                                Some(upload_size),
                            );
                        }
                        fire(scope, this, "readystatechange");
                    }
                    Answer::Data(bytes) => {
                        let host = glue::host(scope);
                        let now = host.now_ms();
                        let (first, due, loaded, total) = with(scope, this, |d| {
                            d.bytes.extend_from_slice(&bytes);
                            d.response = None;
                            let first = d.state == HEADERS_RECEIVED;
                            d.state = LOADING;
                            // `progress` at most every 50 ms.
                            let due = now - d.last_progress >= 50.0;
                            if due {
                                d.last_progress = now;
                            }
                            (first, due, d.bytes.len() as u64, d.total)
                        })
                        .unwrap_or((false, false, 0, None));
                        if first || due {
                            fire(scope, this, "readystatechange");
                        }
                        if due {
                            progress_event::fire(
                                scope,
                                Target::from_platform(this),
                                "progress",
                                loaded,
                                total,
                            );
                        }
                    }
                    Answer::Done => {
                        let host = glue::host(scope);
                        let (loaded, total, timer) = with(scope, this, |d| {
                            d.state = DONE;
                            d.send = false;
                            d.request = None;
                            d.response = None;
                            (d.bytes.len() as u64, d.total, d.timer.take())
                        })
                        .unwrap_or((0, None, None));
                        if let Some(t) = timer {
                            fetch::clear_timer(&host, t);
                        }
                        let t = Target::from_platform(this);
                        fire(scope, this, "readystatechange");
                        progress_event::fire(scope, t, "progress", loaded, total);
                        progress_event::fire(scope, t, "load", loaded, total);
                        progress_event::fire(scope, t, "loadend", loaded, total);
                    }
                    Answer::Failed(e) => {
                        log::debug!("XMLHttpRequest failed: {e}");
                        let host = glue::host(scope);
                        if let Some(t) = with(scope, this, |d| d.timer.take()).unwrap_or(None) {
                            fetch::clear_timer(&host, t);
                        }
                        with(scope, this, |d| d.request = None).ok();
                        request_error(scope, this, "error");
                    }
                }
            }),
        );
        let timer = if timeout > 0 {
            Some(fetch::set_native_timer(
                scope,
                realm,
                Duration::from_millis(timeout as u64),
                false,
                on_timeout,
                this.id,
            )?)
        } else {
            None
        };
        with(scope, this, |d| {
            d.request = id;
            d.timer = timer;
        })?;
        Ok(())
    }

    fn abort(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        let (state, send) = with(scope, this, |d| (d.state, d.send))?;
        terminate(scope, this);
        if (state == OPENED && send) || state == HEADERS_RECEIVED || state == LOADING {
            request_error(scope, this, "abort");
        }
        with(scope, this, |d| {
            if d.state == DONE {
                d.state = UNSENT;
                d.response = None;
                d.bytes.clear();
            }
        })?;
        Ok(())
    }

    fn get_response_url(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| d.response_url.clone())
    }

    fn get_status(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |d| d.status as u32)
    }

    fn get_status_text(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| d.status_text.clone())
    }

    fn get_response_header(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        name: String,
    ) -> Result<Option<String>> {
        with(scope, this, |d| {
            fetch::header_get(&d.response_headers, &name)
        })
    }

    fn get_all_response_headers(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| {
            fetch::sort_and_combine(&d.response_headers)
                .into_iter()
                .map(|(k, v)| format!("{k}: {v}\r\n"))
                .collect()
        })
    }

    fn override_mime_type(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        mime: String,
    ) -> Result<()> {
        with(scope, this, |d| {
            if d.state == LOADING || d.state == DONE {
                return Err(Error::Dom(
                    "InvalidStateError",
                    "Failed to execute 'overrideMimeType' on 'XMLHttpRequest': MimeType cannot be overridden when the state is LOADING or DONE.".into(),
                ));
            }
            d.override_mime = Some(mime);
            Ok(())
        })?
    }

    fn get_response_type(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| d.response_type.clone())
    }

    fn set_response_type(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        value: String,
    ) -> Result<()> {
        if !matches!(
            value.as_str(),
            "" | "arraybuffer" | "blob" | "document" | "json" | "text"
        ) {
            // An unknown value is ignored, as for any enumeration attribute.
            return Ok(());
        }
        if value == "document" {
            glue::host(scope)
                .diagnostics
                .borrow_mut()
                .unimplemented("XMLHttpRequest.responseType document");
        }
        with(scope, this, |d| {
            if d.state == LOADING || d.state == DONE {
                return Err(Error::Dom(
                    "InvalidStateError",
                    "Failed to set the 'responseType' property on 'XMLHttpRequest': The response type cannot be set if the object's state is LOADING or DONE.".into(),
                ));
            }
            d.response_type = value;
            Ok(())
        })?
    }

    fn get_response<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let host = glue::host(scope);
        let ty = with(scope, this, |d| d.response_type.clone())?;
        if ty.is_empty() || ty == "text" {
            return Self::get_response_text(scope, this)?.to_js(scope);
        }
        let ready = with(scope, this, |d| d.state == DONE && !d.failed)?;
        if !ready {
            return Ok(v8::null(scope).into());
        }
        if let Some(g) = host
            .object::<XhrData>(this)
            .and_then(|d| d.response.clone())
        {
            return Ok(v8::Local::new(scope, g));
        }
        let (bytes, mime) = with(scope, this, |d| {
            let mime = d.override_mime.clone().unwrap_or_else(|| {
                fetch::header_get(&d.response_headers, "content-type").unwrap_or_default()
            });
            (std::mem::take(&mut d.bytes), mime)
        })?;
        let value: Value = match ty.as_str() {
            "arraybuffer" => {
                // The bytes now live in the buffer; `responseText` is not
                // readable with this type.
                fetch::array_buffer(scope, bytes).into()
            }
            "blob" => {
                let r = fetch::new_blob(
                    scope,
                    BlobData {
                        bytes: Rc::new(bytes),
                        ty: fetch::blob_type(&mime),
                    },
                );
                r.to_js(scope)?
            }
            "json" => {
                v8::tc_scope!(let tc, scope);
                let s = glue::string(tc, &fetch::utf8_decode(&bytes));
                let v = v8::json::parse(tc, s);
                tc.reset();
                match v {
                    Some(v) => v8::Local::new(tc, v),
                    None => v8::null(tc).into(),
                }
            }
            _ => v8::null(scope).into(),
        };
        let value = v8::Local::new(scope, value);
        let g = v8::Global::new(scope, value);
        with(scope, this, |d| d.response = Some(g))?;
        Ok(value)
    }

    fn get_response_text(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| {
            if !(d.response_type.is_empty() || d.response_type == "text") {
                return Err(Error::Dom(
                    "InvalidStateError",
                    format!(
                        "Failed to read the 'responseText' property from 'XMLHttpRequest': The value is only accessible if the object's 'responseType' is '' or 'text' (was '{}').",
                        d.response_type
                    ),
                ));
            }
            if d.state < LOADING || d.failed {
                return Ok(String::new());
            }
            Ok(text(d))
        })?
    }

    fn get_response_xml(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<Option<NodeId>> {
        Ok(None)
    }
}
