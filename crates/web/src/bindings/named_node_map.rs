//! `NamedNodeMap`: `element.attributes`, live.

use super::Impl;
use super::attr;
use super::element::{find_by_name, namespace, qualified};
use super::generated::*;
use crate::dom::{NodeId, QualName, ns};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub(crate) struct Attributes(pub NodeId);

fn element(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<NodeId> {
    glue::host(scope)
        .object::<Attributes>(this)
        .map(|a| a.0)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

fn names(scope: &mut Scope<'_, '_>, el: NodeId) -> Vec<QualName> {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    dom.node(el)
        .element()
        .map(|e| e.attrs.iter().map(|a| a.name.clone()).collect())
        .unwrap_or_default()
}

/// Attribute names of an HTML element are looked up lower-cased.
fn lookup_name(scope: &mut Scope<'_, '_>, el: NodeId, name: &str) -> String {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    if dom.node(el).element().is_some_and(|e| e.name.ns == ns!(html)) {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    }
}

fn not_found() -> Error {
    Error::Dom("NotFoundError", "No such attribute.".into())
}

impl NamedNodeMapImpl for Impl {
    fn supported_property_names(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<String>> {
        let el = element(scope, this)?;
        let html = {
            let host = glue::host(scope);
            let dom = host.dom.borrow();
            dom.node(el).element().is_some_and(|e| e.name.ns == ns!(html))
        };
        let mut out: Vec<String> = Vec::new();
        for n in names(scope, el) {
            let q = qualified(&n);
            if html && q.chars().any(|c| c.is_ascii_uppercase()) {
                continue;
            }
            if !out.contains(&q) {
                out.push(q);
            }
        }
        Ok(out)
    }

    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        let el = element(scope, this)?;
        Ok(names(scope, el).len() as u32)
    }

    fn item(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<Option<PlatformRef>> {
        let el = element(scope, this)?;
        let name = names(scope, el).into_iter().nth(index as usize);
        Ok(name.map(|n| attr::attached(scope, el, n)))
    }

    fn get_named_item(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<Option<PlatformRef>> {
        let el = element(scope, this)?;
        let name = lookup_name(scope, el, &name);
        let found = {
            let host = glue::host(scope);
            let dom = host.dom.borrow();
            find_by_name(&dom, el, &name).map(|a| a.name.clone())
        };
        Ok(found.map(|n| attr::attached(scope, el, n)))
    }

    fn get_named_item_ns(scope: &mut Scope<'_, '_>, this: PlatformRef, ns: Option<String>, local: String) -> Result<Option<PlatformRef>> {
        let el = element(scope, this)?;
        let ns = namespace(ns);
        let found = names(scope, el)
            .into_iter()
            .find(|n| n.ns == ns && *n.local == *local);
        Ok(found.map(|n| attr::attached(scope, el, n)))
    }

    fn set_named_item(scope: &mut Scope<'_, '_>, this: PlatformRef, a: PlatformRef) -> Result<Option<PlatformRef>> {
        let el = element(scope, this)?;
        attr::set_on(scope, el, a)
    }

    fn set_named_item_ns(scope: &mut Scope<'_, '_>, this: PlatformRef, a: PlatformRef) -> Result<Option<PlatformRef>> {
        let el = element(scope, this)?;
        attr::set_on(scope, el, a)
    }

    fn remove_named_item(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<PlatformRef> {
        let el = element(scope, this)?;
        let name = lookup_name(scope, el, &name);
        let found = {
            let host = glue::host(scope);
            let dom = host.dom.borrow();
            find_by_name(&dom, el, &name).map(|a| (a.name.clone(), a.value.clone()))
        };
        let (q, _) = found.ok_or_else(not_found)?;
        let r = attr::attached(scope, el, q.clone());
        attr::remove(scope, el, &q.ns, &q.local);
        Ok(r)
    }

    fn remove_named_item_ns(scope: &mut Scope<'_, '_>, this: PlatformRef, ns: Option<String>, local: String) -> Result<PlatformRef> {
        let el = element(scope, this)?;
        let ns = namespace(ns);
        let found = {
            let host = glue::host(scope);
            let dom = host.dom.borrow();
            dom.attribute_ns(el, &ns, &local).map(str::to_string)
        };
        found.ok_or_else(not_found)?;
        let q = names(scope, el)
            .into_iter()
            .find(|n| n.ns == ns && *n.local == *local)
            .ok_or_else(not_found)?;
        let r = attr::attached(scope, el, q);
        attr::remove(scope, el, &ns, &local);
        Ok(r)
    }
}
