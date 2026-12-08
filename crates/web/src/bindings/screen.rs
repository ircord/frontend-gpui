//! `Screen`. The engine draws into the app's element and knows no screen
//! beyond it, so the screen it reports is the viewport the app gives it,
//! in true colour.

use super::Impl;
use super::generated::*;
use super::window::css_viewport;
use crate::js::glue::{self, PlatformRef, Result, Scope};

impl ScreenImpl for Impl {
    fn get_avail_width(scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<i32> {
        Ok(css_viewport(&glue::host(scope)).0.round() as i32)
    }

    fn get_avail_height(scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<i32> {
        Ok(css_viewport(&glue::host(scope)).1.round() as i32)
    }

    fn get_width(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<i32> {
        <Impl as ScreenImpl>::get_avail_width(scope, this)
    }

    fn get_height(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<i32> {
        <Impl as ScreenImpl>::get_avail_height(scope, this)
    }

    fn get_color_depth(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(24)
    }

    fn get_pixel_depth(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(24)
    }

    fn get_orientation(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = host
            .objects
            .borrow()
            .get(this.id as usize)
            .and_then(|o| o.as_ref().map(|o| o.realm))
            .unwrap_or_else(|| glue::current_realm(scope));
        let doc = host.document_of(realm);
        Ok(host.same_object(doc, iface::ScreenOrientation, || Box::new(())))
    }
}
