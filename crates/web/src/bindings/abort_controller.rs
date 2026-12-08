//! `AbortController`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::Impl;
use super::abort_signal::{SignalState, abort, new_signal};
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

struct Controller {
    state: Rc<RefCell<SignalState>>,
    signal: Cell<PlatformRef>,
}

fn controller(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<(Rc<RefCell<SignalState>>, PlatformRef)> {
    let host = glue::host(scope);
    let c = host
        .object::<Controller>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok((c.state.clone(), c.signal.get()))
}

impl AbortControllerImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>) -> Result<PlatformRef> {
        let state = Rc::new(RefCell::new(SignalState::default()));
        let signal = new_signal(scope, state.clone());
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(
            realm,
            iface::AbortController,
            Box::new(Controller {
                state,
                signal: Cell::new(signal),
            }),
        ))
    }

    fn get_signal(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let (state, mut signal) = controller(scope, this)?;
        let host = glue::host(scope);
        // The signal's object may have been freed while nothing held it;
        // a new one shares its state.
        if host.object::<super::abort_signal::Signal>(signal).is_none() {
            signal = new_signal(scope, state);
            if let Some(c) = host.object::<Controller>(this) {
                c.signal.set(signal);
            }
        }
        // While script holds the controller, its signal (and the listeners
        // on it) stays.
        let controller_obj = glue::wrap_platform(scope, this)?;
        let signal_obj = glue::wrap_platform(scope, signal)?;
        let key = v8::String::new(scope, "ircord.signal").ok_or(Error::Thrown)?;
        let key = v8::Private::for_api(scope, Some(key));
        controller_obj.set_private(scope, key, signal_obj.into());
        Ok(signal)
    }

    fn abort<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, reason: Value<'s>) -> Result<()> {
        let (state, signal) = controller(scope, this)?;
        abort(scope, &state, Some(signal), Some(reason));
        Ok(())
    }
}
