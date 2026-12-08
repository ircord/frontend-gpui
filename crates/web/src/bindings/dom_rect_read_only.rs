//! `DOMRectReadOnly`, and the rectangle both rect interfaces keep.
//! [`new`] and [`RectData`] are what other bindings (the observers) use to
//! hand out a rectangle.

use super::Impl;
use super::generated::*;
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

/// A rectangle as `DOMRectReadOnly` and `DOMRect` keep it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectData {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl From<crate::render::Rect> for RectData {
    fn from(r: crate::render::Rect) -> Self {
        Self {
            x: r.x as f64,
            y: r.y as f64,
            width: r.width as f64,
            height: r.height as f64,
        }
    }
}

/// A new `DOMRectReadOnly` in `realm`.
pub(crate) fn new(host: &Host, realm: RealmId, rect: RectData) -> PlatformRef {
    host.new_object(realm, iface::DOMRectReadOnly, Box::new(rect))
}

/// A new rectangle of `iface` (`DOMRect` or `DOMRectReadOnly`) in the
/// current realm.
pub(crate) fn new_rect(scope: &mut Scope<'_, '_>, iface: u16, rect: RectData) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface, Box::new(rect))
}

pub(crate) fn get(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<RectData> {
    glue::host(scope)
        .object::<RectData>(this)
        .map(|r| *r)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

/// Change a `DOMRect`.
pub(crate) fn set(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&mut RectData)) -> Result<()> {
    let host = glue::host(scope);
    let mut r = host
        .object_mut::<RectData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    f(&mut r);
    Ok(())
}

/// A `DOMRectInit` dictionary.
pub(crate) fn from_init(scope: &mut Scope<'_, '_>, init: Value<'_>) -> Result<RectData> {
    use super::event::init_unrestricted_f64 as init_f64;
    Ok(RectData {
        x: init_f64(scope, init, "x")?,
        y: init_f64(scope, init, "y")?,
        width: init_f64(scope, init, "width")?,
        height: init_f64(scope, init, "height")?,
    })
}

/// The rectangle a constructor's arguments give.
pub(crate) fn from_args(x: Option<f64>, y: Option<f64>, width: Option<f64>, height: Option<f64>) -> RectData {
    RectData {
        x: x.unwrap_or(0.0),
        y: y.unwrap_or(0.0),
        width: width.unwrap_or(0.0),
        height: height.unwrap_or(0.0),
    }
}

fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) }
}

fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) }
}

impl DOMRectReadOnlyImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>, x: Option<f64>, y: Option<f64>, width: Option<f64>, height: Option<f64>) -> Result<PlatformRef> {
        let realm = glue::current_realm(scope);
        Ok(new(&glue::host(scope), realm, from_args(x, y, width, height)))
    }

    fn static_from_rect<'s>(scope: &mut Scope<'s, '_>, other: Value<'s>) -> Result<PlatformRef> {
        let r = from_init(scope, other)?;
        let realm = glue::current_realm(scope);
        Ok(new(&glue::host(scope), realm, r))
    }

    fn get_x(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(get(scope, this)?.x)
    }

    fn get_y(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(get(scope, this)?.y)
    }

    fn get_width(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(get(scope, this)?.width)
    }

    fn get_height(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(get(scope, this)?.height)
    }

    fn get_top(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let r = get(scope, this)?;
        Ok(min(r.y, r.y + r.height))
    }

    fn get_right(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let r = get(scope, this)?;
        Ok(max(r.x, r.x + r.width))
    }

    fn get_bottom(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let r = get(scope, this)?;
        Ok(max(r.y, r.y + r.height))
    }

    fn get_left(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let r = get(scope, this)?;
        Ok(min(r.x, r.x + r.width))
    }

    fn to_json<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let RectData { x, y, width: w, height: h } = get(scope, this)?;
        let fields = [
            ("x", x),
            ("y", y),
            ("width", w),
            ("height", h),
            ("top", min(y, y + h)),
            ("right", max(x, x + w)),
            ("bottom", max(y, y + h)),
            ("left", min(x, x + w)),
        ];
        let obj = v8::Object::new(scope);
        for (k, v) in fields {
            let key = glue::name(scope, k);
            let value = v8::Number::new(scope, v);
            obj.set(scope, key.into(), value.into());
        }
        Ok(obj.into())
    }
}
