//! `CharacterData`: text and comments. Offsets count UTF-16 code units,
//! as script does. The text itself is kept as UTF-8 (a Rust `String`), so
//! an offset that splits a surrogate pair leaves U+FFFD on both sides and
//! joining the halves again does not bring the character back; browsers
//! keep the lone surrogates.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Error, Result, Scope, Value};

fn units(scope: &mut Scope<'_, '_>, this: NodeId) -> Vec<u16> {
    glue::host(scope).dom.borrow().text_content(this).encode_utf16().collect()
}

/// The DOM's "replace data": `count` units at `offset` become `data`.
pub(crate) fn replace(scope: &mut Scope<'_, '_>, this: NodeId, offset: u32, count: u32, data: &str) -> Result<()> {
    let mut text = units(scope, this);
    let offset = offset as usize;
    if offset > text.len() {
        return Err(Error::Dom(
            "IndexSizeError",
            format!("The offset {offset} is past the end of the data."),
        ));
    }
    let end = offset.saturating_add(count as usize).min(text.len());
    text.splice(offset..end, data.encode_utf16());
    let value = String::from_utf16_lossy(&text);
    glue::host(scope).dom.borrow_mut().set_data(this, &value);
    Ok(())
}

impl CharacterDataImpl for Impl {
    fn get_data(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(glue::host(scope).dom.borrow().text_content(this))
    }

    fn set_data(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        glue::host(scope).dom.borrow_mut().set_data(this, &value);
        Ok(())
    }

    fn get_length(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(units(scope, this).len() as u32)
    }

    fn substring_data(scope: &mut Scope<'_, '_>, this: NodeId, offset: u32, count: u32) -> Result<String> {
        let text = units(scope, this);
        let offset = offset as usize;
        if offset > text.len() {
            return Err(Error::Dom(
                "IndexSizeError",
                format!("The offset {offset} is past the end of the data."),
            ));
        }
        let end = offset.saturating_add(count as usize).min(text.len());
        Ok(String::from_utf16_lossy(&text[offset..end]))
    }

    fn append_data(scope: &mut Scope<'_, '_>, this: NodeId, data: String) -> Result<()> {
        let len = units(scope, this).len() as u32;
        replace(scope, this, len, 0, &data)
    }

    fn insert_data(scope: &mut Scope<'_, '_>, this: NodeId, offset: u32, data: String) -> Result<()> {
        replace(scope, this, offset, 0, &data)
    }

    fn delete_data(scope: &mut Scope<'_, '_>, this: NodeId, offset: u32, count: u32) -> Result<()> {
        replace(scope, this, offset, count, "")
    }

    fn replace_data(scope: &mut Scope<'_, '_>, this: NodeId, offset: u32, count: u32, data: String) -> Result<()> {
        replace(scope, this, offset, count, &data)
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

    fn get_previous_element_sibling(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        <Impl as ElementImpl>::get_previous_element_sibling(scope, this)
    }

    fn get_next_element_sibling(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        <Impl as ElementImpl>::get_next_element_sibling(scope, this)
    }
}
