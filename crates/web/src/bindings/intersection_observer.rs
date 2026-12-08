//! `IntersectionObserver`, evaluated at each rendering opportunity
//! (`page::frame`) against the renderer's boxes. A target the renderer has
//! no box for is a zero-sized box at the viewport's origin: it touches the
//! viewport, so it counts as intersecting, as the specification counts an
//! edge-adjacent empty box. An observer that observes is kept alive until
//! it disconnects.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::Impl;
use super::dom_rect_read_only::RectData;
use super::generated::*;
use super::intersection_observer_entry::EntryData;
use crate::dom::{NodeData, NodeId};
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, ToJs, Value};
use crate::js::values;

/// A target and what was last reported for it: its threshold index and
/// whether it intersected (`None`: nothing yet, so the first look is
/// always reported).
type Target = (NodeId, Option<(i32, bool)>);

pub struct ObserverData {
    callback: v8::Global<v8::Function>,
    realm: RealmId,
    root: Option<NodeId>,
    /// Top, right, bottom, left: pixels, or a fraction of the root when
    /// the flag is set.
    margin: [(f64, bool); 4],
    margin_text: String,
    thresholds: Vec<f64>,
    targets: RefCell<Vec<Target>>,
    queue: RefCell<Vec<PlatformRef>>,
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

/// Whether a frame is needed for observers: something to report first.
pub(crate) fn pending(host: &Host) -> bool {
    host.state::<Observers>().dirty.get()
}

/// The layout may have changed without a change to the tree (a resize).
pub(crate) fn invalidate(host: &Host) {
    host.state::<Observers>().dirty.set(true);
}

fn parse_margin(s: &str) -> Result<[(f64, bool); 4]> {
    let fail = || {
        Error::Dom(
            "SyntaxError",
            format!("Failed to construct 'IntersectionObserver': rootMargin must be specified in pixels or percent: '{s}'."),
        )
    };
    let mut parts = Vec::new();
    for t in s.split_whitespace() {
        let (n, pct) = if let Some(n) = t.strip_suffix("px") {
            (n, false)
        } else if let Some(n) = t.strip_suffix('%') {
            (n, true)
        } else if t == "0" {
            ("0", false)
        } else {
            return Err(fail());
        };
        let n: f64 = n.parse().map_err(|_| fail())?;
        parts.push((if pct { n / 100.0 } else { n }, pct));
    }
    Ok(match parts.as_slice() {
        [] => [(0.0, false); 4],
        [a] => [*a; 4],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c] => [*a, *b, *c, *b],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return Err(fail()),
    })
}

fn margin_text(m: &[(f64, bool); 4]) -> String {
    m.iter()
        .map(|(n, pct)| if *pct { format!("{}%", n * 100.0) } else { format!("{n}px") })
        .collect::<Vec<_>>()
        .join(" ")
}

fn thresholds<'s>(scope: &mut Scope<'s, '_>, v: Option<Value<'s>>) -> Result<Vec<f64>> {
    let mut list = match v {
        None => vec![0.0],
        Some(v) if v.is_array() => glue::to_sequence(scope, v, "IntersectionObserver", |scope, v| glue::to_f64(scope, v))?,
        Some(v) => vec![glue::to_f64(scope, v)?],
    };
    if list.iter().any(|t| !(0.0..=1.0).contains(t)) {
        return Err(Error::Range(
            "Failed to construct 'IntersectionObserver': Threshold values must be numbers between 0 and 1".into(),
        ));
    }
    list.sort_by(|a, b| a.total_cmp(b));
    if list.is_empty() {
        list.push(0.0);
    }
    Ok(list)
}

fn border_box(host: &Host, node: NodeId) -> Option<RectData> {
    let dom = host.dom.borrow();
    host.renderer.borrow().border_box(&dom, node).map(RectData::from)
}

