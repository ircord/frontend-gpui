//! `Event`.

use super::Impl;
use super::generated::*;
use crate::events::{EventData, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&mut EventData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let mut e = host
        .object_mut::<EventData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&mut e))
}

fn target_ref(scope: &mut Scope<'_, '_>, t: Option<Target>) -> Option<PlatformRef> {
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

fn flag(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<bool> {
    let Ok(obj) = v8::Local::<v8::Object>::try_from(dict) else {
        return Ok(false);
    };
    let k = glue::name(scope, key);
    Ok(obj.get(scope, k.into()).ok_or(Error::Thrown)?.boolean_value(scope))
}

impl EventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let mut data = EventData::new(&r#type, flag(scope, init, "bubbles")?, flag(scope, init, "cancelable")?, host.now_ms());
        data.composed = flag(scope, init, "composed")?;
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::Event, Box::new(data)))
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
            e.ty = r#type;
            e.bubbles = bubbles.unwrap_or(false);
            e.cancelable = cancelable.unwrap_or(false);
            e.stop = false;
            e.stop_immediate = false;
            e.canceled = false;
            e.trusted = false;
            e.target = None;
        })
    }
}
