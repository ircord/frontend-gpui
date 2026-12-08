//! `AbortSignal`: aborted once, with a reason; listeners added with it
//! (`addEventListener(…, {signal})`) go when it aborts.

use std::cell::RefCell;
use std::rc::Rc;

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use crate::events::{self, EventData, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

/// A listener to remove when the signal aborts: that very listener, held
/// weakly so a listener removed before then is not kept.
pub(crate) struct Follower {
    pub target: Target,
    pub listener: std::rc::Weak<events::Listener>,
}

impl Follower {
    /// Still in its target's list.
    pub fn live(&self) -> bool {
        self.listener.upgrade().is_some_and(|l| !l.removed.get())
    }
}

#[derive(Default)]
pub(crate) struct SignalState {
    pub aborted: bool,
    pub reason: Option<v8::Global<v8::Value>>,
    pub followers: Vec<Follower>,
}

/// A signal's data: its state, shared with its controller so aborting
/// works even after the signal's object is gone.
pub(crate) struct Signal(pub Rc<RefCell<SignalState>>);

pub(crate) fn state(scope: &mut Scope<'_, '_>, signal: PlatformRef) -> Option<Rc<RefCell<SignalState>>> {
    glue::host(scope).object::<Signal>(signal).map(|s| s.0.clone())
}

/// A new signal object for `state`.
pub(crate) fn new_signal(scope: &mut Scope<'_, '_>, state: Rc<RefCell<SignalState>>) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface::AbortSignal, Box::new(Signal(state)))
}

/// Abort: keep the reason (an `AbortError` when there is none), drop the
/// listeners that follow the signal, then fire `abort` at it.
pub(crate) fn abort(
    scope: &mut Scope<'_, '_>,
    state: &Rc<RefCell<SignalState>>,
    signal: Option<PlatformRef>,
    reason: Option<Value<'_>>,
) {
    if state.borrow().aborted {
        return;
    }
    let reason = match reason.filter(|r| !r.is_undefined()) {
        Some(r) => v8::Local::new(scope, r),
        None => glue::dom_exception(scope, "AbortError", "signal is aborted without reason"),
    };
    let followers = {
        let mut s = state.borrow_mut();
        s.aborted = true;
        s.reason = Some(v8::Global::new(scope, reason));
        std::mem::take(&mut s.followers)
    };
    for f in followers {
        if let Some(l) = f.listener.upgrade() {
            events::remove_listener_exact(scope, f.target, &l);
        }
    }
    if let Some(signal) = signal {
        let host = glue::host(scope);
        if host.object::<Signal>(signal).is_some() {
            let data = EventData::new("abort", false, false, host.now_ms());
            events::fire_trusted(scope, Target::Object(signal.id), iface::Event, data);
        }
    }
}

impl AbortSignalImpl for Impl {
    fn static_abort<'s>(scope: &mut Scope<'s, '_>, reason: Value<'s>) -> Result<PlatformRef> {
        let state = Rc::new(RefCell::new(SignalState::default()));
        let signal = new_signal(scope, state.clone());
        abort(scope, &state, None, Some(reason));
        Ok(signal)
    }

    fn get_aborted(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        let s = state(scope, this).ok_or_else(|| Error::Type("Illegal invocation".into()))?;
        let aborted = s.borrow().aborted;
        Ok(aborted)
    }

    fn get_reason<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let s = state(scope, this).ok_or_else(|| Error::Type("Illegal invocation".into()))?;
        let reason = s.borrow().reason.clone();
        Ok(match reason {
            Some(g) => v8::Local::new(scope, &g),
            None => v8::undefined(scope).into(),
        })
    }

    fn throw_if_aborted(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        let s = state(scope, this).ok_or_else(|| Error::Type("Illegal invocation".into()))?;
        let reason = s.borrow().reason.clone();
        match reason {
            Some(g) => {
                let r = v8::Local::new(scope, &g);
                scope.throw_exception(r);
                Err(Error::Thrown)
            }
            None => Ok(()),
        }
    }

    handlers!(|r: PlatformRef| Target::Object(r.id), PlatformRef;
        get_onabort set_onabort "abort",
    );
}
