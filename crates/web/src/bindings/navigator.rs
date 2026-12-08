//! `Navigator`: the engine says what it is (`net::user_agent`); the old
//! constant fields carry the values HTML fixes for every browser. Every
//! answer about the environment is the true one: no automation, a mouse
//! and no touch, no PDF viewer and so no plugins.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, ToJs, Value};
use crate::net::{Referrer, Request};

/// The most a beacon may carry (the limit browsers share).
const BEACON_LIMIT: usize = 64 * 1024;

fn same_object(scope: &mut Scope<'_, '_>, navigator: PlatformRef, iface: u16) -> PlatformRef {
    let host = glue::host(scope);
    let realm = host
        .objects
        .borrow()
        .get(navigator.id as usize)
        .and_then(|o| o.as_ref().map(|o| o.realm))
        .unwrap_or_else(|| glue::current_realm(scope));
    let doc = host.document_of(realm);
    host.same_object(doc, iface, || Box::new(()))
}

pub(crate) fn navigator(scope: &mut Scope<'_, '_>, realm: crate::host::RealmId) -> PlatformRef {
    let host = glue::host(scope);
    let doc = host.document_of(realm);
    host.same_object(doc, iface::Navigator, || Box::new(()))
}

/// The language the pages see: the system's, as `en-US`.
fn language() -> String {
    let raw = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LC_MESSAGES"))
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    let tag = raw.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    if tag.is_empty() || tag == "C" || tag == "POSIX" {
        "en-US".into()
    } else {
        tag
    }
}

impl NavigatorImpl for Impl {
    fn get_app_code_name(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok("Mozilla".into())
    }

    fn get_app_name(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok("Netscape".into())
    }

    fn get_app_version(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        let ua = crate::net::user_agent();
        Ok(ua.strip_prefix("Mozilla/").unwrap_or(&ua).to_string())
    }

    fn get_platform(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok(crate::net::platform())
    }

    fn get_product(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok("Gecko".into())
    }

    fn get_product_sub(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok("20030107".into())
    }

    fn get_user_agent(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok(crate::net::user_agent())
    }

    fn get_vendor(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok(String::new())
    }

    fn get_vendor_sub(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok(String::new())
    }

    fn get_language(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<String> {
        Ok(language())
    }

    fn get_languages<'s>(scope: &mut Scope<'s, '_>, _: PlatformRef) -> Result<Value<'s>> {
        let list = vec![language()].to_js(scope)?;
        if let Ok(a) = v8::Local::<v8::Object>::try_from(list) {
            a.set_integrity_level(scope, v8::IntegrityLevel::Frozen);
        }
        Ok(list)
    }

    fn get_on_line(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<bool> {
        Ok(true)
    }

    fn get_cookie_enabled(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<bool> {
        Ok(true)
    }

    fn get_hardware_concurrency(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<f64> {
        Ok(std::thread::available_parallelism().map_or(1, |n| n.get()) as f64)
    }

    fn get_webdriver(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<bool> {
        Ok(false)
    }

    fn get_max_touch_points(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<i32> {
        Ok(0)
    }

    fn get_pdf_viewer_enabled(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<bool> {
        Ok(false)
    }

    fn get_plugins(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        Ok(same_object(scope, this, iface::PluginArray))
    }

    fn get_mime_types(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        Ok(same_object(scope, this, iface::MimeTypeArray))
    }

    fn java_enabled(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<bool> {
        Ok(false)
    }

    /// A `POST` the page does not wait for, with the page's cookies and
    /// referrer. Bodies are text or bytes; anything else is sent as its
    /// text.
    fn send_beacon<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, url: String, data: Value<'s>) -> Result<bool> {
        let host = glue::host(scope);
        let realm = host
            .objects
            .borrow()
            .get(this.id as usize)
            .and_then(|o| o.as_ref().map(|o| o.realm))
            .unwrap_or_else(|| glue::current_realm(scope));
        let base = {
            let doc = host.document_of(realm);
            host.dom.borrow().document_data(doc).and_then(|d| d.url.clone())
        };
        let target = match &base {
            Some(b) => b.join(&url),
            None => url::Url::parse(&url),
        }
        .map_err(|_| Error::Type("Failed to execute 'sendBeacon' on 'Navigator': The URL argument is ill-formed or unsupported.".into()))?;
        if !matches!(target.scheme(), "http" | "https") {
            return Err(Error::Type("Failed to execute 'sendBeacon' on 'Navigator': Beacons are only supported over HTTP(S).".into()));
        }
        // The body as fetch extracts it: a Blob's type, form-encoded
        // URLSearchParams, text/plain for a string, none for bytes.
        let extracted = crate::fetch::extract_body(scope, data)?;
        let (body, ty) = match extracted {
            Some(e) => (Some(e.bytes), e.content_type),
            None => (None, None),
        };
        if body.as_ref().is_some_and(|b| b.len() > BEACON_LIMIT) {
            return Ok(false);
        }
        let mut request = Request::get(
            target,
            base.map(Referrer::Document).unwrap_or(Referrer::None),
        );
        request.method = "POST".into();
        if let Some(ty) = ty {
            request.headers.push(("Content-Type".into(), ty));
        }
        request.body = body;
        host.fetch(realm, request, Box::new(|_, _| {}));
        Ok(true)
    }
}
