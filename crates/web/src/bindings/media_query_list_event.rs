//! `MediaQueryListEvent`: a media query's answer changed.

use super::Impl;
use super::generated::*;
use crate::events::EventData;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

pub struct ChangeData {
    pub media: String,
    pub matches: bool,
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&ChangeData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let e = host
        .object::<EventData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    let c = e
        .extra
        .as_ref()
        .and_then(|x| x.downcast_ref::<ChangeData>())
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(c))
}

impl MediaQueryListEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let mut e = EventData::new(
            &r#type,
            values::bool_member(scope, init, "bubbles", false)?,
            values::bool_member(scope, init, "cancelable", false)?,
            host.now_ms(),
        );
        e.composed = values::bool_member(scope, init, "composed", false)?;
        e.extra = Some(Box::new(ChangeData {
            media: values::string_member(scope, init, "media")?.unwrap_or_default(),
            matches: values::bool_member(scope, init, "matches", false)?,
        }));
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::MediaQueryListEvent, Box::new(e)))
    }

    fn get_media(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |c| c.media.clone())
    }

    fn get_matches(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |c| c.matches)
    }
}
