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
        if name.is_empty() {
            return Ok(None);
        }
        Ok(list.into_iter().find(|n| {
            dom.attribute(*n, "id") == Some(name.as_str())
                || (dom.node(*n).html_name().is_some()
                    && dom.attribute(*n, "name") == Some(name.as_str()))
        }))
    }

    fn supported_property_names(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<String>> {
        let list = nodes(scope, this)?;
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        let mut names: Vec<String> = Vec::new();
        for n in list {
            let id = dom.attribute(n, "id");
            let name = dom.node(n).html_name().and(dom.attribute(n, "name"));
            for v in [id, name].into_iter().flatten() {
                if !v.is_empty() && !names.iter().any(|x| x == v) {
                    names.push(v.to_string());
                }
            }
        }
        Ok(names)
    }
}
