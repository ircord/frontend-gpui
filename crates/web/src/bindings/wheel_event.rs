//! `WheelEvent`.

use super::Impl;
use super::event::{base, init_f64, init_u32, make, mouse_init, ui_getters};
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl WheelEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        mouse_init(scope, init, data.ui())?;
        let ui = data.ui();
        ui.delta_x = init_f64(scope, init, "deltaX")?;
        ui.delta_y = init_f64(scope, init, "deltaY")?;
        ui.delta_z = init_f64(scope, init, "deltaZ")?;
        ui.delta_mode = init_u32(scope, init, "deltaMode")?;
        Ok(make(scope, iface::WheelEvent, data))
    }

    ui_getters! {
        get_delta_x: f64 = |u| u.delta_x;
        get_delta_y: f64 = |u| u.delta_y;
        get_delta_z: f64 = |u| u.delta_z;
        get_delta_mode: u32 = |u| u.delta_mode;
    }
}
