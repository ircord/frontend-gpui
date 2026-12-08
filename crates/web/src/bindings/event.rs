//! `Event`, and what its subclasses share: reading init dictionaries and
//! the UI event fields (`crate::events::UiFields`).

use super::Impl;
use super::generated::*;
use crate::events::{EventData, Target, UiFields};
use crate::host::RealmId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

pub(crate) fn target_ref(scope: &mut Scope<'_, '_>, t: Option<Target>) -> Option<PlatformRef> {
    let host = glue::host(scope);
    t.map(|t| match t {
        Target::Node(n) => PlatformRef {
            iface: super::interface_for_node(host.dom.borrow().node(n)),
            id: n.0,
        },
        Target::Window(r) => PlatformRef {
            iface: GLOBAL.expect("a global interface"),
            id: r.0,
        },
        Target::Object(id) => PlatformRef {
            iface: host
                .objects
                .borrow()
                .get(id as usize)
                .and_then(|o| o.as_ref().map(|o| o.iface))
                .unwrap_or(iface::EventTarget),
            id,
        },
    })
}

/// A member of an init dictionary; `None` when it is missing or
/// `undefined`, as for an absent dictionary.
pub(crate) fn member<'s>(scope: &mut Scope<'s, '_>, dict: Value<'s>, key: &str) -> Result<Option<Value<'s>>> {
    if dict.is_null_or_undefined() {
        return Ok(None);
    }
    let Ok(obj) = v8::Local::<v8::Object>::try_from(dict) else {
        return Err(Error::Type("The event's init dictionary is not an object.".into()));
    };
    let k = glue::name(scope, key);
    let v = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
    Ok((!v.is_undefined()).then_some(v))
}

pub(crate) fn init_bool(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<bool> {
    let dict = v8::Local::new(scope, dict);
    Ok(member(scope, dict, key)?.is_some_and(|v| v.boolean_value(scope)))
}

/// A `double` member: WebIDL's restricted double refuses NaN and the
/// infinities.
pub(crate) fn init_f64(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<f64> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) => restricted(scope, v, key),
        None => Ok(0.0),
    }
}

/// A restricted `double`.
pub(crate) fn restricted(scope: &mut Scope<'_, '_>, v: Value<'_>, key: &str) -> Result<f64> {
    let n = glue::to_f64(scope, v)?;
    if n.is_finite() {
        Ok(n)
    } else {
        Err(Error::Type(format!("The '{key}' member is not a finite number.")))
    }
}

/// An `unrestricted double` member (`DOMRectInit`).
pub(crate) fn init_unrestricted_f64(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<f64> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) => glue::to_f64(scope, v),
        None => Ok(0.0),
    }
}

pub(crate) fn init_i32(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<i32> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) => glue::to_i32(scope, v),
        None => Ok(0),
    }
}

pub(crate) fn init_u32(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<u32> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) => glue::to_u32(scope, v),
        None => Ok(0),
    }
}

/// A `DOMString` member: `null` is the string "null", as WebIDL converts
/// it; absent is `None`.
pub(crate) fn init_string(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<Option<String>> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) => glue::to_string(scope, v).map(Some),
        None => Ok(None),
    }
}

/// A `DOMString?` member: `null` and absent are both `None`.
pub(crate) fn init_nullable_string(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<Option<String>> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) if v.is_null() => Ok(None),
        Some(v) => glue::to_string(scope, v).map(Some),
        None => Ok(None),
    }
}

/// An `EventTarget?` member.
pub(crate) fn init_target(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<Option<Target>> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) if !v.is_null() => {
            let r = glue::to_platform(scope, v, iface::EventTarget, key)?;
            Ok(Some(Target::from_platform(r)))
        }
        _ => Ok(None),
    }
}

/// A `Window?` member.
pub(crate) fn init_view(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<Option<RealmId>> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) if !v.is_null() => {
            let window = GLOBAL.expect("a global interface");
            let r = glue::to_platform(scope, v, window, key)?;
            Ok(Some(RealmId(r.id)))
        }
        _ => Ok(None),
    }
}

/// DOM's "initialize" an event, which every legacy `init*Event` runs
/// first: flags cleared, untrusted, no target.
pub(crate) fn initialize(e: &mut EventData, ty: String, bubbles: Option<bool>, cancelable: Option<bool>) {
    e.ty = ty;
    e.bubbles = bubbles.unwrap_or(false);
    e.cancelable = cancelable.unwrap_or(false);
    e.stop = false;
    e.stop_immediate = false;
    e.canceled = false;
    e.trusted = false;
    e.target = None;
}

/// An event's state from an `EventInit`.
pub(crate) fn base(scope: &mut Scope<'_, '_>, ty: &str, init: Value<'_>) -> Result<EventData> {
    let host = glue::host(scope);
    let mut data = EventData::new(
        ty,
        init_bool(scope, init, "bubbles")?,
        init_bool(scope, init, "cancelable")?,
        host.now_ms(),
    );
    data.composed = init_bool(scope, init, "composed")?;
    Ok(data)
}

