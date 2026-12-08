//! `NodeList`: live (a node's children) or a snapshot.

use super::Impl;
use super::generated::*;
use crate::dom::{Dom, NodeData, NodeId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub enum List {
    Children(NodeId),
    /// Element children only (`HTMLCollection`).
    Elements(NodeId),
    Static(Vec<NodeId>),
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
        }
    }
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
