//! `FocusEvent`.

use super::Impl;
use super::event::{base, init_target, make, target_ref, ui_init, with};
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl FocusEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        ui_init(scope, init, data.ui())?;
        data.ui().related_target = init_target(scope, init, "relatedTarget")?;
        Ok(make(scope, iface::FocusEvent, data))
    }

    fn get_related_target(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<PlatformRef>> {
        let t = with(scope, this, |e| e.ui_ref().and_then(|u| u.related_target))?;
        Ok(target_ref(scope, t))
    }
}
