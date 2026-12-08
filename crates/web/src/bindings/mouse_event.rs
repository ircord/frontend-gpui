//! `MouseEvent`. Coordinates are CSS pixels in the viewport; the page
//! never scrolls, so page and client coordinates agree, and the offset is
//! from the target's border box as the renderer knows it.

use super::Impl;
use super::event::{base, make, modifier_state, mouse_init, target_ref, ui_getters, with};
use super::generated::*;
use crate::events::Target;
use crate::host::RealmId;
use crate::js::glue::{self, PlatformRef, Result, Scope, Value};

/// The event's target's border box origin, if the renderer has one.
fn target_origin(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<(f64, f64)> {
    let target = with(scope, this, |e| e.target)?;
    let Some(Target::Node(n)) = target else {
        return Ok((0.0, 0.0));
    };
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    let rect = host.renderer.borrow().border_box(&dom, n);
    Ok(rect.map_or((0.0, 0.0), |r| (r.x as f64, r.y as f64)))
}

impl MouseEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        mouse_init(scope, init, data.ui())?;
        Ok(make(scope, iface::MouseEvent, data))
    }

    ui_getters! {
        get_screen_x: f64 = |u| u.screen_x;
        get_screen_y: f64 = |u| u.screen_y;
        get_client_x: f64 = |u| u.client_x;
        get_client_y: f64 = |u| u.client_y;
        get_page_x: f64 = |u| u.client_x;
        get_page_y: f64 = |u| u.client_y;
        get_x: f64 = |u| u.client_x;
        get_y: f64 = |u| u.client_y;
        get_movement_x: f64 = |u| u.movement_x;
        get_movement_y: f64 = |u| u.movement_y;
        get_ctrl_key: bool = |u| u.ctrl;
        get_shift_key: bool = |u| u.shift;
        get_alt_key: bool = |u| u.alt;
        get_meta_key: bool = |u| u.meta;
        get_button: i32 = |u| u.button;
        get_buttons: u32 = |u| u.buttons;
    }

    fn get_offset_x(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let (x, _) = target_origin(scope, this)?;
        Ok(super::event::with_ui(scope, this, |u| u.client_x)? - x)
    }

    fn get_offset_y(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let (_, y) = target_origin(scope, this)?;
        Ok(super::event::with_ui(scope, this, |u| u.client_y)? - y)
    }

    fn get_related_target(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<PlatformRef>> {
        let t = with(scope, this, |e| e.ui_ref().and_then(|u| u.related_target))?;
        Ok(target_ref(scope, t))
    }

    fn get_modifier_state(scope: &mut Scope<'_, '_>, this: PlatformRef, key_arg: String) -> Result<bool> {
        super::event::with_ui(scope, this, |u| modifier_state(u, &key_arg))
    }

    fn init_mouse_event(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        type_arg: String,
        bubbles_arg: Option<bool>,
        cancelable_arg: Option<bool>,
        view_arg: Option<PlatformRef>,
        detail_arg: Option<i32>,
        screen_x_arg: Option<i32>,
        screen_y_arg: Option<i32>,
        client_x_arg: Option<i32>,
        client_y_arg: Option<i32>,
        ctrl_key_arg: Option<bool>,
        alt_key_arg: Option<bool>,
        shift_key_arg: Option<bool>,
        meta_key_arg: Option<bool>,
        button_arg: Option<i32>,
        related_target_arg: Option<PlatformRef>,
    ) -> Result<()> {
        with(scope, this, |e| {
            if e.dispatching {
                return;
            }
            super::event::initialize(e, type_arg, bubbles_arg, cancelable_arg);
            let ui = e.ui();
            ui.view = view_arg.map(|v| RealmId(v.id));
            ui.detail = detail_arg.unwrap_or(0);
            ui.screen_x = screen_x_arg.unwrap_or(0) as f64;
            ui.screen_y = screen_y_arg.unwrap_or(0) as f64;
            ui.client_x = client_x_arg.unwrap_or(0) as f64;
            ui.client_y = client_y_arg.unwrap_or(0) as f64;
            ui.ctrl = ctrl_key_arg.unwrap_or(false);
            ui.alt = alt_key_arg.unwrap_or(false);
            ui.shift = shift_key_arg.unwrap_or(false);
            ui.meta = meta_key_arg.unwrap_or(false);
            ui.button = button_arg.unwrap_or(0);
            ui.related_target = related_target_arg.map(Target::from_platform);
        })
    }
}
