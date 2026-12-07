//! `EventTarget`: listeners on any target (see `crate::events`).

use super::Impl;
use super::generated::*;
use crate::events::{self, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

/// `capture`, `once` and `passive` from an options argument, which is a
/// boolean (capture) or a dictionary.
fn options(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Result<(bool, bool, bool)> {
    if v.is_undefined() || v.is_null() {
        return Ok((false, false, false));
    }
    let Ok(obj) = v8::Local::<v8::Object>::try_from(v) else {
        return Ok((v.boolean_value(scope), false, false));
    };
    let get = |key: &str| -> Result<bool> {
        let k = glue::name(scope, key);
        Ok(obj.get(scope, k.into()).ok_or(Error::Thrown)?.boolean_value(scope))
    };
    Ok((get("capture")?, get("once")?, get("passive")?))
}

impl EventTargetImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::EventTarget, Box::new(())))
    }

    fn add_event_listener<'s>(
        scope: &mut Scope<'s, '_>,
        this: PlatformRef,
        r#type: String,
        callback: Value<'s>,
        options_arg: Value<'s>,
    ) -> Result<()> {
        let (capture, once, passive) = options(scope, options_arg)?;
        events::add_listener(
            scope,
            Target::from_platform(this),
            &r#type,
            callback,
            capture,
            once,
            passive,
        );
        Ok(())
    }

    fn remove_event_listener<'s>(
        scope: &mut Scope<'s, '_>,
        this: PlatformRef,
        r#type: String,
        callback: Value<'s>,
        options_arg: Value<'s>,
    ) -> Result<()> {
        let (capture, _, _) = options(scope, options_arg)?;
        events::remove_listener(scope, Target::from_platform(this), &r#type, callback, capture);
        Ok(())
    }

    fn dispatch_event(scope: &mut Scope<'_, '_>, this: PlatformRef, event: PlatformRef) -> Result<bool> {
        let host = glue::host(scope);
        if let Some(mut e) = host.object_mut::<events::EventData>(event) {
            e.trusted = false;
        }
        events::dispatch(scope, event, Target::from_platform(this))
    }
}
