//! `Navigator`: the engine says what it is (`net::user_agent`); the old
//! constant fields carry the values HTML fixes for every browser.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, PlatformRef, Result, Scope, ToJs, Value};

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
}
