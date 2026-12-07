//! `HTMLCollection`: a node's element children.

use super::Impl;
use super::generated::*;
use super::node_list::nodes;
use crate::dom::NodeId;
use crate::js::glue::{self, PlatformRef, Result, Scope};

impl HTMLCollectionImpl for Impl {
    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        Ok(nodes(scope, this)?.len() as u32)
    }

    fn item(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<Option<NodeId>> {
        Ok(nodes(scope, this)?.get(index as usize).copied())
    }

    fn named_item(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<Option<NodeId>> {
        let list = nodes(scope, this)?;
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        Ok(list.into_iter().find(|n| {
            dom.attribute(*n, "id") == Some(name.as_str())
                || dom.attribute(*n, "name") == Some(name.as_str())
        }))
    }
}
