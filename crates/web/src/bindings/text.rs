//! `Text`.

use super::Impl;
use super::generated::*;
use crate::dom::{NodeData, NodeId};
use crate::js::glue::{self, Error, Result, Scope};

impl TextImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>, data: Option<String>) -> Result<NodeId> {
        let host = glue::host(scope);
        let doc = host.document_of(glue::current_realm(scope));
        Ok(host.dom.borrow_mut().create_text(doc, data.unwrap_or_default()))
    }

    fn split_text(scope: &mut Scope<'_, '_>, this: NodeId, offset: u32) -> Result<NodeId> {
        let text: Vec<u16> = glue::host(scope).dom.borrow().text_content(this).encode_utf16().collect();
        let offset = offset as usize;
        if offset > text.len() {
            return Err(Error::Dom(
                "IndexSizeError",
                format!("The offset {offset} is past the end of the text."),
            ));
        }
        let tail = String::from_utf16_lossy(&text[offset..]);
        let (new, parent, next) = {
            let host = glue::host(scope);
            let mut dom = host.dom.borrow_mut();
            let owner = dom.node(this).owner;
            let new = dom.create_text(owner, tail);
            (new, dom.parent(this), dom.node(this).next_sibling)
        };
        if let Some(parent) = parent {
            super::node::insert(scope, parent, new, next)?;
        }
        super::character_data::replace(scope, this, offset as u32, u32::MAX, "")?;
        Ok(new)
    }

    fn get_whole_text(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        let is_text = |n: &NodeId| matches!(dom.node(*n).data, NodeData::Text(_));
        let mut first = this;
        while let Some(p) = dom.node(first).prev_sibling.filter(is_text) {
            first = p;
        }
        let mut out = String::new();
        let mut at = Some(first);
        while let Some(n) = at.filter(is_text) {
            if let NodeData::Text(t) = &dom.node(n).data {
                out.push_str(t);
            }
            at = dom.node(n).next_sibling;
        }
        Ok(out)
    }
}
