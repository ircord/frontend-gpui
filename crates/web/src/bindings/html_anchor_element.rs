//! `HTMLAnchorElement`, with `HTMLHyperlinkElementUtils` (the URL parts
//! of `href`).

use super::Impl;
use super::element::token_list;
use super::generated::*;
use super::html_element::{attr, base_url, reflect, set_attr};
use crate::dom::NodeId;
use crate::js::glue::{PlatformRef, Result, Scope};

/// `rel` tokens an anchor's `relList.supports` knows: a followed link
/// opens in the system browser (`input::follow_link`), which gets neither
/// a referrer nor an opener, so `noreferrer` and `noopener` always hold;
/// `opener` cannot.
const REL: &[&str] = &["noreferrer", "noopener"];

/// The element's `href`, parsed against the document.
pub(crate) fn url(scope: &mut Scope<'_, '_>, this: NodeId) -> Option<url::Url> {
    let href = attr(scope, this, "href")?;
    let base = base_url(scope, this);
    url::Url::options().base_url(base.as_ref()).parse(href.trim()).ok()
}

/// Change the parsed `href` and write it back; nothing happens when the
/// element has no URL.
pub(crate) fn update(scope: &mut Scope<'_, '_>, this: NodeId, f: impl FnOnce(&mut url::Url)) {
    if let Some(mut u) = url(scope, this) {
        f(&mut u);
        set_attr(scope, this, "href", Some(u.as_str()));
    }
}

/// The URL parts as `HTMLHyperlinkElementUtils` (and `Location`) show
/// them: `[origin, protocol, username, password, host, hostname, port,
/// pathname, search, hash]`.
pub(crate) fn parts(u: &url::Url) -> [String; 10] {
    let host = match (u.host_str(), u.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_string(),
        _ => String::new(),
    };
    let prefixed = |p: &str, v: Option<&str>| match v {
        Some(v) if !v.is_empty() => format!("{p}{v}"),
        _ => String::new(),
    };
    [
        u.origin().ascii_serialization(),
        format!("{}:", u.scheme()),
        u.username().to_string(),
        u.password().unwrap_or("").to_string(),
        host,
        u.host_str().unwrap_or("").to_string(),
        u.port().map(|p| p.to_string()).unwrap_or_default(),
        u.path().to_string(),
        prefixed("?", u.query()),
        prefixed("#", u.fragment()),
    ]
}

fn part(scope: &mut Scope<'_, '_>, this: NodeId, i: usize) -> String {
    url(scope, this).map(|u| parts(&u)[i].clone()).unwrap_or_default()
}

/// Setters of the URL parts, shared with the other hyperlink elements:
/// the URL Standard's setters (`url::quirks`), so bad input leaves the
/// part as it was (`port = "99999"`) and a leading number counts
/// (`port = "8080abc"`).
pub(crate) fn set_part(scope: &mut Scope<'_, '_>, this: NodeId, which: &str, value: &str) {
    use url::quirks;
    update(scope, this, |u| {
        let _ = match which {
            "protocol" => quirks::set_protocol(u, value),
            "username" => quirks::set_username(u, value),
            "password" => quirks::set_password(u, value),
            "host" => quirks::set_host(u, value),
            "hostname" => quirks::set_hostname(u, value),
            "port" => quirks::set_port(u, value),
            "pathname" => {
                quirks::set_pathname(u, value);
                Ok(())
            }
            "search" => {
                quirks::set_search(u, value);
                Ok(())
            }
            "hash" => {
                quirks::set_hash(u, value);
                Ok(())
            }
            _ => Ok(()),
        };
    });
}

impl HTMLAnchorElementImpl for Impl {
    reflect! {
        get_target set_target "target": string,
        get_download set_download "download": string,
        get_ping set_ping "ping": string,
        get_rel set_rel "rel": string,
        get_hreflang set_hreflang "hreflang": string,
        get_type set_type "type": string,
        get_referrer_policy set_referrer_policy "referrerpolicy": string,
        get_href set_href "href": url,
    }

    fn get_rel_list(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(token_list(scope, this, iface::HTMLAnchorElement, "rel", Some(REL)))
    }

    fn get_text(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(crate::js::glue::host(scope).dom.borrow().text_content(this))
    }

    fn set_text(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        <Impl as NodeImpl>::set_text_content(scope, this, Some(value))
    }

    fn get_origin(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 0))
    }

    fn get_protocol(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(url(scope, this).map_or_else(|| ":".into(), |u| parts(&u)[1].clone()))
    }

    fn set_protocol(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "protocol", &value);
        Ok(())
    }

    fn get_username(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 2))
    }

    fn set_username(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "username", &value);
        Ok(())
    }

    fn get_password(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 3))
    }

    fn set_password(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "password", &value);
        Ok(())
    }

    fn get_host(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 4))
    }

    fn set_host(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "host", &value);
        Ok(())
    }

    fn get_hostname(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 5))
    }

    fn set_hostname(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "hostname", &value);
        Ok(())
    }

    fn get_port(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 6))
    }

    fn set_port(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "port", &value);
        Ok(())
    }

    fn get_pathname(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 7))
    }

    fn set_pathname(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "pathname", &value);
        Ok(())
    }

    fn get_search(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 8))
    }

    fn set_search(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "search", &value);
        Ok(())
    }

    fn get_hash(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(part(scope, this, 9))
    }

    fn set_hash(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_part(scope, this, "hash", &value);
        Ok(())
    }
}
