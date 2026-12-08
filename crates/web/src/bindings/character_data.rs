//! `CharacterData`: text and comments.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Result, Scope};

impl CharacterDataImpl for Impl {
    fn get_data(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(glue::host(scope).dom.borrow().text_content(this))
    }

    fn set_data(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        glue::host(scope).dom.borrow_mut().set_data(this, &value);
        Ok(())
    }

    fn get_length(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        // Length in UTF-16 code units, as script counts.
        Ok(glue::host(scope)
            .dom
            .borrow()
            .text_content(this)
            .encode_utf16()
            .count() as u32)
    }

    fn remove(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        super::node::remove(scope, this);
        Ok(())
    }
}
