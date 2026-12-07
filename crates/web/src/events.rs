//! Event listeners and dispatch (the DOM standard's "dispatch", without
//! shadow trees), shared by every `EventTarget`: nodes, windows and other
//! platform objects.

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

use crate::bindings::generated::{self as idl, iface};
use crate::dom::{NodeData, NodeId};
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Node(NodeId),
    Window(RealmId),
    Object(u32),
}

impl Target {
    pub fn from_platform(r: PlatformRef) -> Target {
        if idl::IS_NODE[r.iface as usize] {
            Target::Node(NodeId(r.id))
        } else if Some(r.iface) == idl::GLOBAL {
            Target::Window(RealmId(r.id))
        } else {
            Target::Object(r.id)
        }
    }

    pub fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<v8::Local<'s, v8::Value>> {
        use glue::ToJs;
        match self {
            Target::Node(n) => n.to_js(scope),
            Target::Window(r) => r.to_js(scope),
            Target::Object(id) => {
                let host = glue::host(scope);
                let iface = host
                    .objects
                    .borrow()
                    .get(id as usize)
                    .and_then(|o| o.as_ref().map(|o| o.iface))
                    .ok_or(Error::Thrown)?;
                PlatformRef { iface, id }.to_js(scope)
            }
        }
    }
}

pub struct Listener {
    pub ty: String,
    /// A function, or an object with `handleEvent`.
    pub callback: v8::Global<v8::Value>,
    pub capture: bool,
    pub once: bool,
    pub passive: bool,
    pub removed: Cell<bool>,
    /// This entry stands for the target's event handler attribute
    /// (`onload`…), whose current value is in `Host::handlers`.
    pub handler: bool,
}

/// An event's state; subclasses keep theirs in `extra`.
pub struct EventData {
    pub ty: String,
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    pub target: Option<Target>,
    pub current_target: Option<Target>,
    pub phase: u16,
    pub stop: bool,
    pub stop_immediate: bool,
    pub canceled: bool,
    pub in_passive: bool,
    pub trusted: bool,
    pub time_stamp: f64,
    pub dispatching: bool,
    /// Where it travels, target first, while it is being dispatched
    /// (`composedPath()`); empty otherwise.
    pub path: Vec<Target>,
    pub extra: Option<Box<dyn Any>>,
}

impl EventData {
    pub fn new(ty: &str, bubbles: bool, cancelable: bool, time_stamp: f64) -> Self {
        Self {
            ty: ty.to_string(),
            bubbles,
            cancelable,
            composed: false,
            target: None,
            current_target: None,
            phase: 0,
            stop: false,
            stop_immediate: false,
            canceled: false,
            in_passive: false,
            trusted: false,
            time_stamp,
            dispatching: false,
            path: Vec::new(),
            extra: None,
        }
    }
}

pub const NONE: u16 = 0;
pub const CAPTURING: u16 = 1;
pub const AT_TARGET: u16 = 2;
pub const BUBBLING: u16 = 3;

/// Add a listener unless the same one (type, callback, capture) is there.
pub fn add_listener(
    scope: &mut Scope<'_, '_>,
    target: Target,
    ty: &str,
    callback: v8::Local<v8::Value>,
    capture: bool,
    once: bool,
    passive: bool,
) {
    if !callback.is_function() && !callback.is_object() {
        return;
    }
    let host = glue::host(scope);
    let mut all = host.listeners.borrow_mut();
    let list = all.entry(target).or_default();
    for l in list.iter() {
        if !l.handler && l.ty == ty && l.capture == capture {
            let existing = v8::Local::new(scope, &l.callback);
            if existing.strict_equals(callback) {
                return;
            }
        }
    }
    list.push(Rc::new(Listener {
        ty: ty.to_string(),
        callback: v8::Global::new(scope, callback),
        capture,
        once,
        passive,
        removed: Cell::new(false),
        handler: false,
    }));
}

pub fn remove_listener(
    scope: &mut Scope<'_, '_>,
    target: Target,
    ty: &str,
    callback: v8::Local<v8::Value>,
    capture: bool,
) {
    let host = glue::host(scope);
    let mut all = host.listeners.borrow_mut();
    let Some(list) = all.get_mut(&target) else {
        return;
    };
    list.retain(|l| {
        let same = !l.handler
            && l.ty == ty
            && l.capture == capture
            && v8::Local::new(scope, &l.callback).strict_equals(callback);
        if same {
            l.removed.set(true);
        }
        !same
    });
}

