//! `CompositionEvent`.

use super::Impl;
use super::event::{base, init_string, make, ui_getters, ui_init};
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl CompositionEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        ui_init(scope, init, data.ui())?;
        data.ui().data = Some(init_string(scope, init, "data")?.unwrap_or_default());
        Ok(make(scope, iface::CompositionEvent, data))
    }

    ui_getters! {
        get_data: String = |u| u.data.clone().unwrap_or_default();
    }
}
