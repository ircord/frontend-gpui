//! `ResizeObserver`, evaluated at each rendering opportunity
//! (`page::frame`) against the renderer's boxes. The renderer gives border
//! boxes only, so the content box is taken to be the border box; a target
//! with no box measures 0 × 0. Every target is reported once when first
//! observed, as browsers do, then whenever its size changes. An observer
//! that observes is kept alive until it disconnects.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use super::Impl;
use super::dom_rect_read_only::RectData;
use super::generated::*;
use super::resize_observer_entry::EntryData;
use crate::dom::NodeId;
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, ToJs, Value};
use crate::js::values;

/// A target with the size last reported (`None`: not yet).
type Target = (NodeId, Option<(f64, f64)>);

pub struct ObserverData {
    callback: v8::Global<v8::Function>,
    realm: RealmId,
    targets: RefCell<Vec<Target>>,
}

#[derive(Default)]
struct Observers {
    live: RefCell<HashMap<u32, (PlatformRef, v8::Global<v8::Object>)>>,
    dirty: Cell<bool>,
}

/// Drop the observers of the document being left.
pub(crate) fn forget(host: &Host) {
    host.forget_state::<Observers>();
}

pub(crate) fn pending(host: &Host) -> bool {
    host.state::<Observers>().dirty.get()
}

pub(crate) fn invalidate(host: &Host) {
    host.state::<Observers>().dirty.set(true);
}

fn size(host: &Host, node: NodeId) -> RectData {
    let dom = host.dom.borrow();
    if !dom.is_connected(node) {
        return RectData::default();
    }
    let b = host.renderer.borrow().border_box(&dom, node).map(RectData::from).unwrap_or_default();
    RectData {
        x: 0.0,
        y: 0.0,
        width: b.width,
        height: b.height,
    }
}

pub(crate) fn update(scope: &mut Scope<'_, '_>) {
    let host = glue::host(scope);
    let state = host.state::<Observers>();
    state.dirty.set(false);
    // In the order they were made (ids grow), as the standard walks them.
    let mut observers: Vec<PlatformRef> = state.live.borrow().values().map(|(r, _)| *r).collect();
    observers.sort_by_key(|r| r.id);
    let scale = host.viewport.get().scale as f64;
    for observer in observers {
        let Some((callback, realm, targets)) = host
            .object::<ObserverData>(observer)
            .map(|o| (o.callback.clone(), o.realm, o.targets.borrow().clone()))
        else {
            continue;
        };
        let mut entries = Vec::new();
        for (target, last) in targets {
            let r = size(&host, target);
            if last == Some((r.width, r.height)) {
                continue;
            }
            entries.push(host.new_object(
                realm,
                iface::ResizeObserverEntry,
                Box::new(EntryData {
                    target,
                    content: r,
                    scale: if scale > 0.0 { scale } else { 1.0 },
                }),
            ));
            if let Some(o) = host.object::<ObserverData>(observer)
                && let Some(t) = o.targets.borrow_mut().iter_mut().find(|t| t.0 == target)
            {
                t.1 = Some((r.width, r.height));
            }
        }
        if entries.is_empty() || host.realm(realm).detached {
            continue;
        }
        crate::page::in_realm(scope, &host, realm, |scope| {
            let Ok(list) = entries.to_js(scope) else {
                return;
            };
            let Ok(this) = observer.to_js(scope) else {
                return;
            };
            let f = v8::Local::new(scope, &callback);
            values::call_reporting(scope, f, this, &[list, this]);
        });
    }
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&ObserverData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let o = host
        .object::<ObserverData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&o))
}

impl ResizeObserverImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, callback: Value<'s>) -> Result<PlatformRef> {
        let f = v8::Local::<v8::Function>::try_from(callback).map_err(|_| {
            Error::Type("Failed to construct 'ResizeObserver': parameter 1 is not of type 'Function'.".into())
        })?;
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(
            realm,
            iface::ResizeObserver,
            Box::new(ObserverData {
                callback: v8::Global::new(scope, f),
                realm,
                targets: RefCell::new(Vec::new()),
            }),
        ))
    }

    fn observe<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, target: NodeId, _options: Value<'s>) -> Result<()> {
        with(scope, this, |o| {
            let mut targets = o.targets.borrow_mut();
            if !targets.iter().any(|t| t.0 == target) {
                targets.push((target, None));
            }
        })?;
        let host = glue::host(scope);
        let state = host.state::<Observers>();
        state.dirty.set(true);
        if !state.live.borrow().contains_key(&this.id)
            && let Ok(obj) = glue::wrap_platform(scope, this)
        {
            let g = v8::Global::new(scope, obj);
            state.live.borrow_mut().insert(this.id, (this, g));
        }
        Ok(())
    }

    fn unobserve(scope: &mut Scope<'_, '_>, this: PlatformRef, target: NodeId) -> Result<()> {
        let empty = with(scope, this, |o| {
            let mut targets = o.targets.borrow_mut();
            targets.retain(|t| t.0 != target);
            targets.is_empty()
        })?;
        if empty {
            glue::host(scope).state::<Observers>().live.borrow_mut().remove(&this.id);
        }
        Ok(())
    }

    fn disconnect(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        with(scope, this, |o| o.targets.borrow_mut().clear())?;
        glue::host(scope).state::<Observers>().live.borrow_mut().remove(&this.id);
        Ok(())
    }
}
