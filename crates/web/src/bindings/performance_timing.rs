//! `PerformanceTiming` (legacy Navigation Timing). The engine does not
//! time the network phases of a load, so they all read as the moment the
//! page's clock started; the document's phases read so once the document
//! has reached them, and 0 (not yet) before.

use super::Impl;
use super::generated::*;
use crate::dom::ReadyState;
use crate::host::{Host, RealmId};
use crate::js::glue::{self, PlatformRef, Result, Scope, Value};
use crate::js::values;

const ATTRIBUTES: &[&str] = &[
    "navigationStart",
    "unloadEventStart",
    "unloadEventEnd",
    "redirectStart",
    "redirectEnd",
    "fetchStart",
    "domainLookupStart",
    "domainLookupEnd",
    "connectStart",
    "connectEnd",
    "secureConnectionStart",
    "requestStart",
    "responseStart",
    "responseEnd",
    "domLoading",
    "domInteractive",
    "domContentLoadedEventStart",
    "domContentLoadedEventEnd",
    "domComplete",
    "loadEventStart",
    "loadEventEnd",
];

pub(crate) fn is_attribute(name: &str) -> bool {
    ATTRIBUTES.contains(&name)
}

/// The attribute `name` in milliseconds since the epoch, 0 when it has
/// not happened (or never does here: unloads and redirects).
pub(crate) fn value(host: &Host, realm: RealmId, name: &str) -> f64 {
    let start = super::performance::time_origin(host).floor();
    let state = {
        let doc = host.document_of(realm);
        host.dom.borrow().document_data(doc).map(|d| d.ready_state).unwrap_or_default()
    };
    let reached = |s: ReadyState| -> f64 {
        let at = match state {
            ReadyState::Loading => 0,
            ReadyState::Interactive => 1,
            ReadyState::Complete => 2,
        };
        let need = match s {
            ReadyState::Loading => 0,
            ReadyState::Interactive => 1,
            ReadyState::Complete => 2,
        };
        if at >= need { start } else { 0.0 }
    };
    match name {
        "unloadEventStart" | "unloadEventEnd" | "redirectStart" | "redirectEnd" => 0.0,
        "domInteractive" | "domContentLoadedEventStart" | "domContentLoadedEventEnd" => reached(ReadyState::Interactive),
        "domComplete" | "loadEventStart" | "loadEventEnd" => reached(ReadyState::Complete),
        _ => start,
    }
}

fn get(scope: &mut Scope<'_, '_>, this: PlatformRef, name: &str) -> Result<f64> {
    let host = glue::host(scope);
    let realm = host.object::<RealmId>(this).map(|r| *r).unwrap_or(RealmId(0));
    Ok(value(&host, realm, name))
}

macro_rules! attributes {
    ($($f:ident $name:literal),* $(,)?) => {
        $(
            fn $f(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
                get(scope, this, $name)
            }
        )*
    };
}

impl PerformanceTimingImpl for Impl {
    attributes!(
        get_navigation_start "navigationStart",
        get_unload_event_start "unloadEventStart",
        get_unload_event_end "unloadEventEnd",
        get_redirect_start "redirectStart",
        get_redirect_end "redirectEnd",
        get_fetch_start "fetchStart",
        get_domain_lookup_start "domainLookupStart",
        get_domain_lookup_end "domainLookupEnd",
        get_connect_start "connectStart",
        get_connect_end "connectEnd",
        get_secure_connection_start "secureConnectionStart",
        get_request_start "requestStart",
        get_response_start "responseStart",
        get_response_end "responseEnd",
        get_dom_loading "domLoading",
        get_dom_interactive "domInteractive",
        get_dom_content_loaded_event_start "domContentLoadedEventStart",
        get_dom_content_loaded_event_end "domContentLoadedEventEnd",
        get_dom_complete "domComplete",
        get_load_event_start "loadEventStart",
        get_load_event_end "loadEventEnd",
    );

    fn to_json<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let mut fields = Vec::new();
        for name in ATTRIBUTES {
            let v = get(scope, this, name)?;
            fields.push((*name, values::number(scope, v)));
        }
        Ok(values::object(scope, &fields).into())
    }
}
