//! `UIEvent`.

use super::Impl;
use super::event::{base, make, ui_getters, ui_init, with};
use super::generated::*;
use crate::host::RealmId;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

/// `which`: the mouse button plus one, or the key code.
pub(crate) fn which(e: &crate::events::EventData, iface: u16) -> u32 {
    let Some(ui) = e.ui_ref() else {
        return 0;
    };
    if glue_inherits(iface, iface::MouseEvent) {
        (ui.button + 1).max(0) as u32
    } else if glue_inherits(iface, iface::KeyboardEvent) {
        ui.key_code.max(ui.char_code)
    } else {
        0
    }
}

fn glue_inherits(a: u16, b: u16) -> bool {
    crate::js::glue::inherits(a, b)
}

impl UIEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        ui_init(scope, init, data.ui())?;
        Ok(make(scope, iface::UIEvent, data))
    }

    fn get_view(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<PlatformRef>> {
        let view = with(scope, this, |e| e.ui_ref().and_then(|u| u.view))?;
        Ok(view.map(|r| PlatformRef {
            iface: GLOBAL.expect("a global interface"),
            id: r.0,
        }))
    }

    ui_getters! {
        get_detail: i32 = |u| u.detail;
    }

    fn get_which(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |e| which(e, this.iface))
    }

    fn init_ui_event(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        type_arg: String,
        bubbles_arg: Option<bool>,
        cancelable_arg: Option<bool>,
        view_arg: Option<PlatformRef>,
        detail_arg: Option<i32>,
    ) -> Result<()> {
        with(scope, this, |e| {
            if e.dispatching {
                return;
            }
            super::event::initialize(e, type_arg, bubbles_arg, cancelable_arg);
            let ui = e.ui();
            ui.view = view_arg.map(|v| RealmId(v.id));
            ui.detail = detail_arg.unwrap_or(0);
        })
    }
}