/// Set (or with `None` clear) an event handler attribute such as `onload`.
pub fn set_handler(
    scope: &mut Scope<'_, '_>,
    target: Target,
    ty: &str,
    value: Option<v8::Local<v8::Value>>,
) {
    let host = glue::host(scope);
    let key = (target, ty.to_string());
    match value.filter(|v| v.is_function() || v.is_object()) {
        Some(v) => {
            let fresh = host
                .handlers
                .borrow_mut()
                .insert(key, v8::Global::new(scope, v))
                .is_none();
            // The handler's place among the listeners is where it was first
            // set.
            if fresh {
                let mut all = host.listeners.borrow_mut();
                let list = all.entry(target).or_default();
                if !list.iter().any(|l| l.handler && l.ty == ty) {
                    let undefined: v8::Local<v8::Value> = v8::undefined(scope).into();
                    list.push(Rc::new(Listener {
                        ty: ty.to_string(),
                        callback: v8::Global::new(scope, undefined),
                        capture: false,
                        once: false,
                        passive: false,
                        removed: Cell::new(false),
                        handler: true,
                    }));
                }
            }
        }
        None => {
            host.handlers.borrow_mut().remove(&key);
        }
    }
}

pub fn get_handler<'s>(
    scope: &mut Scope<'s, '_>,
    target: Target,
    ty: &str,
) -> v8::Local<'s, v8::Value> {
    let host = glue::host(scope);
    let handlers = host.handlers.borrow();
    match handlers.get(&(target, ty.to_string())) {
        Some(g) => v8::Local::new(scope, g),
        None => v8::null(scope).into(),
    }
}

/// Where an event at `target` travels, target first.
fn path(host: &Host, target: Target, ty: &str) -> Vec<Target> {
    let mut out = vec![target];
    if let Target::Node(n) = target {
        let dom = host.dom.borrow();
        let mut last = n;
        for a in dom.ancestors(n) {
            out.push(Target::Node(a));
            last = a;
        }
        // A document's parent is its window, except for `load`.
        if matches!(dom.node(last).data, NodeData::Document(_))
            && ty != "load"
            && let Some(realm) = host.realm_of_document(last)
        {
            out.push(Target::Window(realm));
        }
    }
    out
}

/// Make a new event object in the current realm.
pub fn new_event(scope: &mut Scope<'_, '_>, iface: u16, data: EventData) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface, Box::new(data))
}

/// Fire a plain `Event` from the engine or the person (`isTrusted`);
/// false when a listener canceled it.
pub fn fire(
    scope: &mut Scope<'_, '_>,
    target: Target,
    ty: &str,
    bubbles: bool,
    cancelable: bool,
) -> bool {
    fire_as(scope, target, ty, bubbles, cancelable, true)
}

/// Fire a plain `Event` a script asked for (`click()`, `focus()`): not
/// trusted, as it is not the person's doing.
pub fn fire_synthetic(
    scope: &mut Scope<'_, '_>,
    target: Target,
    ty: &str,
    bubbles: bool,
    cancelable: bool,
) -> bool {
    fire_as(scope, target, ty, bubbles, cancelable, false)
}

fn fire_as(
    scope: &mut Scope<'_, '_>,
    target: Target,
    ty: &str,
    bubbles: bool,
    cancelable: bool,
    trusted: bool,
) -> bool {
    let host = glue::host(scope);
    let mut data = EventData::new(ty, bubbles, cancelable, host.now_ms());
    data.trusted = trusted;
    let event = new_event(scope, iface::Event, data);
    let result = dispatch(scope, event, target).unwrap_or(true);
    // Most events reach no listener; those leave nothing behind.
    host.free_unseen(event);
    result
}

