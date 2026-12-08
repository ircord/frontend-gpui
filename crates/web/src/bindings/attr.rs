//! `Attr`. Here a plain platform object rather than a `Node` (the DOM
//! made it one only for history); it reads its element's attribute live
//! while attached and keeps its own value when not. Each element keeps the
//! `Attr`s script has seen, so one attribute reads as the same object.

use std::cell::{Cell, RefCell};

use super::Impl;
use super::generated::*;
use crate::dom::{LocalName, Namespace, NodeId, QualName, ns};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub(crate) struct AttrData {
    pub element: Cell<Option<NodeId>>,
    pub name: QualName,
    /// The value while not attached.
    pub value: RefCell<String>,
}

fn data<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&AttrData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let a = host
        .object::<AttrData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&a))
}

/// The key of an element's `Attr`s among the host's same-object entries.
const SEEN: u16 = u16::MAX - 20;

/// The `Attr`s of one element that script has seen.
struct Seen(RefCell<Vec<PlatformRef>>);

fn seen(scope: &mut Scope<'_, '_>, element: NodeId) -> PlatformRef {
    glue::host(scope).same_object_keyed(element, SEEN, iface::Attr, || {
        Box::new(Seen(RefCell::new(Vec::new())))
    })
}

/// Remember `attr` as `element`'s.
fn keep(scope: &mut Scope<'_, '_>, element: NodeId, attr: PlatformRef) {
    let list = seen(scope, element);
    let host = glue::host(scope);
    if let Some(s) = host.object::<Seen>(list) {
        let mut v = s.0.borrow_mut();
        if !v.contains(&attr) {
            v.push(attr);
        }
    }
}

/// Call before an attribute leaves `element`: the `Attr` script holds for
/// it, if any, comes off with the value it had.
pub(crate) fn removing(scope: &mut Scope<'_, '_>, element: NodeId, ns: &crate::dom::Namespace, local: &str) {
    let host = glue::host(scope);
    let Some(list) = host.same_object.borrow().get(&(element, SEEN)).copied() else {
        return;
    };
    let Some(value) = host.dom.borrow().attribute_ns(element, ns, local).map(str::to_string) else {
        return;
    };
    let Some(s) = host.object::<Seen>(list) else {
        return;
    };
    let mut v = s.0.borrow_mut();
    v.retain(|r| match host.object::<AttrData>(*r) {
        Some(a) if a.element.get() == Some(element) && a.name.ns == *ns && *a.name.local == *local => {
            a.element.set(None);
            *a.value.borrow_mut() = value.clone();
            false
        }
        Some(a) => a.element.get() == Some(element),
        None => false,
    });
}

/// Every way script sets an attribute goes through `set`/`set_local`,
/// and every way it removes one through `remove`/`remove_local`: an
/// `Attr` script holds comes off before its attribute goes, and the
/// element reacts to the change (`changed`).
pub(crate) fn set(scope: &mut Scope<'_, '_>, element: NodeId, name: QualName, value: &str) {
    let (ns, local) = (name.ns.clone(), name.local.clone());
    glue::host(scope).dom.borrow_mut().set_attribute_ns(element, name, value);
    changed(scope, element, &ns, &local);
}

/// `set` for an attribute in no namespace.
pub(crate) fn set_local(scope: &mut Scope<'_, '_>, element: NodeId, local: &str, value: &str) {
    set(scope, element, QualName::new(None, ns!(), LocalName::from(local)), value);
}

/// Remove an attribute; false when there was none.
pub(crate) fn remove(scope: &mut Scope<'_, '_>, element: NodeId, ns: &Namespace, local: &str) -> bool {
    removing(scope, element, ns, local);
    let removed = glue::host(scope)
        .dom
        .borrow_mut()
        .remove_attribute_ns(element, ns, local);
    if removed {
        changed(scope, element, ns, local);
    }
    removed
}

/// `remove` for an attribute in no namespace.
pub(crate) fn remove_local(scope: &mut Scope<'_, '_>, element: NodeId, local: &str) -> bool {
    remove(scope, element, &ns!(), local)
}

/// What an element does when script changes one of its attributes.
fn changed(scope: &mut Scope<'_, '_>, element: NodeId, ns: &Namespace, local: &str) {
    if *ns != ns!() || !matches!(local, "src" | "srcset") {
        return;
    }
    let host = glue::host(scope);
    let has_source = {
        let dom = host.dom.borrow();
        dom.node(element).html_name() == Some("img")
            && (dom.attribute(element, "src").is_some() || dom.attribute(element, "srcset").is_some())
    };
    if !has_source {
        return;
    }
    // HTML's "update the image data": the engine fetches no pictures for
    // script, so each new source fails as an unfetchable one does, with
    // a trusted `error` in a later task, and the miss is counted.
    host.diagnostics
        .borrow_mut()
        .unimplemented("HTMLImageElement load");
    let realm = glue::current_realm(scope);
    crate::events::queue_trusted(&host, realm, crate::events::Target::Node(element), "error", false, false);
}

