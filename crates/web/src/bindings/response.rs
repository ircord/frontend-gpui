//! `Response`: an answer's head and its body, which may still be arriving
//! (`fetch::BodyState`).

use std::cell::RefCell;
use std::rc::Rc;

use super::Impl;
use super::generated::*;
use super::headers::{self, Guard};
use crate::fetch::{self, Body, BodyState, Consume, HeaderList};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

pub(crate) struct ResponseData {
    pub ty: String,
    pub url: String,
    pub redirected: bool,
    pub status: u16,
    pub status_text: String,
    pub headers: Rc<RefCell<HeaderList>>,
    pub headers_obj: Option<PlatformRef>,
    pub guard: Guard,
    pub body: Body,
}

pub(crate) fn new_response(scope: &mut Scope<'_, '_>, data: ResponseData) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface::Response, Box::new(data))
}

fn with<R>(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&ResponseData) -> R,
) -> Result<R> {
    let host = glue::host(scope);
    let d = host
        .object::<ResponseData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&d))
}

fn read<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, how: Consume) -> Result<Value<'s>> {
    let body = with(scope, this, |d| d.body.clone())?;
    fetch::consume(scope, &body, how)
}

/// The status and headers of a `ResponseInit`.
fn init(scope: &mut Scope<'_, '_>, init: Value<'_>) -> Result<(u16, String, HeaderList)> {
    let mut status = 200;
    let mut text = String::new();
    let mut list = Vec::new();
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(init) {
        let k = glue::name(scope, "status");
        let v = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
        if !v.is_undefined() {
            let s = glue::to_u32(scope, v)?;
            if !(200..=599).contains(&s) {
                return Err(Error::Range(format!(
                    "Failed to construct 'Response': The status provided ({s}) is outside the range [200, 599]."
                )));
            }
            status = s as u16;
        }
        let k = glue::name(scope, "statusText");
        let v = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
        if !v.is_undefined() {
            text = glue::to_string(scope, v)?;
        }
        let k = glue::name(scope, "headers");
        let v = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
        if !v.is_undefined() {
            for (k, v) in headers::headers_init(scope, v)? {
                headers::append(&mut list, Guard::Response, &k, &v)?;
            }
        }
    }
    Ok((status, text, list))
}

fn made(status: u16, status_text: String, list: HeaderList, bytes: Vec<u8>) -> ResponseData {
    let mime = fetch::essence(&list);
    ResponseData {
        ty: "default".into(),
        url: String::new(),
        redirected: false,
        status,
        status_text,
        headers: Rc::new(RefCell::new(list)),
        headers_obj: None,
        guard: Guard::Response,
        body: BodyState::complete(bytes, mime),
    }
}

impl ResponseImpl for Impl {
    fn construct<'s>(
        scope: &mut Scope<'s, '_>,
        body: Value<'s>,
        init_arg: Value<'s>,
    ) -> Result<PlatformRef> {
        let (status, text, mut list) = init(scope, init_arg)?;
        let bytes = match fetch::extract_body(scope, body)? {
            Some(e) => {
                if matches!(status, 101 | 103 | 204 | 205 | 304) {
                    return Err(Error::Type(
                        "Failed to construct 'Response': Response with null body status cannot have body".into(),
                    ));
                }
                if let Some(ct) = e.content_type
                    && fetch::header_get(&list, "content-type").is_none()
                {
                    list.push(("Content-Type".into(), ct));
                }
                e.bytes
            }
            None => Vec::new(),
        };
        Ok(new_response(scope, made(status, text, list, bytes)))
    }

    fn static_error(scope: &mut Scope<'_, '_>) -> Result<PlatformRef> {
        let mut d = made(0, String::new(), Vec::new(), Vec::new());
        d.ty = "error".into();
        d.guard = Guard::Immutable;
        Ok(new_response(scope, d))
    }

    fn static_redirect(
        scope: &mut Scope<'_, '_>,
        url: String,
        status: Option<u32>,
    ) -> Result<PlatformRef> {
        let to = fetch::parse_url(scope, &url).ok_or_else(|| {
            Error::Type(format!(
                "Failed to execute 'redirect' on 'Response': Invalid URL '{url}'"
            ))
        })?;
        let status = status.unwrap_or(302);
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Err(Error::Range(
                "Failed to execute 'redirect' on 'Response': Invalid status code".into(),
            ));
        }
        let mut d = made(
            status as u16,
            String::new(),
            vec![("Location".into(), to.to_string())],
            Vec::new(),
        );
        d.guard = Guard::Immutable;
        Ok(new_response(scope, d))
    }

    fn static_json<'s>(
        scope: &mut Scope<'s, '_>,
        data: Value<'s>,
        init_arg: Value<'s>,
    ) -> Result<PlatformRef> {
        let text = v8::json::stringify(scope, data)
            .map(|s| s.to_rust_string_lossy(scope))
            .ok_or_else(|| {
                Error::Type(
                    "Failed to execute 'json' on 'Response': The data is not JSON serializable"
                        .into(),
                )
            })?;
        let (status, status_text, mut list) = init(scope, init_arg)?;
        if fetch::header_get(&list, "content-type").is_none() {
            list.push(("Content-Type".into(), "application/json".into()));
        }
        Ok(new_response(
            scope,
            made(status, status_text, list, text.into_bytes()),
        ))
    }

    fn get_type(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| d.ty.clone())
    }

    fn get_url(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        // Without its fragment, as `Response.url` gives it.
        with(scope, this, |d| {
            d.url.split('#').next().unwrap_or("").to_string()
        })
    }

    fn get_redirected(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |d| d.redirected)
    }

    fn get_status(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |d| d.status as u32)
    }

    fn get_ok(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |d| (200..300).contains(&d.status))
    }

    fn get_status_text(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| d.status_text.clone())
    }

    fn get_headers(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let (made, list, guard) =
            with(scope, this, |d| (d.headers_obj, d.headers.clone(), d.guard))?;
        if let Some(h) = made {
            return Ok(h);
        }
        let h = headers::new_headers(scope, list, guard);
        if let Some(mut d) = glue::host(scope).object_mut::<ResponseData>(this) {
            d.headers_obj = Some(h);
        }
        fetch::pin(scope, this, "headers", h)?;
        Ok(h)
    }

    fn clone(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let (ty, url, redirected, status, status_text, list, guard, body) =
            with(scope, this, |d| {
                (
                    d.ty.clone(),
                    d.url.clone(),
                    d.redirected,
                    d.status,
                    d.status_text.clone(),
                    d.headers.borrow().clone(),
                    d.guard,
                    d.body.clone(),
                )
            })?;
        if body.borrow().used {
            return Err(Error::Type(
                "Failed to execute 'clone' on 'Response': Response body is already used".into(),
            ));
        }
        // Both read the same bytes: the copy shares what has arrived and,
        // while the answer is still coming, waits on the same body.
        let copy: Body = {
            let b = body.borrow();
            Rc::new(RefCell::new(BodyState {
                bytes: b.bytes.clone(),
                done: b.done,
                error: b.error.clone(),
                mime: b.mime.clone(),
                ..Default::default()
            }))
        };
        if !body.borrow().done {
            fetch::tee(&body, &copy);
        }
        Ok(new_response(
            scope,
            ResponseData {
                ty,
                url,
                redirected,
                status,
                status_text,
                headers: Rc::new(RefCell::new(list)),
                headers_obj: None,
                guard,
                body: copy,
            },
        ))
    }

    fn get_body_used(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |d| d.body.borrow().used)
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
