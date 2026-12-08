//! `TransitionEvent`. The engine runs no CSS transitions yet, so it fires none;
//! scripts may make and dispatch their own.

use super::Impl;
use super::event::{base, init_f64, init_string, make, ui_getters};
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl TransitionEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        let name = init_string(scope, init, "propertyName")?.unwrap_or_default();
        let elapsed = init_f64(scope, init, "elapsedTime")?;
        let pseudo = init_string(scope, init, "pseudoElement")?.unwrap_or_default();
        let ui = data.ui();
        ui.name = name;
        ui.elapsed_time = elapsed;
        ui.pseudo_element = pseudo;
        Ok(make(scope, iface::TransitionEvent, data))
    }

    ui_getters! {
        get_property_name: String = |u| u.name.clone();
        get_elapsed_time: f64 = |u| u.elapsed_time;
        get_pseudo_element: String = |u| u.pseudo_element.clone();
    }
}
