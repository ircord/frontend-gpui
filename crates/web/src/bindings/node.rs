//! `Node`: reading and changing the tree. Every insertion goes through
//! [`insert`], which runs HTML's insertion steps (scripts, frames).

use super::Impl;
use super::generated::*;
use crate::dom::{NodeData, NodeId, ns};
use crate::js::glue::{self, Error, Result, Scope};
use crate::page;

fn hierarchy(msg: &str) -> Error {
    Error::Dom("HierarchyRequestError", msg.into())
}

/// The DOM standard's checks before `node` goes into `parent` before
/// `child`.
fn validate(
    dom: &crate::dom::Dom,
    parent: NodeId,
    node: NodeId,
    child: Option<NodeId>,
) -> Result<()> {
        if !matches!(
            dom.node(parent).data,
            NodeData::Document(_) | NodeData::Element(_) | NodeData::Fragment
        ) {
            return Err(hierarchy("The parent cannot have children."));
        }
        if dom.is_inclusive_ancestor(node, parent) {
            return Err(hierarchy("The new child contains the parent."));
        }
        if let Some(c) = child
            && dom.parent(c) != Some(parent)
        {
            return Err(Error::Dom(
                "NotFoundError",
                "The node before which the new node is to be inserted is not a child of this node."
                    .into(),
            ));
        }
        if matches!(dom.node(node).data, NodeData::Document(_)) {
            return Err(hierarchy("A document cannot be inserted."));
        }
        if matches!(dom.node(parent).data, NodeData::Document(_))
            && matches!(dom.node(node).data, NodeData::Text(_))
        {
            return Err(hierarchy("Text cannot be a child of a document."));
        }
    Ok(())
}

/// Insert `node` into `parent` before `child`, after the DOM standard's
/// validity checks; then the insertion steps.
pub(crate) fn insert(
    scope: &mut Scope<'_, '_>,
    parent: NodeId,
    node: NodeId,
    child: Option<NodeId>,
) -> Result<NodeId> {
    let host = glue::host(scope);
    validate(&host.dom.borrow(), parent, node, child)?;
    // Inserting a node before itself inserts it before its next sibling.
    let child = if child == Some(node) {
        host.dom.borrow().node(node).next_sibling
    } else {
        child
    };
    let was_connected = host.dom.borrow().is_connected(node);
    let inserted = host.dom.borrow_mut().insert_before(parent, node, child);
    if was_connected {
        page::removed(&host);
    }
    page::inserted(scope, &host, &inserted);
    Ok(node)
}

pub(crate) fn remove(scope: &mut Scope<'_, '_>, node: NodeId) {
    let host = glue::host(scope);
    host.dom.borrow_mut().remove(node);
    page::removed(&host);
}

fn read<R>(scope: &mut Scope<'_, '_>, f: impl FnOnce(&crate::dom::Dom) -> R) -> R {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    f(&dom)
}

