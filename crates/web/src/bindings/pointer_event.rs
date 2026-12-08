//! `PointerEvent`.

use super::Impl;
use super::event::{base, init_bool, init_f64, init_i32, init_string, make, member, mouse_init, restricted, ui_getters};
use super::event::with;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

/// A `sequence<PointerEvent>` member of `PointerEventInit`.
fn events_member<'s>(scope: &mut Scope<'s, '_>, init: Value<'s>, key: &str) -> Result<Vec<PlatformRef>> {
    let Some(v) = member(scope, init, key)? else {
        return Ok(Vec::new());
    };
    let Ok(list) = v8::Local::<v8::Array>::try_from(v) else {
        return Err(Error::Type(format!("The '{key}' member is not a sequence.")));
    };
    (0..list.length())
        .map(|i| {
            let item = list.get_index(scope, i).ok_or(Error::Thrown)?;
            glue::to_platform(scope, item, iface::PointerEvent, key)
        })
        .collect()
}

impl PointerEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        mouse_init(scope, init, data.ui())?;
        let pointer_id = init_i32(scope, init, "pointerId")?;
        let width = match member(scope, init, "width")? {
            Some(v) => restricted(scope, v, "width")?,
            None => 1.0,
        };
        let height = match member(scope, init, "height")? {
            Some(v) => restricted(scope, v, "height")?,
            None => 1.0,
        };
        let pressure = init_f64(scope, init, "pressure")?;
        let tangential = init_f64(scope, init, "tangentialPressure")?;
        let tilt_x = init_i32(scope, init, "tiltX")?;
        let tilt_y = init_i32(scope, init, "tiltY")?;
        let twist = init_i32(scope, init, "twist")?;
        let pointer_type = init_string(scope, init, "pointerType")?.unwrap_or_default();
        let is_primary = init_bool(scope, init, "isPrimary")?;
        let coalesced = events_member(scope, init, "coalescedEvents")?;
        let predicted = events_member(scope, init, "predictedEvents")?;
        let ui = data.ui();
        ui.coalesced = coalesced;
        ui.predicted = predicted;
        ui.pointer_id = pointer_id;
        ui.width = width;
        ui.height = height;
        ui.pressure = pressure;
        ui.tangential_pressure = tangential;
        ui.tilt_x = tilt_x;
        ui.tilt_y = tilt_y;
        ui.twist = twist;
        ui.pointer_type = pointer_type;
        ui.is_primary = is_primary;
        Ok(make(scope, iface::PointerEvent, data))
    }

    ui_getters! {
        get_pointer_id: i32 = |u| u.pointer_id;
        get_width: f64 = |u| u.width;
        get_height: f64 = |u| u.height;
        get_pressure: f64 = |u| u.pressure;
        get_tangential_pressure: f64 = |u| u.tangential_pressure;
        get_tilt_x: i32 = |u| u.tilt_x;
        get_tilt_y: i32 = |u| u.tilt_y;
        get_twist: i32 = |u| u.twist;
        get_pointer_type: String = |u| u.pointer_type.clone();
        get_is_primary: bool = |u| u.is_primary;
    }

    /// A constructed event's are its init's; the person's `pointermove`
    /// stands for itself, as the engine gets one move per report.
    fn get_coalesced_events(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<PlatformRef>> {
        with(scope, this, |e| {
            if e.trusted && e.ty == "pointermove" {
                vec![this]
            } else {
                e.ui().coalesced.clone()
            }
        })
    }

    fn get_predicted_events(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<PlatformRef>> {
        with(scope, this, |e| e.ui().predicted.clone())
    }
}
