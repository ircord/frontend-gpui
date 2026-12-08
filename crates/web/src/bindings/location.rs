//! `Location`: reads the document's URL. Navigating from script is not
//! supported: the engine shows one embedded page, and changing it is the
//! app's decision.

use super::Impl;
use super::generated::*;
use crate::host::RealmId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};
use url::Url;

pub(crate) fn location(scope: &mut Scope<'_, '_>, realm: RealmId) -> PlatformRef {
    let host = glue::host(scope);
    let doc = host.document_of(realm);
    host.same_object(doc, iface::Location, || Box::new(realm))
}

fn url(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Url> {
    let host = glue::host(scope);
    let realm = *host
        .object::<RealmId>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    let doc = host.document_of(realm);
    let dom = host.dom.borrow();
    Ok(dom
        .document_data(doc)
        .and_then(|d| d.url.clone())
        .unwrap_or_else(|| Url::parse("about:blank").unwrap()))
}

fn prefixed(prefix: char, s: Option<&str>) -> String {
    match s {
        Some(s) if !s.is_empty() => format!("{prefix}{s}"),
        _ => String::new(),
    }
}

impl LocationImpl for Impl {
    fn get_href(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(url(scope, this)?.to_string())
    }

    fn get_origin(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(url(scope, this)?.origin().ascii_serialization())
    }

    fn get_protocol(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(format!("{}:", url(scope, this)?.scheme()))
    }

    fn get_host(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        let u = url(scope, this)?;
        Ok(match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_string(),
            _ => String::new(),
        })
    }

    fn get_hostname(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(url(scope, this)?.host_str().unwrap_or("").to_string())
    }

    fn get_port(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(url(scope, this)?.port().map(|p| p.to_string()).unwrap_or_default())
    }

    fn get_pathname(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(url(scope, this)?.path().to_string())
    }

    fn get_search(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(prefixed('?', url(scope, this)?.query()))
    }

    fn get_hash(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(prefixed('#', url(scope, this)?.fragment()))
    }
}
