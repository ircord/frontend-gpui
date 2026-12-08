//! `Document`.

use super::Impl;
use super::generated::*;
use crate::dom::{NodeData, NodeId, ReadyState};
use crate::events::{self, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

fn read<R>(scope: &mut Scope<'_, '_>, f: impl FnOnce(&crate::dom::Dom) -> R) -> R {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    f(&dom)
}

fn url(scope: &mut Scope<'_, '_>, this: NodeId) -> Option<url::Url> {
    read(scope, |d| d.document_data(this).and_then(|x| x.url.clone()))
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == ':')
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

impl DocumentImpl for Impl {
    fn get_children(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(super::node_list::children(scope, this))
    }

    fn get_location(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<PlatformRef>> {
        let host = glue::host(scope);
        Ok(host
            .realm_of_document(this)
            .map(|r| super::location::location(scope, r)))
    }

    fn get_url(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(url(scope, this).map_or_else(|| "about:blank".into(), |u| u.to_string()))
    }

    fn get_document_uri(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        <Impl as DocumentImpl>::get_url(scope, this)
    }

    fn get_compat_mode(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        let quirks = read(scope, |d| d.document_data(this).is_some_and(|x| x.quirks));
        Ok(if quirks { "BackCompat" } else { "CSS1Compat" }.into())
    }

    fn get_character_set(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<String> {
        Ok("UTF-8".into())
    }

    fn get_content_type(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<String> {
        Ok("text/html".into())
    }

    fn get_doctype(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            d.children(this)
                .find(|c| matches!(d.node(*c).data, NodeData::Doctype { .. }))
        }))
    }

    fn get_document_element(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.document_element(this)))
    }

    fn create_element<'s>(scope: &mut Scope<'s, '_>, this: NodeId, local_name: String, _options: Value<'s>) -> Result<NodeId> {
        if !valid_name(&local_name) {
            return Err(Error::Dom(
                "InvalidCharacterError",
                format!("'{local_name}' is not a valid name."),
            ));
        }
        let host = glue::host(scope);
        Ok(host
            .dom
            .borrow_mut()
            .create_html_element(this, &local_name.to_ascii_lowercase()))
    }

    fn create_document_fragment(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<NodeId> {
        Ok(glue::host(scope).dom.borrow_mut().create_fragment(this))
    }

    fn create_text_node(scope: &mut Scope<'_, '_>, this: NodeId, data: String) -> Result<NodeId> {
        Ok(glue::host(scope).dom.borrow_mut().create_text(this, data))
    }

    fn create_comment(scope: &mut Scope<'_, '_>, this: NodeId, data: String) -> Result<NodeId> {
        Ok(glue::host(scope).dom.borrow_mut().create_comment(this, data))
    }

    fn get_element_by_id(scope: &mut Scope<'_, '_>, this: NodeId, id: String) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.get_element_by_id(this, &id)))
    }

    fn get_referrer(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        // The top document was loaded with the embedder as referrer; a
        // frame's is its parent's URL.
        let host = glue::host(scope);
        let realm = host.realm_of_document(this);
        let parent = realm.and_then(|r| host.realm(r).parent);
        Ok(match parent {
            Some(p) => {
                let doc = host.document_of(p);
                url(scope, doc).map(|u| u.to_string()).unwrap_or_default()
            }
            None if url(scope, this).is_some_and(|u| u.scheme() != "about") => {
                crate::net::EMBEDDER.to_string()
            }
            None => String::new(),
        })
    }

    fn get_cookie(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        let host = glue::host(scope);
        Ok(match url(scope, this) {
            Some(u) if matches!(u.scheme(), "http" | "https") => host.net.document_cookie(&u),
            _ => String::new(),
        })
    }

    fn set_cookie(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        let host = glue::host(scope);
        if let Some(u) = url(scope, this).filter(|u| matches!(u.scheme(), "http" | "https")) {
            host.net.set_document_cookie(&u, &value);
        }
        Ok(())
    }

    fn get_ready_state(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| {
            match d.document_data(this).map(|x| x.ready_state).unwrap_or_default() {
                ReadyState::Loading => "loading",
                ReadyState::Interactive => "interactive",
                ReadyState::Complete => "complete",
            }
            .to_string()
        }))
    }

    fn get_title(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| {
            d.find_html(this, "title")
                .map(|t| d.text_content(t).split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default()
        }))
    }

    fn get_body(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            let html = d.document_element(this)?;
            d.children(html).find(|c| {
                matches!(d.node(*c).html_name(), Some("body") | Some("frameset"))
            })
        }))
    }

    fn get_head(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            let html = d.document_element(this)?;
            d.children(html).find(|c| d.node(*c).html_name() == Some("head"))
        }))
    }

    fn get_current_script(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        let host = glue::host(scope);
        let current = host.current_script.borrow().last().copied();
        Ok(current.filter(|s| host.dom.borrow().node(*s).owner == this))
    }

    fn get_default_view(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<PlatformRef>> {
        let host = glue::host(scope);
        Ok(host.realm_of_document(this).map(|r| PlatformRef {
            iface: GLOBAL.expect("a global interface"),
            id: r.0,
        }))
    }

    fn has_focus(scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<bool> {
        Ok(glue::host(scope).focused.get())
    }

    fn get_active_element(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Self::get_body(scope, this)
    }

    fn get_hidden(scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<bool> {
        Ok(!glue::host(scope).visible.get())
    }

    fn get_visibility_state(scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<String> {
        Ok(if glue::host(scope).visible.get() { "visible" } else { "hidden" }.into())
    }

    fn get_onreadystatechange<'s>(scope: &mut Scope<'s, '_>, this: NodeId) -> Result<Value<'s>> {
        Ok(events::get_handler(scope, Target::Node(this), "readystatechange"))
    }

    fn set_onreadystatechange<'s>(scope: &mut Scope<'s, '_>, this: NodeId, value: Value<'s>) -> Result<()> {
        events::set_handler(scope, Target::Node(this), "readystatechange", Some(value));
        Ok(())
    }

    fn get_onvisibilitychange<'s>(scope: &mut Scope<'s, '_>, this: NodeId) -> Result<Value<'s>> {
        Ok(events::get_handler(scope, Target::Node(this), "visibilitychange"))
    }

    fn set_onvisibilitychange<'s>(scope: &mut Scope<'s, '_>, this: NodeId, value: Value<'s>) -> Result<()> {
        events::set_handler(scope, Target::Node(this), "visibilitychange", Some(value));
        Ok(())
    }

    fn get_first_element_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Self::get_document_element(scope, this)
    }

    fn get_child_element_count(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(read(scope, |d| {
            d.children(this)
                .filter(|c| matches!(d.node(*c).data, NodeData::Element(_)))
                .count() as u32
        }))
    }
}