/// Dispatch `event` at `target`; false when it was canceled.
pub fn dispatch(scope: &mut Scope<'_, '_>, event: PlatformRef, target: Target) -> Result<bool> {
    let host = glue::host(scope);
    let (ty, bubbles) = {
        let mut e = host
            .object_mut::<EventData>(event)
            .ok_or_else(|| Error::Type("not an Event".into()))?;
        if e.dispatching {
            return Err(Error::Dom(
                "InvalidStateError",
                "The event is already being dispatched.".into(),
            ));
        }
        e.dispatching = true;
        e.target = Some(target);
        (e.ty.clone(), e.bubbles)
    };
    let path = path(&host, target, &ty);
    if let Some(mut e) = host.object_mut::<EventData>(event) {
        e.path = path.clone();
    }
    let set_phase = |phase: u16, current: Option<Target>| {
        if let Some(mut e) = host.object_mut::<EventData>(event) {
            e.phase = phase;
            e.current_target = current;
        }
    };
    let stopped = || host.object::<EventData>(event).is_some_and(|e| e.stop);

    // Capturing, from the top down to the target's parent.
    for &t in path.iter().skip(1).rev() {
        if stopped() {
            break;
        }
        set_phase(CAPTURING, Some(t));
        invoke(scope, &host, event, t, &ty, Some(true));
    }
    if !stopped() {
        set_phase(AT_TARGET, Some(target));
        invoke(scope, &host, event, target, &ty, Some(true));
        if !stopped() {
            invoke(scope, &host, event, target, &ty, Some(false));
        }
    }
    if bubbles {
        for &t in path.iter().skip(1) {
            if stopped() {
                break;
            }
            set_phase(BUBBLING, Some(t));
            invoke(scope, &host, event, t, &ty, Some(false));
        }
    }
    let canceled = {
        let mut e = host.object_mut::<EventData>(event).ok_or(Error::Thrown)?;
        e.phase = NONE;
        e.current_target = None;
        e.dispatching = false;
        e.path.clear();
        e.stop = false;
        e.stop_immediate = false;
        e.canceled
    };
    Ok(!canceled)
}

/// Run the listeners of `target` for `ty`; `capture` picks capturing or
/// bubbling ones.
fn invoke(
    scope: &mut Scope<'_, '_>,
    host: &Host,
    event: PlatformRef,
    target: Target,
    ty: &str,
    capture: Option<bool>,
) {
    let list: Vec<Rc<Listener>> = host
        .listeners
        .borrow()
        .get(&target)
        .map(|l| {
            l.iter()
                .filter(|l| l.ty == ty && capture.is_none_or(|c| c == l.capture))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if list.is_empty() {
        return;
    }
    let Ok(this) = target.to_js(scope) else {
        return;
    };
    let Ok(event_obj) = event.to_js_value(scope) else {
        return;
    };
    for l in list {
        if l.removed.get() {
            continue;
        }
        if host
            .object::<EventData>(event)
            .is_some_and(|e| e.stop_immediate)
        {
            break;
        }
        if l.once {
            l.removed.set(true);
            if let Some(list) = host.listeners.borrow_mut().get_mut(&target) {
                list.retain(|x| !Rc::ptr_eq(x, &l));
            }
        }
        let callback = if l.handler {
            let handlers = host.handlers.borrow();
            match handlers.get(&(target, ty.to_string())) {
                Some(g) => v8::Local::new(scope, g),
                None => continue,
            }
        } else {
            v8::Local::new(scope, &l.callback)
        };
        if let Some(mut e) = host.object_mut::<EventData>(event) {
            e.in_passive = l.passive;
        }
        v8::tc_scope!(let tc, scope);
        let result = if let Ok(f) = v8::Local::<v8::Function>::try_from(callback) {
            f.call(tc, this, &[event_obj])
        } else if let Ok(obj) = v8::Local::<v8::Object>::try_from(callback) {
            let k = glue::name(tc, "handleEvent");
            match obj
                .get(tc, k.into())
                .and_then(|f| v8::Local::<v8::Function>::try_from(f).ok())
            {
                Some(f) => f.call(tc, obj.into(), &[event_obj]),
                None => None,
            }
        } else {
            None
        };
        if let Some(exception) = tc.exception() {
            let message = tc.message();
            let text = glue::describe_exception(tc, exception, message);
            host.diagnostics.borrow_mut().error(text);
        } else if l.handler
            && let Some(r) = result
            && r.is_false()
            && let Some(mut e) = host.object_mut::<EventData>(event)
            && e.cancelable
        {
            // An event handler that returns false cancels the event.
            e.canceled = true;
        }
        if let Some(mut e) = host.object_mut::<EventData>(event) {
            e.in_passive = false;
        }
    }
}

trait ToJsValue {
    fn to_js_value<'s>(self, scope: &mut Scope<'s, '_>) -> Result<v8::Local<'s, v8::Value>>;
}

impl ToJsValue for PlatformRef {
    fn to_js_value<'s>(self, scope: &mut Scope<'s, '_>) -> Result<v8::Local<'s, v8::Value>> {
        glue::ToJs::to_js(self, scope)
    }
}
