//! `HTMLScriptElement`: attributes reflected; setting `src` on an inserted
//! script that has not run starts it.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Result, Scope};
use crate::page;

fn get(scope: &mut Scope<'_, '_>, this: NodeId, name: &str) -> String {
    glue::host(scope)
        .dom
        .borrow()
        .attribute(this, name)
        .unwrap_or("")
        .to_string()
}

fn set(scope: &mut Scope<'_, '_>, this: NodeId, name: &str, value: &str) {
    glue::host(scope).dom.borrow_mut().set_attribute(this, name, value);
}

fn flag(scope: &mut Scope<'_, '_>, this: NodeId, name: &str, on: bool) {
    let host = glue::host(scope);
    let mut dom = host.dom.borrow_mut();
    if on {
        dom.set_attribute(this, name, "");
    } else {
        dom.remove_attribute(this, name);
    }
}

impl HTMLScriptElementImpl for Impl {
    fn get_src(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        let Some(src) = dom.attribute(this, "src") else {
            return Ok(String::new());
        };
        let base = dom.document_data(dom.node(this).owner).and_then(|d| d.url.clone());
        Ok(base
            .and_then(|b| b.join(src).ok())
            .map(|u| u.to_string())
            .unwrap_or_else(|| src.to_string()))
    }

    fn set_src(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "src", &value);
        let host = glue::host(scope);
        page::prepare_script(scope, &host, this);
        Ok(())
    }

    fn get_type(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "type"))
    }

    fn set_type(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "type", &value);
        Ok(())
    }

    fn get_no_module(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(glue::host(scope).dom.borrow().has_attribute(this, "nomodule"))
    }

    fn set_no_module(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        flag(scope, this, "nomodule", value);
        Ok(())
    }

    fn get_async(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        // A script made by script is async unless told otherwise.
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        let parser = dom.node(this).element().is_some_and(|e| e.parser_inserted);
        Ok(dom.has_attribute(this, "async") || !parser)
    }

    fn set_async(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        flag(scope, this, "async", value);
        Ok(())
    }

    fn get_defer(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(glue::host(scope).dom.borrow().has_attribute(this, "defer"))
    }

    fn set_defer(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        flag(scope, this, "defer", value);
        Ok(())
    }

    fn get_cross_origin(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(glue::host(scope)
            .dom
            .borrow()
            .attribute(this, "crossorigin")
            .map(|v| if v == "use-credentials" { v } else { "anonymous" }.to_string()))
    }

    fn set_cross_origin(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<String>) -> Result<()> {
        match value {
            Some(v) => set(scope, this, "crossorigin", &v),
            None => flag(scope, this, "crossorigin", false),
        }
        Ok(())
    }

    fn get_text(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(glue::host(scope).dom.borrow().child_text(this))
    }

    fn set_text(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        glue::host(scope).dom.borrow_mut().set_text_content(this, &value);
        Ok(())
    }

    fn get_integrity(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "integrity"))
    }

    fn set_integrity(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "integrity", &value);
        Ok(())
    }

    fn get_referrer_policy(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "referrerpolicy"))
    }

    fn set_referrer_policy(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "referrerpolicy", &value);
        Ok(())
    }

    fn get_nonce(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "nonce"))
    }

    fn set_nonce(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "nonce", &value);
        Ok(())
    }
}
