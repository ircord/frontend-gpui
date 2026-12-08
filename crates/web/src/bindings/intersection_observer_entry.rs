//! `IntersectionObserverEntry`.

use super::Impl;
use super::dom_rect_read_only::{self, RectData};
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub struct EntryData {
    pub time: f64,
    pub root_bounds: Option<RectData>,
    pub bounding: RectData,
    pub intersection: RectData,
    pub intersecting: bool,
    pub ratio: f64,
    pub target: NodeId,
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&EntryData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let e = host
        .object::<EntryData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&e))
}

fn rect(scope: &mut Scope<'_, '_>, r: RectData) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    dom_rect_read_only::new(&host, realm, r)
}

impl IntersectionObserverEntryImpl for Impl {
    fn get_time(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |e| e.time)
    }

    fn get_root_bounds(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<PlatformRef>> {
        let r = with(scope, this, |e| e.root_bounds)?;
        Ok(r.map(|r| rect(scope, r)))
    }

    fn get_bounding_client_rect(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let r = with(scope, this, |e| e.bounding)?;
        Ok(rect(scope, r))
    }

    fn get_intersection_rect(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let r = with(scope, this, |e| e.intersection)?;
        Ok(rect(scope, r))
    }

    fn get_is_intersecting(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |e| e.intersecting)
    }

    /// Visibility (occlusion) tracking is not offered: `isVisible` is
    /// false, as for an observer that did not ask for it.
    fn get_is_visible(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<bool> {
        Ok(false)
    }

    fn get_intersection_ratio(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |e| e.ratio)
    }

    fn get_target(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<NodeId> {
        with(scope, this, |e| e.target)
    }
}
