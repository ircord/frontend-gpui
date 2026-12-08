//! `DOMImplementation` (`document.implementation`).

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

/// The document whose implementation object this is.
pub(crate) struct Implementation(pub NodeId);

fn document(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<NodeId> {
    glue::host(scope)
        .object::<Implementation>(this)
        .map(|i| i.0)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

pub(crate) fn of(scope: &mut Scope<'_, '_>, doc: NodeId) -> PlatformRef {
    glue::host(scope).same_object(doc, iface::DOMImplementation, || Box::new(Implementation(doc)))
}

impl DOMImplementationImpl for Impl {
    fn create_document_type(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String, public_id: String, system_id: String) -> Result<NodeId> {
        if !super::element::valid_doctype_name(&name) {
            return Err(Error::Dom("InvalidCharacterError", format!("'{name}' is not a valid doctype name.")));
        }
        let doc = document(scope, this)?;
        Ok(glue::host(scope)
            .dom
            .borrow_mut()
            .create_doctype(doc, name, public_id, system_id))
    }

    /// A new HTML document with a doctype, `html`, `head`, an optional
    /// `title` and `body`. It has no window, so no script runs in it.
    fn create_html_document(scope: &mut Scope<'_, '_>, _this: PlatformRef, title: Option<String>) -> Result<NodeId> {
        let host = glue::host(scope);
        let mut dom = host.dom.borrow_mut();
        let doc = dom.create_document(None);
        let doctype = dom.create_doctype(doc, "html".into(), String::new(), String::new());
        dom.append(doc, doctype);
        let html = dom.create_html_element(doc, "html");
        dom.append(doc, html);
        let head = dom.create_html_element(doc, "head");
        dom.append(html, head);
        if let Some(t) = title {
            let el = dom.create_html_element(doc, "title");
            dom.append(head, el);
            let text = dom.create_text(doc, t);
            dom.append(el, text);
        }
        let body = dom.create_html_element(doc, "body");
        dom.append(html, body);
        Ok(doc)
    }

    fn has_feature(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<bool> {
        Ok(true)
    }
}
