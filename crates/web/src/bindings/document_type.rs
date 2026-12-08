//! `DocumentType`.

use super::Impl;
use super::generated::*;
use crate::dom::{NodeData, NodeId};
use crate::js::glue::{self, Result, Scope, Value};

fn field(scope: &mut Scope<'_, '_>, this: NodeId, which: usize) -> String {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    match &dom.node(this).data {
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => [name, public_id, system_id][which].clone(),
        _ => String::new(),
    }
}

impl DocumentTypeImpl for Impl {
    fn get_name(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(field(scope, this, 0))
    }

    fn get_public_id(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(field(scope, this, 1))
    }

    fn get_system_id(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(field(scope, this, 2))
    }

    fn before<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::before(scope, this, nodes)
    }

    fn after<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::after(scope, this, nodes)
    }

    fn replace_with<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::replace_with(scope, this, nodes)
    }

    fn remove(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        super::node::remove(scope, this);
        Ok(())
    }
}
