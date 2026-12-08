//! `Text`.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Result, Scope};

impl TextImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>, data: Option<String>) -> Result<NodeId> {
        let host = glue::host(scope);
        let doc = host.document_of(glue::current_realm(scope));
        Ok(host.dom.borrow_mut().create_text(doc, data.unwrap_or_default()))
    }
}