impl NodeImpl for Impl {
    fn get_child_nodes(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<crate::js::glue::PlatformRef> {
        Ok(super::node_list::child_nodes(scope, this))
    }

    fn get_node_type(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(read(scope, |d| match d.node(this).data {
            NodeData::Element(_) => 1,
            NodeData::Text(_) => 3,
            NodeData::ProcessingInstruction { .. } => 7,
            NodeData::Comment(_) => 8,
            NodeData::Document(_) => 9,
            NodeData::Doctype { .. } => 10,
            NodeData::Fragment => 11,
        }))
    }

    fn get_node_name(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| match &d.node(this).data {
            NodeData::Element(e) => {
                let local = match &e.name.prefix {
                    Some(p) => format!("{p}:{}", e.name.local),
                    None => e.name.local.to_string(),
                };
                if e.name.ns == ns!(html) {
                    local.to_ascii_uppercase()
                } else {
                    local
                }
            }
            NodeData::Text(_) => "#text".into(),
            NodeData::ProcessingInstruction { target, .. } => target.clone(),
            NodeData::Comment(_) => "#comment".into(),
            NodeData::Document(_) => "#document".into(),
            NodeData::Doctype { name, .. } => name.clone(),
            NodeData::Fragment => "#document-fragment".into(),
        }))
    }

    fn get_base_uri(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| {
            d.document_data(d.node(this).owner)
                .and_then(|x| x.url.as_ref().map(|u| u.to_string()))
                .unwrap_or_else(|| "about:blank".into())
        }))
    }

    fn get_is_connected(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(read(scope, |d| d.is_connected(this)))
    }

    fn get_owner_document(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            let n = d.node(this);
            (!matches!(n.data, NodeData::Document(_))).then_some(n.owner)
        }))
    }

    fn get_parent_node(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.parent(this)))
    }

    fn get_parent_element(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            d.parent(this)
                .filter(|p| matches!(d.node(*p).data, NodeData::Element(_)))
        }))
    }

    fn has_child_nodes(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(read(scope, |d| d.node(this).first_child.is_some()))
    }

    fn get_first_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.node(this).first_child))
    }

    fn get_last_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.node(this).last_child))
    }

    fn get_previous_sibling(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.node(this).prev_sibling))
    }

    fn get_next_sibling(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.node(this).next_sibling))
    }

    fn get_node_value(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(read(scope, |d| match &d.node(this).data {
            NodeData::Text(t) | NodeData::Comment(t) => Some(t.clone()),
            NodeData::ProcessingInstruction { data, .. } => Some(data.clone()),
            _ => None,
        }))
    }

    fn set_node_value(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<String>) -> Result<()> {
        let host = glue::host(scope);
        host.dom
            .borrow_mut()
            .set_data(this, value.as_deref().unwrap_or(""));
        Ok(())
    }

    fn get_text_content(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(read(scope, |d| match d.node(this).data {
            NodeData::Document(_) | NodeData::Doctype { .. } => None,
            _ => Some(d.text_content(this)),
        }))
    }

    fn set_text_content(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<String>) -> Result<()> {
        let host = glue::host(scope);
        host.dom
            .borrow_mut()
            .set_text_content(this, value.as_deref().unwrap_or(""));
        page::removed(&host);
        Ok(())
    }

    fn is_same_node(_scope: &mut Scope<'_, '_>, this: NodeId, other: Option<NodeId>) -> Result<bool> {
        Ok(other == Some(this))
    }

    fn contains(scope: &mut Scope<'_, '_>, this: NodeId, other: Option<NodeId>) -> Result<bool> {
        Ok(match other {
            Some(o) => read(scope, |d| d.is_inclusive_ancestor(this, o)),
            None => false,
        })
    }

    fn insert_before(scope: &mut Scope<'_, '_>, this: NodeId, node: NodeId, child: Option<NodeId>) -> Result<NodeId> {
        insert(scope, this, node, child)
    }

    fn append_child(scope: &mut Scope<'_, '_>, this: NodeId, node: NodeId) -> Result<NodeId> {
        insert(scope, this, node, None)
    }

    fn replace_child(scope: &mut Scope<'_, '_>, this: NodeId, node: NodeId, child: NodeId) -> Result<NodeId> {
        if read(scope, |d| d.parent(child)) != Some(this) {
            return Err(Error::Dom(
                "NotFoundError",
                "The node to be replaced is not a child of this node.".into(),
            ));
        }
        if node != child {
            // Checked as if `child` were already gone, before anything
            // changes: a throw leaves the tree as it was.
            let host = glue::host(scope);
            validate(&host.dom.borrow(), this, node, None)?;
            let next = read(scope, |d| d.node(child).next_sibling);
            let before = if next == Some(node) {
                read(scope, |d| d.node(node).next_sibling)
            } else {
                next
            };
            remove(scope, child);
            insert(scope, this, node, before)?;
        }
        Ok(child)
    }

    fn remove_child(scope: &mut Scope<'_, '_>, this: NodeId, child: NodeId) -> Result<NodeId> {
        if read(scope, |d| d.parent(child)) != Some(this) {
            return Err(Error::Dom(
                "NotFoundError",
                "The node to be removed is not a child of this node.".into(),
            ));
        }
        remove(scope, child);
        Ok(child)
    }
}