/// `UIEventInit`'s and `EventModifierInit`'s members.
pub(crate) fn ui_init(scope: &mut Scope<'_, '_>, init: Value<'_>, ui: &mut UiFields) -> Result<()> {
    ui.view = init_view(scope, init, "view")?;
    ui.detail = init_i32(scope, init, "detail")?;
    ui.ctrl = init_bool(scope, init, "ctrlKey")?;
    ui.shift = init_bool(scope, init, "shiftKey")?;
    ui.alt = init_bool(scope, init, "altKey")?;
    ui.meta = init_bool(scope, init, "metaKey")?;
    Ok(())
}

/// `MouseEventInit`'s members.
pub(crate) fn mouse_init(scope: &mut Scope<'_, '_>, init: Value<'_>, ui: &mut UiFields) -> Result<()> {
    ui_init(scope, init, ui)?;
    ui.screen_x = init_f64(scope, init, "screenX")?;
    ui.screen_y = init_f64(scope, init, "screenY")?;
    ui.client_x = init_f64(scope, init, "clientX")?;
    ui.client_y = init_f64(scope, init, "clientY")?;
    ui.movement_x = init_f64(scope, init, "movementX")?;
    ui.movement_y = init_f64(scope, init, "movementY")?;
    ui.button = init_i32(scope, init, "button")?;
    // `unsigned short`: modulo 2¹⁶.
    ui.buttons = init_u32(scope, init, "buttons")? & 0xFFFF;
    ui.related_target = init_target(scope, init, "relatedTarget")?;
    Ok(())
}

/// A new event of interface `iface` in the current realm.
pub(crate) fn make(scope: &mut Scope<'_, '_>, iface: u16, data: EventData) -> PlatformRef {
    crate::events::new_event(scope, iface, data)
}

/// Read or change an event's UI fields.
pub(crate) fn with_ui<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&mut UiFields) -> R) -> Result<R> {
    with(scope, this, |e| f(e.ui()))
}

pub(crate) fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&mut EventData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let mut e = host
        .object_mut::<EventData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&mut e))
}

/// `getModifierState`'s answer from the four modifier flags.
pub(crate) fn modifier_state(ui: &UiFields, key: &str) -> bool {
    match key {
        "Control" => ui.ctrl,
        "Shift" => ui.shift,
        "Alt" => ui.alt,
        "Meta" => ui.meta,
        _ => false,
    }
}

impl EventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let data = base(scope, &r#type, init)?;
        Ok(make(scope, iface::Event, data))
    }

    fn get_type(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |e| e.ty.clone())
    }

    fn get_target(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<PlatformRef>> {
        let t = with(scope, this, |e| e.target)?;
        Ok(target_ref(scope, t))
    }

    fn get_src_element(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<PlatformRef>> {
        <Impl as EventImpl>::get_target(scope, this)
    }

    fn get_current_target(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<PlatformRef>> {
        let t = with(scope, this, |e| e.current_target)?;
        Ok(target_ref(scope, t))
    }

    fn composed_path(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<PlatformRef>> {
        let path = with(scope, this, |e| e.path.clone())?;
        Ok(path
            .into_iter()
            .filter_map(|t| target_ref(scope, Some(t)))
            .collect())
    }

    fn get_event_phase(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |e| e.phase as u32)
    }

    fn stop_propagation(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        with(scope, this, |e| e.stop = true)
    }

    fn get_cancel_bubble(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |e| e.stop)
    }

    fn set_cancel_bubble(scope: &mut Scope<'_, '_>, this: PlatformRef, value: bool) -> Result<()> {
        with(scope, this, |e| {
            if value {
                e.stop = true
            }
        })
    }

    fn stop_immediate_propagation(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        with(scope, this, |e| {
            e.stop = true;
            e.stop_immediate = true;
        })
    }

    fn get_bubbles(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |e| e.bubbles)
    }

    fn get_cancelable(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |e| e.cancelable)
    }

    fn get_return_value(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |e| !e.canceled)
    }

    fn set_return_value(scope: &mut Scope<'_, '_>, this: PlatformRef, value: bool) -> Result<()> {
        with(scope, this, |e| {
            if !value && e.cancelable && !e.in_passive {
                e.canceled = true
            }
        })
    }

    fn prevent_default(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        with(scope, this, |e| {
            if e.cancelable && !e.in_passive {
                e.canceled = true
            }
        })
    }

    fn get_default_prevented(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |e| e.canceled)
    }

    fn get_composed(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |e| e.composed)
    }

    fn get_is_trusted(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |e| e.trusted)
    }

    fn get_time_stamp(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |e| e.time_stamp)
    }

    fn init_event(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        r#type: String,
        bubbles: Option<bool>,
        cancelable: Option<bool>,
    ) -> Result<()> {
        with(scope, this, |e| {
            if e.dispatching {
                return;
            }
            initialize(e, r#type, bubbles, cancelable);
        })
    }
}

/// Getters of UI event fields: `name: Type = |fields| expression;`.
macro_rules! ui_getters {
    ($($get:ident: $ty:ty = |$u:ident| $e:expr;)*) => {
        $(
            fn $get(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<$ty> {
                super::event::with_ui(scope, this, |$u| $e)
            }
        )*
    };
}
pub(crate) use ui_getters;
