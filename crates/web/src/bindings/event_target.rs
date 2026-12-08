//! `EventTarget`: listeners on any target (see `crate::events`).

use std::cell::RefCell;
use std::rc::Rc;

use super::Impl;
use super::abort_signal::{Follower, SignalState};
use super::generated::*;
use crate::events::{self, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

/// `capture`, `once` and `passive` (if given) from an options argument,
/// which is a boolean (capture) or a dictionary.
fn options<'s>(scope: &mut Scope<'s, '_>, v: Value<'s>) -> Result<(bool, bool, Option<bool>)> {
    if v.is_undefined() || v.is_null() {
        return Ok((false, false, None));
    }
    let Ok(obj) = v8::Local::<v8::Object>::try_from(v) else {
        return Ok((v.boolean_value(scope), false, None));
    };
    fn get<'s>(scope: &mut Scope<'s, '_>, obj: v8::Local<'s, v8::Object>, key: &str) -> Result<Value<'s>> {
        let k = glue::name(scope, key);
        obj.get(scope, k.into()).ok_or(Error::Thrown)
    }
    let capture = get(scope, obj, "capture")?.boolean_value(scope);
    let once = get(scope, obj, "once")?.boolean_value(scope);
    let passive = get(scope, obj, "passive")?;
    let passive = (!passive.is_undefined()).then(|| passive.boolean_value(scope));
    Ok((capture, once, passive))
}

/// DOM's "default passive value": wheel and touch listeners on the
/// window, the document, its root element or its body are passive.
fn default_passive(scope: &mut Scope<'_, '_>, target: Target, ty: &str) -> bool {
    if !matches!(ty, "wheel" | "mousewheel" | "touchstart" | "touchmove") {
        return false;
    }
    let node = match target {
        Target::Window(_) => return true,
        Target::Node(n) => n,
        _ => return false,
    };
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    let doc = dom.node(node).owner;
    node == doc
        || dom.document_element(doc) == Some(node)
        || dom.find_html(doc, "body") == Some(node) && dom.parent(node) == dom.document_element(doc)
}

/// The `signal` of an options dictionary, if it is an `AbortSignal`.
fn signal(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Result<Option<Rc<RefCell<SignalState>>>> {
    let Ok(obj) = v8::Local::<v8::Object>::try_from(v) else {
        return Ok(None);
    };
    let k = glue::name(scope, "signal");
    let s = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
    if s.is_undefined() {
        return Ok(None);
    }
    let r = glue::to_platform(scope, s, iface::AbortSignal, "EventTarget.addEventListener")?;
    Ok(super::abort_signal::state(scope, r))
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
        let signal = signal(scope, options_arg)?;
        if let Some(s) = &signal
            && s.borrow().aborted
        {
            return Ok(());
        }
        let target = Target::from_platform(this);
        let passive = passive.unwrap_or_else(|| default_passive(scope, target, &r#type));
        let added = events::add_listener(scope, target, &r#type, callback, capture, once, passive);
        // A duplicate adds nothing, so the signal follows nothing.
        if let (Some(s), Some(l)) = (signal, added) {
            let mut s = s.borrow_mut();
            s.followers.retain(Follower::live);
            s.followers.push(Follower {
                target,
                listener: Rc::downgrade(&l),
            });
        }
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
