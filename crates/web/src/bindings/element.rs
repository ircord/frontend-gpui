//! `Element`: names and attributes.

use super::Impl;
use super::generated::*;
use crate::dom::{NodeData, NodeId, ns};
use crate::js::glue::{self, Result, Scope};

fn read<R>(scope: &mut Scope<'_, '_>, f: impl FnOnce(&crate::dom::Dom) -> R) -> R {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    f(&dom)
}

fn is_element(d: &crate::dom::Dom, n: NodeId) -> bool {
    matches!(d.node(n).data, NodeData::Element(_))
}

/// Attribute names of HTML elements in HTML documents are lower case.
fn attr_name(scope: &mut Scope<'_, '_>, this: NodeId, name: &str) -> String {
    let html = read(scope, |d| {
        d.node(this)
            .element()
            .is_some_and(|e| e.name.ns == ns!(html))
    });
    if html {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    }
}

impl ElementImpl for Impl {
    fn get_children(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<crate::js::glue::PlatformRef> {
        Ok(super::node_list::children(scope, this))
    }

    fn get_namespace_uri(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(read(scope, |d| {
            d.node(this)
                .element()
                .map(|e| e.name.ns.to_string())
                .filter(|n| !n.is_empty())
        }))
    }

    fn get_prefix(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(read(scope, |d| {
            d.node(this)
                .element()
                .and_then(|e| e.name.prefix.as_ref().map(|p| p.to_string()))
        }))
    }

    fn get_local_name(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| {
            d.node(this)
                .element()
                .map(|e| e.name.local.to_string())
                .unwrap_or_default()
        }))
    }

    fn get_tag_name(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        <Impl as NodeImpl>::get_node_name(scope, this)
    }

    fn get_id(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| d.attribute(this, "id").unwrap_or("").to_string()))
    }

    fn set_id(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        glue::host(scope).dom.borrow_mut().set_attribute(this, "id", &value);
        Ok(())
    }

    fn get_class_name(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| d.attribute(this, "class").unwrap_or("").to_string()))
    }

    fn set_class_name(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        glue::host(scope).dom.borrow_mut().set_attribute(this, "class", &value);
        Ok(())
    }

    fn has_attributes(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(read(scope, |d| {
            d.node(this).element().is_some_and(|e| !e.attrs.is_empty())
        }))
    }

    fn get_attribute_names(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Vec<String>> {
        Ok(read(scope, |d| {
            d.node(this)
                .element()
                .map(|e| e.attrs.iter().map(|a| a.name.local.to_string()).collect())
                .unwrap_or_default()
        }))
    }

    fn get_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<Option<String>> {
        let name = attr_name(scope, this, &name);
        Ok(read(scope, |d| d.attribute(this, &name).map(str::to_string)))
    }

    fn set_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String, value: String) -> Result<()> {
        let name = attr_name(scope, this, &name);
        glue::host(scope).dom.borrow_mut().set_attribute(this, &name, &value);
        Ok(())
    }

    fn remove_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<()> {
        let name = attr_name(scope, this, &name);
        glue::host(scope).dom.borrow_mut().remove_attribute(this, &name);
        Ok(())
    }

    fn toggle_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String, force: Option<bool>) -> Result<bool> {
        let name = attr_name(scope, this, &name);
        let has = read(scope, |d| d.has_attribute(this, &name));
        let want = force.unwrap_or(!has);
        let host = glue::host(scope);
        if want && !has {
            host.dom.borrow_mut().set_attribute(this, &name, "");
        } else if !want && has {
            host.dom.borrow_mut().remove_attribute(this, &name);
        }
        Ok(want)
    }

    fn has_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<bool> {
        let name = attr_name(scope, this, &name);
        Ok(read(scope, |d| d.has_attribute(this, &name)))
    }

    fn get_first_element_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.children(this).find(|c| is_element(d, *c))))
    }

    fn get_last_element_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.children(this).filter(|c| is_element(d, *c)).last()))
    }

    fn get_child_element_count(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(read(scope, |d| d.children(this).filter(|c| is_element(d, *c)).count() as u32))
    }

    fn get_previous_element_sibling(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            std::iter::successors(d.node(this).prev_sibling, |n| d.node(*n).prev_sibling)
                .find(|n| is_element(d, *n))
        }))
    }

    fn get_next_element_sibling(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            std::iter::successors(d.node(this).next_sibling, |n| d.node(*n).next_sibling)
                .find(|n| is_element(d, *n))
        }))
    }

    fn remove(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        super::node::remove(scope, this);
        Ok(())
    }
}