/// The `Attr` for an element's attribute: the one script has, if any.
pub(crate) fn attached(scope: &mut Scope<'_, '_>, element: NodeId, name: QualName) -> PlatformRef {
    let list = seen(scope, element);
    let host = glue::host(scope);
    if let Some(s) = host.object::<Seen>(list) {
        let mut v = s.0.borrow_mut();
        // Forget those freed or moved elsewhere.
        v.retain(|r| {
            host.object::<AttrData>(*r)
                .is_some_and(|a| a.element.get() == Some(element))
        });
        let found = v.iter().copied().find(|r| {
            host.object::<AttrData>(*r)
                .is_some_and(|a| a.name.ns == name.ns && a.name.local == name.local)
        });
        if let Some(r) = found {
            return r;
        }
    }
    let realm = glue::current_realm(scope);
    let r = host.new_object(
        realm,
        iface::Attr,
        Box::new(AttrData {
            element: Cell::new(Some(element)),
            name,
            value: RefCell::new(String::new()),
        }),
    );
    keep(scope, element, r);
    r
}

/// A new `Attr` belonging to no element (`createAttribute`).
pub(crate) fn detached(scope: &mut Scope<'_, '_>, name: QualName, value: String) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(
        realm,
        iface::Attr,
        Box::new(AttrData {
            element: Cell::new(None),
            name,
            value: RefCell::new(value),
        }),
    )
}

fn value(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
    let (element, name, own) = data(scope, this, |a| (a.element.get(), a.name.clone(), a.value.borrow().clone()))?;
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    Ok(element
        .and_then(|e| dom.attribute_ns(e, &name.ns, &name.local))
        .map(str::to_string)
        .unwrap_or(own))
}

fn set_value(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
    let (element, name) = data(scope, this, |a| (a.element.get(), a.name.clone()))?;
    match element {
        Some(e) => set(scope, e, name, &value),
        None => data(scope, this, |a| *a.value.borrow_mut() = value)?,
    }
    Ok(())
}

/// `setAttributeNode`: put `attr` on `element`, returning the attribute
/// it replaced, detached.
pub(crate) fn set_on(scope: &mut Scope<'_, '_>, element: NodeId, attr: PlatformRef) -> Result<Option<PlatformRef>> {
    let (owner, name) = data(scope, attr, |a| (a.element.get(), a.name.clone()))?;
    if owner.is_some_and(|o| o != element) {
        return Err(Error::Dom(
            "InUseAttributeError",
            "The attribute is in use by another element.".into(),
        ));
    }
    let v = value(scope, attr)?;
    let old = {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        dom.node(element).element().and_then(|e| {
            e.attrs
                .iter()
                .find(|a| a.name.ns == name.ns && a.name.local == name.local)
                .map(|a| (a.name.clone(), a.value.clone()))
        })
    };
    if owner == Some(element) {
        return Ok(Some(attr));
    }
    // The attribute it replaces, as script knows it, comes off detached.
    let old = old.map(|(n, value)| {
        let r = attached(scope, element, n);
        let _ = data(scope, r, |a| {
            a.element.set(None);
            *a.value.borrow_mut() = value;
        });
        r
    });
    set(scope, element, name, &v);
    data(scope, attr, |a| a.element.set(Some(element)))?;
    keep(scope, element, attr);
    Ok(old)
}

/// `removeAttributeNode`.
pub(crate) fn remove_from(scope: &mut Scope<'_, '_>, element: NodeId, attr: PlatformRef) -> Result<PlatformRef> {
    let (owner, name) = data(scope, attr, |a| (a.element.get(), a.name.clone()))?;
    let v = value(scope, attr)?;
    let removed = owner == Some(element) && {
        glue::host(scope)
            .dom
            .borrow_mut()
            .remove_attribute_ns(element, &name.ns, &name.local)
    };
    if removed {
        changed(scope, element, &name.ns, &name.local);
    }
    if !removed {
        return Err(Error::Dom(
            "NotFoundError",
            "The attribute is not on this element.".into(),
        ));
    }
    data(scope, attr, |a| {
        a.element.set(None);
        *a.value.borrow_mut() = v;
    })?;
    Ok(attr)
}

impl AttrImpl for Impl {
    fn get_namespace_uri(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<String>> {
        data(scope, this, |a| Some(a.name.ns.to_string()).filter(|n| !n.is_empty()))
    }

    fn get_prefix(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<String>> {
        data(scope, this, |a| a.name.prefix.as_ref().map(|p| p.to_string()))
    }

    fn get_local_name(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        data(scope, this, |a| a.name.local.to_string())
    }

    fn get_name(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        data(scope, this, |a| super::element::qualified(&a.name))
    }

    fn get_node_name(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        <Impl as AttrImpl>::get_name(scope, this)
    }

    fn get_value(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        value(scope, this)
    }

    fn set_value(scope: &mut Scope<'_, '_>, this: PlatformRef, v: String) -> Result<()> {
        set_value(scope, this, v)
    }

    fn get_node_value(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<String>> {
        value(scope, this).map(Some)
    }

    fn set_node_value(scope: &mut Scope<'_, '_>, this: PlatformRef, v: Option<String>) -> Result<()> {
        set_value(scope, this, v.unwrap_or_default())
    }

    fn get_text_content(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<String>> {
        value(scope, this).map(Some)
    }

    fn set_text_content(scope: &mut Scope<'_, '_>, this: PlatformRef, v: Option<String>) -> Result<()> {
        set_value(scope, this, v.unwrap_or_default())
    }

    fn get_owner_element(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<NodeId>> {
        let (element, name) = data(scope, this, |a| (a.element.get(), a.name.clone()))?;
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        Ok(element.filter(|e| dom.attribute_ns(*e, &name.ns, &name.local).is_some()))
    }

    fn get_specified(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<bool> {
        Ok(true)
    }

    fn get_node_type(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(2)
    }
}
