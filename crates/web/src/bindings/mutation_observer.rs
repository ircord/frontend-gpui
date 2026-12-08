//! `MutationObserver`. The document keeps a log of changes with what they
//! replaced (`dom::Record`) while any observer observes. After every call
//! from script into the engine ([`after_call`], from `glue::finish`) the
//! log is shared out to the interested observers, while the tree is as
//! the change left it, and a microtask delivers their records. Changes the
//! parser makes reach observers at the next call. An observer that
//! observes is kept alive until it disconnects.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use super::Impl;
use super::generated::*;
use super::mutation_record::RecordData;
use crate::dom::{NodeId, Record};
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, ToJs, Value};
use crate::js::values;

pub struct ObserverData {
    callback: v8::Global<v8::Function>,
    realm: RealmId,
    /// When it was made, among the page's observers: they are notified
    /// in this order.
    order: u64,
    /// Records not yet delivered.
    queue: RefCell<Vec<PlatformRef>>,
}

#[derive(Clone, Debug, Default)]
struct Options {
    child_list: bool,
    attributes: bool,
    character_data: bool,
    subtree: bool,
    attribute_old_value: bool,
    character_data_old_value: bool,
    attribute_filter: Option<Vec<String>>,
}

struct Registration {
    observer: PlatformRef,
    target: NodeId,
    options: Options,
}

#[derive(Default)]
struct Observers {
    registrations: RefCell<Vec<Registration>>,
    /// Observers with records waiting.
    pending: RefCell<Vec<PlatformRef>>,
    scheduled: Cell<bool>,
    made: Cell<u64>,
    /// Wrappers of observers that observe something.
    live: RefCell<HashMap<u32, v8::Global<v8::Object>>>,
}

fn options(scope: &mut Scope<'_, '_>, init: Value<'_>) -> Result<Options> {
    let flag = |scope: &mut Scope<'_, '_>, key: &str| -> Result<Option<bool>> {
        let init = v8::Local::new(scope, init);
        Ok(values::member(scope, init, key)?.map(|v| v.boolean_value(scope)))
    };
    let mut o = Options {
        child_list: flag(scope, "childList")?.unwrap_or(false),
        subtree: flag(scope, "subtree")?.unwrap_or(false),
        ..Default::default()
    };
    let attributes = flag(scope, "attributes")?;
    let character_data = flag(scope, "characterData")?;
    let attribute_old_value = flag(scope, "attributeOldValue")?;
    let character_data_old_value = flag(scope, "characterDataOldValue")?;
    let init_local = v8::Local::new(scope, init);
    if let Some(list) = values::member(scope, init_local, "attributeFilter")? {
        o.attribute_filter = Some(glue::to_sequence(scope, list, "MutationObserver.observe", |scope, v| {
            glue::to_string(scope, v)
        })?);
    }
    o.attributes = attributes.unwrap_or(attribute_old_value.is_some() || o.attribute_filter.is_some());
    o.character_data = character_data.unwrap_or(character_data_old_value.is_some());
    o.attribute_old_value = attribute_old_value.unwrap_or(false);
    o.character_data_old_value = character_data_old_value.unwrap_or(false);
    let fail = |m: &str| Err(Error::Type(format!("Failed to execute 'observe' on 'MutationObserver': {m}")));
    if !o.child_list && !o.attributes && !o.character_data {
        return fail("The options object must set at least one of 'attributes', 'characterData', or 'childList' to true.");
    }
    if o.attribute_old_value && !o.attributes {
        return fail("The options object may only set 'attributeOldValue' to true when 'attributes' is true or not present.");
    }
    if o.attribute_filter.is_some() && !o.attributes {
        return fail("The options object may only set 'attributeFilter' when 'attributes' is true or not present.");
    }
    if o.character_data_old_value && !o.character_data {
        return fail("The options object may only set 'characterDataOldValue' to true when 'characterData' is true or not present.");
    }
    Ok(o)
}

/// Share out what changed since the last call, and schedule delivery.
pub(crate) fn after_call(scope: &mut Scope<'_, '_>) {
    let host = glue::host(scope);
    let records = match host.dom.try_borrow_mut() {
        Ok(mut dom) if dom.has_records() => dom.take_records(),
        _ => return,
    };
    distribute(&host, records);
    let state = host.state::<Observers>();
    if !state.pending.borrow().is_empty()
        && !state.scheduled.replace(true)
        && let Some(f) = v8::Function::new(scope, deliver_callback)
    {
        scope.enqueue_microtask(f);
    }
}

