//! `HTMLTitleElement`.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Result, Scope};

impl HTMLTitleElementImpl for Impl {
    fn get_text(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(glue::host(scope).dom.borrow().child_text(this))
    }

    fn set_text(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        <Impl as NodeImpl>::set_text_content(scope, this, Some(value))
    }
}
