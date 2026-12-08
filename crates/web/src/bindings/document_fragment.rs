//! `DocumentFragment`.

use super::Impl;
use super::generated::*;
use crate::dom::{NodeData, NodeId};
use crate::js::glue::{self, PlatformRef, Result, Scope, Value};

fn elements(scope: &mut Scope<'_, '_>, this: NodeId) -> Vec<NodeId> {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    dom.children(this)
        .filter(|c| matches!(dom.node(*c).data, NodeData::Element(_)))
        .collect()
}

impl DocumentFragmentImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>) -> Result<NodeId> {
        let host = glue::host(scope);
        let doc = host.document_of(glue::current_realm(scope));
        Ok(host.dom.borrow_mut().create_fragment(doc))
    }

    fn get_children(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(super::node_list::children(scope, this))
    }

    fn get_first_element_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(elements(scope, this).first().copied())
    }

    fn get_last_element_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(elements(scope, this).last().copied())
    }

    fn get_child_element_count(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(elements(scope, this).len() as u32)
    }

    fn prepend<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::prepend(scope, this, nodes)
    }

    fn append<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::append(scope, this, nodes)
    }

    fn replace_children<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::replace_children(scope, this, nodes)
    }

    fn query_selector(scope: &mut Scope<'_, '_>, this: NodeId, selectors: String) -> Result<Option<NodeId>> {
        super::node::query_selector(scope, this, &selectors)
    }

    fn query_selector_all(scope: &mut Scope<'_, '_>, this: NodeId, selectors: String) -> Result<PlatformRef> {
        super::node::query_selector_all(scope, this, &selectors)
    }

    fn get_element_by_id(scope: &mut Scope<'_, '_>, this: NodeId, id: String) -> Result<Option<NodeId>> {
        Ok(glue::host(scope).dom.borrow().get_element_by_id(this, &id))
    }
}