fn distribute(host: &Host, records: Vec<Record>) {
    let state = host.state::<Observers>();
    for record in records {
        let target = match &record {
            Record::ChildList { target, .. } | Record::Attribute { target, .. } | Record::CharacterData { target, .. } => *target,
        };
        // Each interested observer once, with the old value if any of its
        // registrations asks for it.
        let mut interested: Vec<(PlatformRef, bool)> = Vec::new();
        {
            let dom = host.dom.borrow();
            let regs = state.registrations.borrow();
            let path = std::iter::once(target).chain(dom.ancestors(target));
            for node in path {
                for reg in regs.iter().filter(|r| r.target == node) {
                    let o = &reg.options;
                    if node != target && !o.subtree {
                        continue;
                    }
                    let (wanted, old) = match &record {
                        Record::ChildList { .. } => (o.child_list, false),
                        Record::Attribute { name, .. } => (
                            o.attributes
                                && o.attribute_filter
                                    .as_ref()
                                    .is_none_or(|f| name.ns.is_empty() && f.iter().any(|a| *a == *name.local)),
                            o.attribute_old_value,
                        ),
                        Record::CharacterData { .. } => (o.character_data, o.character_data_old_value),
                    };
                    if !wanted {
                        continue;
                    }
                    match interested.iter_mut().find(|(ob, _)| *ob == reg.observer) {
                        Some(entry) => entry.1 |= old,
                        None => interested.push((reg.observer, old)),
                    }
                }
            }
        }
        for (observer, old) in interested {
            let Some(realm) = host.object::<ObserverData>(observer).map(|o| o.realm) else {
                continue;
            };
            let data = RecordData::from_record(&record, old);
            let r = host.new_object(realm, iface::MutationRecord, Box::new(data));
            if let Some(o) = host.object::<ObserverData>(observer) {
                o.queue.borrow_mut().push(r);
            }
            let mut pending = state.pending.borrow_mut();
            if !pending.contains(&observer) {
                pending.push(observer);
            }
        }
    }
}

fn deliver_callback<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue<'s, v8::Value>,
) {
    let host = glue::host(scope);
    let late = host.dom.borrow_mut().take_records();
    distribute(&host, late);
    let state = host.state::<Observers>();
    state.scheduled.set(false);
    let mut observers = std::mem::take(&mut *state.pending.borrow_mut());
    observers.sort_by_key(|o| host.object::<ObserverData>(*o).map(|o| o.order));
    for observer in observers {
        let Some((callback, realm, records)) = host.object::<ObserverData>(observer).map(|o| {
            (o.callback.clone(), o.realm, std::mem::take(&mut *o.queue.borrow_mut()))
        }) else {
            continue;
        };
        if records.is_empty() || host.realm(realm).detached {
            continue;
        }
        crate::page::in_realm(scope, &host, realm, |scope| {
            let Ok(list) = records.to_js(scope) else {
                return;
            };
            let Ok(this) = observer.to_js(scope) else {
                return;
            };
            let f = v8::Local::new(scope, &callback);
            values::call_reporting(scope, f, this, &[list, this]);
        });
    }
}

/// Drop the observers of the document being left.
pub(crate) fn forget(host: &Host) {
    host.forget_state::<Observers>();
    host.dom.borrow_mut().record(false);
}

fn unregister(host: &Host, observer: PlatformRef) {
    let state = host.state::<Observers>();
    state.registrations.borrow_mut().retain(|r| r.observer != observer);
    state.live.borrow_mut().remove(&observer.id);
    if state.registrations.borrow().is_empty() {
        host.dom.borrow_mut().record(false);
    }
}

impl MutationObserverImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, callback: Value<'s>) -> Result<PlatformRef> {
        let f = v8::Local::<v8::Function>::try_from(callback).map_err(|_| {
            Error::Type("Failed to construct 'MutationObserver': parameter 1 is not of type 'Function'.".into())
        })?;
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        let made = &host.state::<Observers>().made;
        let order = made.get();
        made.set(order + 1);
        Ok(host.new_object(
            realm,
            iface::MutationObserver,
            Box::new(ObserverData {
                callback: v8::Global::new(scope, f),
                realm,
                order,
                queue: RefCell::new(Vec::new()),
            }),
        ))
    }

    fn observe<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, target: NodeId, init: Value<'s>) -> Result<()> {
        let o = options(scope, init)?;
        let host = glue::host(scope);
        if host.object::<ObserverData>(this).is_none() {
            return Err(Error::Type("Illegal invocation".into()));
        }
        // Records made before observing are not for this observer.
        after_call(scope);
        let state = host.state::<Observers>();
        {
            let mut regs = state.registrations.borrow_mut();
            match regs.iter_mut().find(|r| r.observer == this && r.target == target) {
                Some(r) => r.options = o,
                None => regs.push(Registration {
                    observer: this,
                    target,
                    options: o,
                }),
            }
        }
        host.dom.borrow_mut().record(true);
        if !state.live.borrow().contains_key(&this.id)
            && let Ok(obj) = glue::wrap_platform(scope, this)
        {
            let g = v8::Global::new(scope, obj);
            state.live.borrow_mut().insert(this.id, g);
        }
        Ok(())
    }

    fn disconnect(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        let host = glue::host(scope);
        // What happened before disconnecting is dropped with the rest.
        after_call(scope);
        if let Some(o) = host.object::<ObserverData>(this) {
            o.queue.borrow_mut().clear();
        }
        unregister(&host, this);
        Ok(())
    }

    fn take_records(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<PlatformRef>> {
        after_call(scope);
        let host = glue::host(scope);
        let o = host
            .object::<ObserverData>(this)
            .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
        Ok(std::mem::take(&mut *o.queue.borrow_mut()))
    }
}
