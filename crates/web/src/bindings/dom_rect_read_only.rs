//! STUB for stream A3: `DOMRectReadOnly`, only as the observers hand it
//! out. Stream A2 owns the geometry interfaces; when its `DOMRectReadOnly`
//! lands it replaces this file, keeping [`new`] for the observers.

use super::Impl;
use super::generated::*;
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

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

pub(crate) fn new(host: &Host, realm: RealmId, rect: RectData) -> PlatformRef {
    host.new_object(realm, iface::DOMRectReadOnly, Box::new(rect))
}

fn rect(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<RectData> {
    glue::host(scope)
        .object::<RectData>(this)
        .map(|r| *r)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

impl DOMRectReadOnlyImpl for Impl {
    fn get_x(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(rect(scope, this)?.x)
    }

    fn get_y(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(rect(scope, this)?.y)
    }

    fn get_width(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(rect(scope, this)?.width)
    }

    fn get_height(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(rect(scope, this)?.height)
    }

    fn get_top(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let r = rect(scope, this)?;
        Ok(r.y.min(r.y + r.height))
    }

    fn get_right(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let r = rect(scope, this)?;
        Ok(r.x.max(r.x + r.width))
    }

    fn get_bottom(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let r = rect(scope, this)?;
        Ok(r.y.max(r.y + r.height))
    }

    fn get_left(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let r = rect(scope, this)?;
        Ok(r.x.min(r.x + r.width))
    }

    fn to_json<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let r = rect(scope, this)?;
        let mut fields = Vec::new();
        for (k, v) in [
            ("x", r.x),
            ("y", r.y),
            ("width", r.width),
            ("height", r.height),
            ("top", r.y.min(r.y + r.height)),
            ("right", r.x.max(r.x + r.width)),
            ("bottom", r.y.max(r.y + r.height)),
            ("left", r.x.min(r.x + r.width)),
        ] {
            fields.push((k, values::number(scope, v)));
        }
        Ok(values::object(scope, &fields).into())
    }
}
