//! `MessagePort`: one end of a channel. A message is cloned when it is
//! posted ([`crate::clone`]) and read in the receiving port's realm in a
//! task of its own. A port receives once it is started (`start()`, or
//! setting `onmessage`); until then messages wait on it. A started port
//! is kept alive until it is closed or transferred, listener or not: a
//! browser keeps one alive while it has a listener, and a started port
//! without one receives nothing script can see, so the two differ only in
//! memory.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::Impl;
use super::generated::*;
use crate::clone::{self, Serialized};
use crate::events::{self, Target};
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Args, Error, PlatformRef, Result, Scope, Value};

pub struct PortData {
    pub entangled: Cell<Option<PlatformRef>>,
    pub started: Cell<bool>,
    /// Closed, or transferred to another port: it neither sends nor
    /// receives any more.
    pub detached: Cell<bool>,
    /// Messages that arrived before the port started.
    pub queue: RefCell<Vec<Serialized>>,
}

/// Started ports' wrappers, kept until the port closes or moves.
#[derive(Default)]
struct Live {
    ports: RefCell<HashMap<u32, v8::Global<v8::Object>>>,
}

/// Let go of the started ports of the document being left.
pub(crate) fn forget(host: &Host) {
    host.forget_state::<Live>();
}

pub(crate) fn new_port(host: &Host, realm: RealmId) -> PlatformRef {
    host.new_object(
        realm,
        iface::MessagePort,
        Box::new(PortData {
            entangled: Cell::new(None),
            started: Cell::new(false),
            detached: Cell::new(false),
            queue: RefCell::new(Vec::new()),
        }),
    )
}

pub(crate) fn entangle(host: &Host, a: PlatformRef, b: PlatformRef) {
    if let Some(d) = host.object::<PortData>(a) {
        d.entangled.set(Some(b));
    }
    if let Some(d) = host.object::<PortData>(b) {
        d.entangled.set(Some(a));
    }
}

fn realm_of(host: &Host, p: PlatformRef) -> Option<RealmId> {
    host.objects
        .borrow()
        .get(p.id as usize)
        .and_then(|o| o.as_ref().map(|o| o.realm))
}

pub(crate) fn is_detached(scope: &mut Scope<'_, '_>, p: PlatformRef) -> bool {
    glue::host(scope)
        .object::<PortData>(p)
        .is_none_or(|d| d.detached.get())
}

fn keep(scope: &mut Scope<'_, '_>, p: PlatformRef) {
    let host = glue::host(scope);
    if host.state::<Live>().ports.borrow().contains_key(&p.id) {
        return;
    }
    if let Ok(obj) = glue::wrap_platform(scope, p) {
        let g = v8::Global::new(scope, obj);
        host.state::<Live>().ports.borrow_mut().insert(p.id, g);
    }
}

fn release(host: &Host, p: PlatformRef) {
    host.state::<Live>().ports.borrow_mut().remove(&p.id);
}

/// Move port `p` into realm `to`, as a transfer does: a new port takes
/// its place in the channel, with the messages still waiting on it, and
/// `p` is left detached. Returns the new port.
pub(crate) fn transfer(scope: &mut Scope<'_, '_>, p: PlatformRef, to: RealmId) -> PlatformRef {
    let host = glue::host(scope);
    let (partner, waiting) = match host.object::<PortData>(p) {
        Some(d) => {
            d.detached.set(true);
            (d.entangled.take(), d.queue.take())
        }
        None => (None, Vec::new()),
    };
    release(&host, p);
    let moved = new_port(&host, to);
    if let Some(partner) = partner {
        entangle(&host, moved, partner);
    }
    if let Some(d) = host.object::<PortData>(moved) {
        *d.queue.borrow_mut() = waiting;
    }
    moved
}

