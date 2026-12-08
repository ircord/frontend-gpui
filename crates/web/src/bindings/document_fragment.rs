//! `DocumentFragment`.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, PlatformRef, Result, Scope};

impl DocumentFragmentImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>) -> Result<NodeId> {
        let host = glue::host(scope);
        let doc = host.document_of(glue::current_realm(scope));
        Ok(host.dom.borrow_mut().create_fragment(doc))
    }

    fn get_children(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(super::node_list::children(scope, this))
    }

    fn get_element_by_id(scope: &mut Scope<'_, '_>, this: NodeId, id: String) -> Result<Option<NodeId>> {
        Ok(glue::host(scope).dom.borrow().get_element_by_id(this, &id))
    }
}
