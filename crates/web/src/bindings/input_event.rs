//! `InputEvent`.

use super::Impl;
use super::event::{base, init_bool, init_nullable_string, init_string, make, ui_getters, ui_init};
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl InputEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        ui_init(scope, init, data.ui())?;
        let text = init_nullable_string(scope, init, "data")?;
        let is_composing = init_bool(scope, init, "isComposing")?;
        let input_type = init_string(scope, init, "inputType")?.unwrap_or_default();
        let ui = data.ui();
        ui.data = text;
        ui.is_composing = is_composing;
        ui.input_type = input_type;
        Ok(make(scope, iface::InputEvent, data))
    }

    ui_getters! {
        get_data: Option<String> = |u| u.data.clone();
        get_is_composing: bool = |u| u.is_composing;
        get_input_type: String = |u| u.input_type.clone();
    }
}