/// Post `message` from `from` to the port it is entangled with.
fn post<'s>(scope: &mut Scope<'s, '_>, from: PlatformRef, message: Value<'s>, transfer: Value<'s>) -> Result<()> {
    let host = glue::host(scope);
    let target = host
        .object::<PortData>(from)
        .and_then(|d| (!d.detached.get()).then(|| d.entangled.get()).flatten());
    // A port cannot be sent through itself.
    if !transfer.is_null_or_undefined() {
        let items = glue::to_sequence(scope, transfer, "MessagePort.postMessage", |_, v| Ok(v))?;
        for v in items {
            if let Ok(o) = v8::Local::<v8::Object>::try_from(v)
                && glue::fields(scope, o) == Some((from.iface, from.id))
            {
                return Err(Error::Dom(
                    "DataCloneError",
                    "Failed to execute 'postMessage' on 'MessagePort': Port at index 0 contains the source port.".into(),
                ));
            }
        }
    }
    let realm = target
        .and_then(|t| realm_of(&host, t))
        .unwrap_or_else(|| glue::current_realm(scope));
    let s = clone::serialize(scope, message, transfer, realm)?;
    if let Some(target) = target {
        arrive(&host, target, s);
    }
    Ok(())
}

/// A message reached `port`: delivered in a task when it is started,
/// kept until then.
fn arrive(host: &Rc<Host>, port: PlatformRef, s: Serialized) {
    let started = match host.object::<PortData>(port) {
        Some(d) if d.detached.get() => return,
        Some(d) => d.started.get(),
        None => return,
    };
    if !started {
        if let Some(d) = host.object::<PortData>(port) {
            d.queue.borrow_mut().push(s);
        }
        return;
    }
    let Some(realm) = realm_of(host, port) else {
        return;
    };
    let h = host.clone();
    host.queue_task(realm, Box::new(move |scope| deliver(scope, &h, port, s)));
}

fn deliver(scope: &mut v8::PinScope<'_, '_>, host: &Host, port: PlatformRef, s: Serialized) {
    if host.object::<PortData>(port).is_none_or(|d| d.detached.get()) {
        return;
    }
    let data = {
        v8::tc_scope!(let tc, scope);
        let data = clone::deserialize(tc, &s).ok();
        if tc.has_caught() {
            tc.reset();
        }
        data.map(|d| v8::Global::new(tc, d))
    };
    match data {
        Some(d) => {
            let d = v8::Local::new(scope, &d);
            super::message_event::fire(scope, Target::Object(port.id), "message", d, "", None, s.ports);
        }
        None => {
            let undefined = v8::undefined(scope).into();
            super::message_event::fire(scope, Target::Object(port.id), "messageerror", undefined, "", None, Vec::new());
        }
    }
}

fn start(scope: &mut Scope<'_, '_>, port: PlatformRef) {
    let host = glue::host(scope);
    let waiting = match host.object::<PortData>(port) {
        Some(d) if d.started.get() || d.detached.get() => return,
        Some(d) => {
            d.started.set(true);
            d.queue.take()
        }
        None => return,
    };
    keep(scope, port);
    for s in waiting {
        arrive(&host, port, s);
    }
}

impl MessagePortImpl for Impl {
    fn post_message<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, args: &Args<'s>) -> Result<Value<'s>> {
        glue::require_args(args, 1, "MessagePort.postMessage")?;
        let message = args.get(0);
        let second = args.get(1);
        // `postMessage(message, transfer)` or `postMessage(message, options)`.
        let transfer = if second.is_array() {
            second
        } else {
            clone::transfer_option(scope, second)?
        };
        post(scope, this, message, transfer)?;
        Ok(v8::undefined(scope).into())
    }

    fn start(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        start(scope, this);
        Ok(())
    }

    fn close(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        let host = glue::host(scope);
        let partner = host.object::<PortData>(this).and_then(|d| {
            d.detached.set(true);
            d.queue.borrow_mut().clear();
            d.entangled.take()
        });
        if let Some(p) = partner
            && let Some(d) = host.object::<PortData>(p)
        {
            d.entangled.set(None);
        }
        release(&host, this);
        if let Some(p) = partner {
            release(&host, p);
        }
        Ok(())
    }

    fn get_onmessage<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        Ok(events::get_handler(scope, Target::Object(this.id), "message"))
    }

    fn set_onmessage<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, value: Value<'s>) -> Result<()> {
        events::set_handler(scope, Target::Object(this.id), "message", Some(value));
        // Setting the handler starts the port.
        if value.is_function() || value.is_object() {
            start(scope, this);
        }
        Ok(())
    }

    fn get_onmessageerror<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        Ok(events::get_handler(scope, Target::Object(this.id), "messageerror"))
    }

    fn set_onmessageerror<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, value: Value<'s>) -> Result<()> {
        events::set_handler(scope, Target::Object(this.id), "messageerror", Some(value));
        Ok(())
    }
}
