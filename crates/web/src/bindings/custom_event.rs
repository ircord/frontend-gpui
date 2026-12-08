//! `CustomEvent`.

use super::Impl;
use super::event::{base, make, member, with};
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl CustomEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        if let Some(detail) = member(scope, init, "detail")? {
            data.ui().detail_value = Some(v8::Global::new(scope, detail));
        }
        Ok(make(scope, iface::CustomEvent, data))
    }

    fn get_detail<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let detail = with(scope, this, |e| e.ui_ref().and_then(|u| u.detail_value.clone()))?;
        Ok(match detail {
            Some(g) => v8::Local::new(scope, &g),
            None => v8::null(scope).into(),
        })
    }

    fn init_custom_event<'s>(
        scope: &mut Scope<'s, '_>,
        this: PlatformRef,
        r#type: String,
        bubbles: Option<bool>,
        cancelable: Option<bool>,
        detail: Value<'s>,
    ) -> Result<()> {
        let detail = (!detail.is_undefined()).then(|| v8::Global::new(scope, detail));
        with(scope, this, |e| {
            if e.dispatching {
                return;
            }
            super::event::initialize(e, r#type, bubbles, cancelable);
            e.ui().detail_value = detail;
        })
    }
}
