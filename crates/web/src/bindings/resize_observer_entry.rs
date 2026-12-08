//! `ResizeObserverEntry` and its sizes.

use super::Impl;
use super::dom_rect_read_only::{self, RectData};
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, ToJs, Value};

pub struct EntryData {
    pub target: NodeId,
    pub content: RectData,
    /// Device pixels per CSS pixel.
    pub scale: f64,
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&EntryData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let e = host
        .object::<EntryData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&e))
}

/// A frozen one-element list of a `ResizeObserverSize`.
fn sizes<'s>(scope: &mut Scope<'s, '_>, inline: f64, block: f64) -> Result<Value<'s>> {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    let size = host.new_object(realm, iface::ResizeObserverSize, Box::new((inline, block)));
    let list = vec![size].to_js(scope)?;
    if let Ok(a) = v8::Local::<v8::Object>::try_from(list) {
        a.set_integrity_level(scope, v8::IntegrityLevel::Frozen);
    }
    Ok(list)
}

impl ResizeObserverEntryImpl for Impl {
    fn get_target(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<NodeId> {
        with(scope, this, |e| e.target)
    }

    fn get_content_rect(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let r = with(scope, this, |e| e.content)?;
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(dom_rect_read_only::new(&host, realm, r))
    }

    fn get_border_box_size<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let r = with(scope, this, |e| e.content)?;
        sizes(scope, r.width, r.height)
    }

    fn get_content_box_size<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let r = with(scope, this, |e| e.content)?;
        sizes(scope, r.width, r.height)
    }

    fn get_device_pixel_content_box_size<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let (r, s) = with(scope, this, |e| (e.content, e.scale))?;
        sizes(scope, (r.width * s).round(), (r.height * s).round())
    }
}
