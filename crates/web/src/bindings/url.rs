//! `URL`, on the `url` crate's WHATWG getters and setters, and the object
//! URLs of blobs and media sources (`fetch::create_object_url`).

use std::cell::RefCell;
use std::rc::Rc;

use url::{Url, quirks};

use super::Impl;
use super::generated::*;
use super::url_search_params::ParamsData;
use crate::fetch;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

pub(crate) struct UrlData {
    pub url: Rc<RefCell<Url>>,
    /// `searchParams`, made when first asked for.
    pub params: Option<PlatformRef>,
}

fn parse(url: &str, base: Option<&str>) -> Option<Url> {
    match base {
        Some(b) => Url::parse(b).ok()?.join(url).ok(),
        None => Url::parse(url).ok(),
    }
}

fn new_url(scope: &mut Scope<'_, '_>, url: Url) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(
        realm,
        iface::URL,
        Box::new(UrlData {
            url: Rc::new(RefCell::new(url)),
            params: None,
        }),
    )
}

fn url(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Rc<RefCell<Url>>> {
    glue::host(scope)
        .object::<UrlData>(this)
        .map(|d| d.url.clone())
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

fn read(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&Url) -> String,
) -> Result<String> {
    let u = url(scope, this)?;
    let u = u.borrow();
    Ok(f(&u))
}

/// Change the URL, then bring its `searchParams` up to date.
fn write(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&mut Url)) -> Result<()> {
    let u = url(scope, this)?;
    f(&mut u.borrow_mut());
    let host = glue::host(scope);
    let params = host.object::<UrlData>(this).and_then(|d| d.params);
    if let Some(p) = params
        && let Some(mut data) = host.object_mut::<ParamsData>(p)
    {
        data.list = super::url_search_params::parse_query(u.borrow().query().unwrap_or(""));
    }
    Ok(())
}

impl URLImpl for Impl {
    fn construct(
        scope: &mut Scope<'_, '_>,
        url: String,
        base: Option<String>,
    ) -> Result<PlatformRef> {
        let parsed = parse(&url, base.as_deref()).ok_or_else(|| {
            Error::Type(format!("Failed to construct 'URL': Invalid URL '{url}'"))
        })?;
        Ok(new_url(scope, parsed))
    }

    fn static_parse(
        scope: &mut Scope<'_, '_>,
        url: String,
        base: Option<String>,
    ) -> Result<Option<PlatformRef>> {
        Ok(parse(&url, base.as_deref()).map(|u| new_url(scope, u)))
    }

    fn static_can_parse(
        _scope: &mut Scope<'_, '_>,
        url: String,
        base: Option<String>,
    ) -> Result<bool> {
        Ok(parse(&url, base.as_deref()).is_some())
    }

    fn get_href(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| u.as_str().to_string())
    }

    fn set_href(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        let parsed = Url::parse(&value).map_err(|_| {
            Error::Type(format!(
                "Failed to set the 'href' property on 'URL': Invalid URL '{value}'"
            ))
        })?;
        write(scope, this, |u| *u = parsed)
    }

    fn get_origin(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, quirks::origin)
    }

    fn get_protocol(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::protocol(u).to_string())
    }

    fn set_protocol(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| {
            let _ = quirks::set_protocol(u, &value);
        })
    }

    fn get_username(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::username(u).to_string())
    }

    fn set_username(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| {
            let _ = quirks::set_username(u, &value);
        })
    }

    fn get_password(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::password(u).to_string())
    }

    fn set_password(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| {
            let _ = quirks::set_password(u, &value);
        })
    }

    fn get_host(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::host(u).to_string())
    }

    fn set_host(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| {
            let _ = quirks::set_host(u, &value);
        })
    }

    fn get_hostname(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::hostname(u).to_string())
    }

    fn set_hostname(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| {
            let _ = quirks::set_hostname(u, &value);
        })
    }

    fn get_port(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::port(u).to_string())
    }

    fn set_port(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| {
            let _ = quirks::set_port(u, &value);
        })
    }

    fn get_pathname(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::pathname(u).to_string())
    }

    fn set_pathname(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| quirks::set_pathname(u, &value))
    }

    fn get_search(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::search(u).to_string())
    }

    fn set_search(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| quirks::set_search(u, &value))
    }

    fn get_search_params(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let host = glue::host(scope);
        if let Some(p) = host.object::<UrlData>(this).and_then(|d| d.params) {
            return Ok(p);
        }
        let shared = url(scope, this)?;
        let list = super::url_search_params::parse_query(shared.borrow().query().unwrap_or(""));
        let realm = glue::current_realm(scope);
        let p = host.new_object(
            realm,
            iface::URLSearchParams,
            Box::new(ParamsData {
                list,
                url: Some(shared),
            }),
        );
        if let Some(mut d) = host.object_mut::<UrlData>(this) {
            d.params = Some(p);
        }
        fetch::pin(scope, this, "searchParams", p)?;
        Ok(p)
    }

    fn get_hash(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        read(scope, this, |u| quirks::hash(u).to_string())
    }

    fn set_hash(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        write(scope, this, |u| quirks::set_hash(u, &value))
    }

    fn to_json(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        <Impl as URLImpl>::get_href(scope, this)
    }

    fn static_create_object_url<'s>(scope: &mut Scope<'s, '_>, obj: Value<'s>) -> Result<String> {
        fetch::create_object_url(scope, obj)
    }

    fn static_revoke_object_url(scope: &mut Scope<'_, '_>, url: String) -> Result<()> {
        fetch::revoke_object_url(scope, &url);
        Ok(())
    }
}
