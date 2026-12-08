//! `MessageEvent`: what `postMessage` delivers, on ports and windows.

use super::Impl;
use super::generated::*;
use crate::events::{self, EventData, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, ToJs, Value};
use crate::js::values;

pub struct MessageData {
    data: v8::Global<v8::Value>,
    origin: String,
    last_event_id: String,
    source: Option<v8::Global<v8::Value>>,
    ports: Vec<PlatformRef>,
}

/// Fire a trusted `MessageEvent` named `ty` (`message`, `messageerror`)
/// at `target`.
pub(crate) fn fire<'s>(
    scope: &mut Scope<'s, '_>,
    target: Target,
    ty: &str,
    data: Value<'s>,
    origin: &str,
    source: Option<Value<'s>>,
    ports: Vec<PlatformRef>,
) {
    let host = glue::host(scope);
    let mut e = EventData::new(ty, false, false, host.now_ms());
    e.trusted = true;
    e.extra = Some(Box::new(MessageData {
        data: v8::Global::new(scope, data),
        origin: origin.to_string(),
        last_event_id: String::new(),
        source: source.map(|s| v8::Global::new(scope, s)),
        ports,
    }));
    let event = events::new_event(scope, iface::MessageEvent, e);
    let _ = events::dispatch(scope, event, target);
    host.free_unseen(event);
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&MessageData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let e = host
        .object::<EventData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    let m = e
        .extra
        .as_ref()
        .and_then(|x| x.downcast_ref::<MessageData>())
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(m))
}

impl MessageEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let mut e = EventData::new(
            &r#type,
            values::bool_member(scope, init, "bubbles", false)?,
            values::bool_member(scope, init, "cancelable", false)?,
            host.now_ms(),
        );
        e.composed = values::bool_member(scope, init, "composed", false)?;
        let data = values::member(scope, init, "data")?.unwrap_or_else(|| v8::null(scope).into());
        let source = values::member(scope, init, "source")?.filter(|s| !s.is_null());
        let mut ports = Vec::new();
        if let Some(list) = values::member(scope, init, "ports")? {
            ports = glue::to_sequence(scope, list, "MessageEvent constructor", |scope, v| {
                glue::to_platform(scope, v, iface::MessagePort, "MessageEvent constructor")
            })?;
        }
        e.extra = Some(Box::new(MessageData {
            data: v8::Global::new(scope, data),
            origin: values::string_member(scope, init, "origin")?.unwrap_or_default(),
            last_event_id: values::string_member(scope, init, "lastEventId")?.unwrap_or_default(),
            source: source.map(|s| v8::Global::new(scope, s)),
            ports,
        }));
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::MessageEvent, Box::new(e)))
    }

    fn get_data<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let g = with(scope, this, |m| m.data.clone())?;
        Ok(v8::Local::new(scope, &g))
    }

    fn get_origin(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |m| m.origin.clone())
    }

    fn get_last_event_id(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |m| m.last_event_id.clone())
    }

    fn get_source<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        match with(scope, this, |m| m.source.clone())? {
            Some(g) => Ok(v8::Local::new(scope, &g)),
            None => Ok(v8::null(scope).into()),
        }
    }

    fn get_ports<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let ports = with(scope, this, |m| m.ports.clone())?;
        let list = ports.to_js(scope)?;
        if let Ok(a) = v8::Local::<v8::Object>::try_from(list) {
            a.set_integrity_level(scope, v8::IntegrityLevel::Frozen);
        }
        Ok(list)
    }
}
