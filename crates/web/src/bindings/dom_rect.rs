//! `DOMRect`: a `DOMRectReadOnly` whose sides can be set.

use super::Impl;
use super::dom_rect_read_only::{from_args, from_init, get, new_rect, set};
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl DOMRectImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>, x: Option<f64>, y: Option<f64>, width: Option<f64>, height: Option<f64>) -> Result<PlatformRef> {
        Ok(new_rect(scope, iface::DOMRect, from_args(x, y, width, height)))
    }

    fn static_from_rect<'s>(scope: &mut Scope<'s, '_>, other: Value<'s>) -> Result<PlatformRef> {
        let r = from_init(scope, other)?;
        Ok(new_rect(scope, iface::DOMRect, r))
    }

    fn get_x(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(get(scope, this)?.x)
    }

    fn set_x(scope: &mut Scope<'_, '_>, this: PlatformRef, value: f64) -> Result<()> {
        set(scope, this, |r| r.x = value)
    }

    fn get_y(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(get(scope, this)?.y)
    }

    fn set_y(scope: &mut Scope<'_, '_>, this: PlatformRef, value: f64) -> Result<()> {
        set(scope, this, |r| r.y = value)
    }

    fn get_width(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(get(scope, this)?.width)
    }

    fn set_width(scope: &mut Scope<'_, '_>, this: PlatformRef, value: f64) -> Result<()> {
        set(scope, this, |r| r.width = value)
    }

    fn get_height(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(get(scope, this)?.height)
    }

    fn set_height(scope: &mut Scope<'_, '_>, this: PlatformRef, value: f64) -> Result<()> {
        set(scope, this, |r| r.height = value)
    }
}
