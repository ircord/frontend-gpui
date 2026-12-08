//! `HTMLTemplateElement`.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Result, Scope};

impl HTMLTemplateElementImpl for Impl {
    /// The parser gives a template its contents; one made by script gets
    /// an empty fragment on first read.
    fn get_content(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<NodeId> {
        let host = glue::host(scope);
        let mut dom = host.dom.borrow_mut();
        if let Some(c) = dom.node(this).element().and_then(|e| e.template_contents) {
            return Ok(c);
        }
        let owner = dom.node(this).owner;
        let frag = dom.create_fragment(owner);
        dom.set_template_contents(this, frag);
        Ok(frag)
    }
}
