//! `NodeList`: live (a node's children) or a snapshot.

use super::Impl;
use super::generated::*;
use crate::dom::{Dom, NodeData, NodeId, ns};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub enum List {
    Children(NodeId),
    /// Element children only (`HTMLCollection`).
    Elements(NodeId),
    Static(Vec<NodeId>),
    /// Live: the elements under a root that pass a test, in tree order
    /// (`getElementsByTagName` and the rest).
    Under(NodeId, Filter),
}

/// Which elements a live collection under a root holds.
pub enum Filter {
    /// `getElementsByTagName`: `*`, or a qualified name (matched lower-cased
    /// against HTML elements).
    QualifiedName(String),
    /// `getElementsByTagNameNS`: namespace and local name, `*` for any.
    Namespaced(Option<String>, String),
    /// `getElementsByClassName`: every class must be present.
    Classes(Vec<String>),
    /// `getElementsByName`.
    Name(String),
    /// HTML elements with one of these local names, and an `href` if set
    /// (`document.links`).
    Html(&'static [&'static str], bool),
}

impl Filter {
    fn accepts(&self, dom: &Dom, n: NodeId) -> bool {
        let Some(e) = dom.node(n).element() else {
            return false;
        };
        let html = e.name.ns == ns!(html);
        match self {
            Filter::QualifiedName(q) => {
                if q == "*" {
                    return true;
                }
                let qualified = match &e.name.prefix {
                    Some(p) => format!("{p}:{}", e.name.local),
                    None => e.name.local.to_string(),
                };
                if html {
                    qualified == q.to_ascii_lowercase()
                } else {
                    &qualified == q
                }
            }
            Filter::Namespaced(ns, local) => {
                let ns_ok = match ns.as_deref() {
                    Some("*") => true,
                    Some(n) => &*e.name.ns == n,
                    None => e.name.ns == ns!(),
                };
                ns_ok && (local == "*" || &*e.name.local == local.as_str())
            }
            Filter::Classes(want) => {
                !want.is_empty()
                    && dom.attribute(n, "class").is_some_and(|c| {
                        want.iter().all(|w| c.split_ascii_whitespace().any(|x| x == w))
                    })
            }
            Filter::Name(name) => html && dom.attribute(n, "name") == Some(name.as_str()),
            Filter::Html(names, href) => {
                html && names.contains(&&*e.name.local) && (!href || dom.has_attribute(n, "href"))
            }
        }
    }
}

impl List {
    pub fn nodes(&self, dom: &Dom) -> Vec<NodeId> {
        match self {
            List::Children(n) => dom.children(*n).collect(),
            List::Elements(n) => dom
                .children(*n)
                .filter(|c| matches!(dom.node(*c).data, NodeData::Element(_)))
                .collect(),
            List::Static(v) => v.clone(),
            List::Under(root, filter) => dom
                .descendants(*root)
                .skip(1)
                .filter(|n| filter.accepts(dom, *n))
                .collect(),
        }
    }
}

/// A static `NodeList` of `nodes` (`querySelectorAll`).
pub(crate) fn static_list(scope: &mut Scope<'_, '_>, nodes: Vec<NodeId>) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface::NodeList, Box::new(List::Static(nodes)))
}

/// A live `HTMLCollection` of the elements under `root` that `filter`
/// accepts.
pub(crate) fn collection(scope: &mut Scope<'_, '_>, root: NodeId, filter: Filter) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface::HTMLCollection, Box::new(List::Under(root, filter)))
}

/// A live `NodeList` of the elements under `root` that `filter` accepts
/// (`getElementsByName`).
pub(crate) fn live_node_list(scope: &mut Scope<'_, '_>, root: NodeId, filter: Filter) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface::NodeList, Box::new(List::Under(root, filter)))
}

/// `getElementsByClassName`'s classes.
pub(crate) fn classes(names: &str) -> Filter {
    let mut want: Vec<String> = Vec::new();
    for c in names.split_ascii_whitespace() {
        if !want.iter().any(|w| w == c) {
            want.push(c.to_string());
        }
    }
    Filter::Classes(want)
}

pub(crate) fn nodes(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<NodeId>> {
    let host = glue::host(scope);
    let list = host
        .object::<List>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    let dom = host.dom.borrow();
    Ok(list.nodes(&dom))
}

/// `node.childNodes`.
pub(crate) fn child_nodes(scope: &mut Scope<'_, '_>, node: NodeId) -> PlatformRef {
    glue::host(scope).same_object(node, iface::NodeList, || Box::new(List::Children(node)))
}

/// `node.children`.
pub(crate) fn children(scope: &mut Scope<'_, '_>, node: NodeId) -> PlatformRef {
    glue::host(scope).same_object(node, iface::HTMLCollection, || Box::new(List::Elements(node)))
}

impl NodeListImpl for Impl {
    fn item(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<Option<NodeId>> {
        Ok(nodes(scope, this)?.get(index as usize).copied())
    }

    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        Ok(nodes(scope, this)?.len() as u32)
    }
}