fn intersect(a: RectData, b: RectData) -> Option<RectData> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    // Edge-adjacent rectangles intersect, with no area.
    (right >= x && bottom >= y).then_some(RectData {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

/// Compute every observer's targets, queue entries for those whose state
/// changed, and call the observers that have entries.
pub(crate) fn update(scope: &mut Scope<'_, '_>) {
    let host = glue::host(scope);
    let state = host.state::<Observers>();
    state.dirty.set(false);
    // In the order they were made (ids grow), as the standard walks them.
    let mut observers: Vec<PlatformRef> = state.live.borrow().values().map(|(r, _)| *r).collect();
    observers.sort_by_key(|r| r.id);
    let (vw, vh) = super::window::css_viewport(&host);
    let viewport = RectData {
        x: 0.0,
        y: 0.0,
        width: vw,
        height: vh,
    };
    let now = host.now_ms();
    let mut notify = Vec::new();
    for observer in observers {
        let Some((realm, root, margin, thresholds, targets)) = host.object::<ObserverData>(observer).map(|o| {
            (o.realm, o.root, o.margin, o.thresholds.clone(), o.targets.borrow().clone())
        }) else {
            continue;
        };
        let root_box = match root {
            Some(r) if !matches!(host.dom.borrow().node(r).data, NodeData::Document(_)) => {
                border_box(&host, r).unwrap_or_default()
            }
            _ => viewport,
        };
        let m = |i: usize, size: f64| if margin[i].1 { margin[i].0 * size } else { margin[i].0 };
        let bounds = RectData {
            x: root_box.x - m(3, root_box.width),
            y: root_box.y - m(0, root_box.height),
            width: root_box.width + m(1, root_box.width) + m(3, root_box.width),
            height: root_box.height + m(0, root_box.height) + m(2, root_box.height),
        };
        let mut updated = Vec::with_capacity(targets.len());
        for (target, previous) in targets {
            let connected = {
                let dom = host.dom.borrow();
                dom.is_connected(target) && root.is_none_or(|r| dom.is_inclusive_ancestor(r, target) && r != target)
            };
            let rect = if connected {
                border_box(&host, target).unwrap_or_default()
            } else {
                RectData::default()
            };
            let hit = connected.then(|| intersect(rect, bounds)).flatten();
            let intersecting = hit.is_some();
            let inter = hit.unwrap_or_default();
            let area = rect.width * rect.height;
            let ratio = if area > 0.0 {
                (inter.width * inter.height / area).clamp(0.0, 1.0)
            } else if intersecting {
                1.0
            } else {
                0.0
            };
            let index = if intersecting {
                thresholds.iter().position(|t| *t > ratio).unwrap_or(thresholds.len()) as i32
            } else {
                0
            };
            if previous != Some((index, intersecting)) {
                let entry = EntryData {
                    time: now,
                    root_bounds: Some(bounds),
                    bounding: rect,
                    intersection: inter,
                    intersecting,
                    ratio,
                    target,
                };
                let e = host.new_object(realm, iface::IntersectionObserverEntry, Box::new(entry));
                if let Some(o) = host.object::<ObserverData>(observer) {
                    o.queue.borrow_mut().push(e);
                }
                if !notify.contains(&observer) {
                    notify.push(observer);
                }
            }
            updated.push((target, Some((index, intersecting))));
        }
        if let Some(o) = host.object::<ObserverData>(observer) {
            // Keep targets observed or unobserved meanwhile as they are.
            let mut current = o.targets.borrow_mut();
            for t in current.iter_mut() {
                if let Some(u) = updated.iter().find(|u| u.0 == t.0) {
                    *t = *u;
                }
            }
        }
    }
    for observer in notify {
        call(scope, &host, observer);
    }
}

fn call(scope: &mut Scope<'_, '_>, host: &Rc<Host>, observer: PlatformRef) {
    let Some((callback, realm, entries)) = host
        .object::<ObserverData>(observer)
        .map(|o| (o.callback.clone(), o.realm, std::mem::take(&mut *o.queue.borrow_mut())))
    else {
        return;
    };
    if entries.is_empty() || host.realm(realm).detached {
        return;
    }
    crate::page::in_realm(scope, host, realm, |scope| {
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

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&ObserverData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let o = host
        .object::<ObserverData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&o))
}

impl IntersectionObserverImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, callback: Value<'s>, options: Value<'s>) -> Result<PlatformRef> {
        let f = v8::Local::<v8::Function>::try_from(callback).map_err(|_| {
            Error::Type("Failed to construct 'IntersectionObserver': parameter 1 is not of type 'Function'.".into())
        })?;
        let root = match values::member(scope, options, "root")? {
            // `(Element or Document)?`
            Some(r) if !r.is_null() => Some(
                glue::to_node(scope, r, iface::Element, "IntersectionObserver root")
                    .or_else(|_| glue::to_node(scope, r, iface::Document, "IntersectionObserver root"))
                    .map_err(|_| {
                        Error::Type(
                            "Failed to construct 'IntersectionObserver': The provided value is not of type '(Document or Element)'."
                                .into(),
                        )
                    })?,
            ),
            _ => None,
        };
        let margin_value = values::string_member(scope, options, "rootMargin")?.unwrap_or_else(|| "0px".into());
        let margin = parse_margin(&margin_value)?;
        let threshold = values::member(scope, options, "threshold")?;
        let thresholds = thresholds(scope, threshold)?;
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(
            realm,
            iface::IntersectionObserver,
            Box::new(ObserverData {
                callback: v8::Global::new(scope, f),
                realm,
                root,
                margin_text: margin_text(&margin),
                margin,
                thresholds,
                targets: RefCell::new(Vec::new()),
                queue: RefCell::new(Vec::new()),
            }),
        ))
    }

    fn get_root<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        match with(scope, this, |o| o.root)? {
            Some(n) => n.to_js(scope),
            None => Ok(v8::null(scope).into()),
        }
    }

    fn get_root_margin(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |o| o.margin_text.clone())
    }

    fn get_scroll_margin(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<String> {
        Ok("0px 0px 0px 0px".into())
    }

    fn get_thresholds<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let list = with(scope, this, |o| o.thresholds.clone())?.to_js(scope)?;
        if let Ok(a) = v8::Local::<v8::Object>::try_from(list) {
            a.set_integrity_level(scope, v8::IntegrityLevel::Frozen);
        }
        Ok(list)
    }

    fn observe(scope: &mut Scope<'_, '_>, this: PlatformRef, target: NodeId) -> Result<()> {
        let added = with(scope, this, |o| {
            let mut targets = o.targets.borrow_mut();
            if targets.iter().any(|t| t.0 == target) {
                false
            } else {
                targets.push((target, None));
                true
            }
        })?;
        let host = glue::host(scope);
        let state = host.state::<Observers>();
        if added {
            state.dirty.set(true);
        }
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
        // Entries queued but not yet delivered go too, so an observer
        // disconnected by another's callback in the same frame is not
        // called.
        with(scope, this, |o| {
            o.targets.borrow_mut().clear();
            o.queue.borrow_mut().clear();
        })?;
        glue::host(scope).state::<Observers>().live.borrow_mut().remove(&this.id);
        Ok(())
    }

    fn take_records(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<PlatformRef>> {
        with(scope, this, |o| std::mem::take(&mut *o.queue.borrow_mut()))
    }
}
