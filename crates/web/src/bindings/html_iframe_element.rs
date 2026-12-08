//! `HTMLIFrameElement`: a same-origin `about:blank` child realm per frame.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, PlatformRef, Result, Scope};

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

impl HTMLIFrameElementImpl for Impl {
    fn get_src(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "src"))
    }

    fn set_src(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "src", &value);
        Ok(())
    }

    fn get_name(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "name"))
    }

    fn set_name(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "name", &value);
        Ok(())
    }

    fn get_allow(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "allow"))
    }

    fn set_allow(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "allow", &value);
        Ok(())
    }

    fn get_width(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "width"))
    }

    fn set_width(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "width", &value);
        Ok(())
    }

    fn get_height(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(get(scope, this, "height"))
    }

    fn set_height(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "height", &value);
        Ok(())
    }

    fn get_content_document(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        let host = glue::host(scope);
        Ok(host.realm_of_frame(this).map(|r| host.document_of(r)))
    }

    fn get_content_window(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<PlatformRef>> {
        let host = glue::host(scope);
        Ok(host.realm_of_frame(this).map(|r| PlatformRef {
            iface: GLOBAL.expect("a global interface"),
            id: r.0,
        }))
    }
}
