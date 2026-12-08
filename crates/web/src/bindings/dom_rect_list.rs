//! `DOMRectList` (`getClientRects`). It keeps the rectangles, and the
//! `DOMRect` it made for each, so one index reads as the same object.

use std::cell::Cell;

use super::Impl;
use super::dom_rect_read_only::{RectData, new_rect};
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub(crate) struct Rects(pub Vec<(RectData, Cell<Option<PlatformRef>>)>);

pub(crate) fn new_list(scope: &mut Scope<'_, '_>, rects: Vec<RectData>) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    let rects = rects.into_iter().map(|r| (r, Cell::new(None))).collect();
    host.new_object(realm, iface::DOMRectList, Box::new(Rects(rects)))
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&Rects) -> R) -> Result<R> {
    glue::host(scope)
        .object::<Rects>(this)
        .map(|r| f(&r))
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

impl DOMRectListImpl for Impl {
    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |r| r.0.len() as u32)
    }

    fn item(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<Option<PlatformRef>> {
        let Some((rect, made)) = with(scope, this, |r| r.0.get(index as usize).map(|(d, m)| (*d, m.get())))? else {
            return Ok(None);
        };
        // The one made before, unless script let go of it and it was freed
        // (then nothing can tell a new one from it).
        let host = glue::host(scope);
        if let Some(m) = made.filter(|m| host.object::<RectData>(*m).is_some()) {
            return Ok(Some(m));
        }
        let r = new_rect(scope, iface::DOMRect, rect);
        with(scope, this, |l| l.0[index as usize].1.set(Some(r)))?;
        Ok(Some(r))
    }
}
