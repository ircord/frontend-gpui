//! `Document`.

use super::Impl;
use super::generated::*;
use super::html_element::{global_event_handlers, handlers};
use super::node_list::Filter;
use crate::dom::{LocalName, NodeData, NodeId, QualName, ReadyState, ns};
use crate::events::{EventData, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

fn read<R>(scope: &mut Scope<'_, '_>, f: impl FnOnce(&crate::dom::Dom) -> R) -> R {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    f(&dom)
}

fn url(scope: &mut Scope<'_, '_>, this: NodeId) -> Option<url::Url> {
    read(scope, |d| d.document_data(this).and_then(|x| x.url.clone()))
}

/// Keys of the document collections among a document's same-object
/// attributes: past every interface id, so they meet none.
const IMAGES: u16 = u16::MAX - 1;
const EMBEDS: u16 = u16::MAX - 2;
const LINKS: u16 = u16::MAX - 3;
const FORMS: u16 = u16::MAX - 4;
const SCRIPTS: u16 = u16::MAX - 5;

/// A document collection (`document.images` and the rest): one live
/// object per document.
fn collection(scope: &mut Scope<'_, '_>, this: NodeId, key: u16, names: &'static [&'static str], href: bool) -> PlatformRef {
    glue::host(scope).same_object_keyed(this, key, iface::HTMLCollection, || {
        Box::new(super::node_list::List::Under(this, Filter::Html(names, href)))
    })
}

fn head(d: &crate::dom::Dom, doc: NodeId) -> Option<NodeId> {
    let html = d.document_element(doc)?;
    d.children(html).find(|c| d.node(*c).html_name() == Some("head"))
}

fn body(d: &crate::dom::Dom, doc: NodeId) -> Option<NodeId> {
    let html = d.document_element(doc)?;
    d.children(html)
        .find(|c| matches!(d.node(*c).html_name(), Some("body") | Some("frameset")))
}

/// The civil date of a day count since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `document.lastModified`'s format, `MM/DD/YYYY hh:mm:ss`, in UTC.
pub(crate) fn last_modified(secs: i64) -> String {
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!("{m:02}/{d:02}/{y:04} {:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// `document.createEvent`'s interface names (lower case) and what they
/// make.
const EVENT_INTERFACES: &[(&str, &str)] = &[
    ("event", "Event"),
    ("events", "Event"),
    ("htmlevents", "Event"),
    ("svgevents", "Event"),
    ("customevent", "CustomEvent"),
    ("uievent", "UIEvent"),
    ("uievents", "UIEvent"),
    ("mouseevent", "MouseEvent"),
    ("mouseevents", "MouseEvent"),
    ("keyboardevent", "KeyboardEvent"),
    ("focusevent", "FocusEvent"),
    ("compositionevent", "CompositionEvent"),
    ("messageevent", "MessageEvent"),
    ("storageevent", "StorageEvent"),
];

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
        if !super::element::valid_element_name(&local_name) {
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
        Ok(read(scope, |d| body(d, this)))
    }

    fn get_head(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| head(d, this)))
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
        let host = glue::host(scope);
        let active = host.active_element.get().filter(|a| {
            let dom = host.dom.borrow();
            dom.is_connected(*a) && dom.node(*a).owner == this
        });
        match active {
            Some(a) => Ok(Some(a)),
            None => Self::get_body(scope, this),
        }
    }

    fn get_hidden(scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<bool> {
        Ok(!glue::host(scope).visible.get())
    }

    fn get_visibility_state(scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<String> {
        Ok(if glue::host(scope).visible.get() { "visible" } else { "hidden" }.into())
    }

    global_event_handlers!(Target::Node, NodeId);

    handlers!(Target::Node, NodeId;
        get_onreadystatechange set_onreadystatechange "readystatechange",
        get_onvisibilitychange set_onvisibilitychange "visibilitychange",
        get_onfullscreenchange set_onfullscreenchange "fullscreenchange",
        get_onfullscreenerror set_onfullscreenerror "fullscreenerror",
    );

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

    fn construct(scope: &mut Scope<'_, '_>) -> Result<NodeId> {
        Ok(glue::host(scope).dom.borrow_mut().create_document(None))
    }

    fn get_implementation(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(super::dom_implementation::of(scope, this))
    }

    fn get_elements_by_tag_name(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<PlatformRef> {
        Ok(super::node_list::collection(scope, this, Filter::QualifiedName(name)))
    }

    fn get_elements_by_tag_name_ns(scope: &mut Scope<'_, '_>, this: NodeId, ns: Option<String>, local: String) -> Result<PlatformRef> {
        let ns = ns.filter(|n| !n.is_empty());
        Ok(super::node_list::collection(scope, this, Filter::Namespaced(ns, local)))
    }

    fn get_elements_by_class_name(scope: &mut Scope<'_, '_>, this: NodeId, names: String) -> Result<PlatformRef> {
        let filter = super::node_list::classes(&names);
        Ok(super::node_list::collection(scope, this, filter))
    }

    fn create_element_ns<'s>(scope: &mut Scope<'s, '_>, this: NodeId, ns: Option<String>, qname: String, _options: Value<'s>) -> Result<NodeId> {
        let name = super::element::validate_and_extract(ns, &qname, super::element::NameOf::Element)?;
        Ok(glue::host(scope).dom.borrow_mut().create_element(this, name, Vec::new()))
    }

    fn import_node(scope: &mut Scope<'_, '_>, this: NodeId, node: NodeId, subtree: Option<bool>) -> Result<NodeId> {
        if read(scope, |d| matches!(d.node(node).data, NodeData::Document(_))) {
            return Err(Error::Dom("NotSupportedError", "A document cannot be imported.".into()));
        }
        Ok(glue::host(scope)
            .dom
            .borrow_mut()
            .clone_node(node, this, subtree.unwrap_or(false)))
    }

    fn adopt_node(scope: &mut Scope<'_, '_>, this: NodeId, node: NodeId) -> Result<NodeId> {
        if read(scope, |d| matches!(d.node(node).data, NodeData::Document(_))) {
            return Err(Error::Dom("NotSupportedError", "A document cannot be adopted.".into()));
        }
        super::node::remove(scope, node);
        glue::host(scope).dom.borrow_mut().adopt(node, this);
        Ok(node)
    }

    fn create_attribute(scope: &mut Scope<'_, '_>, _this: NodeId, local: String) -> Result<PlatformRef> {
        if !super::element::valid_attribute_name(&local) {
            return Err(Error::Dom(
                "InvalidCharacterError",
                format!("'{local}' is not a valid attribute name."),
            ));
        }
        let name = QualName::new(None, ns!(), LocalName::from(local.to_ascii_lowercase()));
        Ok(super::attr::detached(scope, name, String::new()))
    }

    fn create_attribute_ns(scope: &mut Scope<'_, '_>, _this: NodeId, ns: Option<String>, qname: String) -> Result<PlatformRef> {
        let name = super::element::validate_and_extract(ns, &qname, super::element::NameOf::Attribute)?;
        Ok(super::attr::detached(scope, name, String::new()))
    }

    fn create_event(scope: &mut Scope<'_, '_>, _this: NodeId, interface: String) -> Result<PlatformRef> {
        let lower = interface.to_ascii_lowercase();
        let iface = EVENT_INTERFACES
            .iter()
            .find(|(n, _)| *n == lower)
            .and_then(|(_, i)| super::interface(i))
            .ok_or_else(|| {
                Error::Dom(
                    "NotSupportedError",
                    format!("'{interface}' events cannot be made here."),
                )
            })?;
        let host = glue::host(scope);
        let data = EventData::new("", false, false, host.now_ms());
        Ok(crate::events::new_event(scope, iface, data))
    }

    fn get_domain(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(url(scope, this)
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default())
    }

    /// Setting the domain only narrows it to a parent domain of the
    /// page's host, which changes nothing here: every frame of the page
    /// already shares its realm's security token.
    fn set_domain(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        let host = Self::get_domain(scope, this)?;
        let value = value.to_ascii_lowercase();
        let ok = !host.is_empty()
            && host.parse::<std::net::IpAddr>().is_err()
            && value.contains('.')
            && (host == value || host.ends_with(&format!(".{value}")));
        if ok {
            Ok(())
        } else {
            Err(Error::Dom(
                "SecurityError",
                format!("'{value}' is not a suffix of '{host}'."),
            ))
        }
    }

    fn get_last_modified(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<String> {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        Ok(last_modified(secs))
    }

    fn set_title(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        let (title, head) = read(scope, |d| (d.find_html(this, "title"), head(d, this)));
        let title = match (title, head) {
            (Some(t), _) => t,
            (None, Some(head)) => {
                let t = glue::host(scope).dom.borrow_mut().create_html_element(this, "title");
                super::node::insert(scope, head, t, None)?;
                t
            }
            (None, None) => return Ok(()),
        };
        <Impl as NodeImpl>::set_text_content(scope, title, Some(value))
    }

    fn set_body(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<NodeId>) -> Result<()> {
        let Some(new) = value.filter(|v| {
            read(scope, |d| matches!(d.node(*v).html_name(), Some("body") | Some("frameset")))
        }) else {
            return Err(Error::Dom(
                "HierarchyRequestError",
                "The new body must be a body or frameset element.".into(),
            ));
        };
        let (old, html) = read(scope, |d| (body(d, this), d.document_element(this)));
        if old == Some(new) {
            return Ok(());
        }
        let Some(html) = html else {
            return Err(Error::Dom(
                "HierarchyRequestError",
                "The document has no root element.".into(),
            ));
        };
        match old {
            Some(old) => {
                <Impl as NodeImpl>::replace_child(scope, html, new, old)?;
            }
            None => {
                super::node::insert(scope, html, new, None)?;
            }
        }
        Ok(())
    }

    fn get_elements_by_name(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<PlatformRef> {
        Ok(super::node_list::live_node_list(scope, this, Filter::Name(name)))
    }

    fn get_dir(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        match read(scope, |d| d.document_element(this)) {
            Some(html) => Ok(super::html_element::enumerated(scope, html, "dir", &["ltr", "rtl", "auto"], "", "")),
            None => Ok(String::new()),
        }
    }

    fn set_dir(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        if let Some(html) = read(scope, |d| d.document_element(this)) {
            super::html_element::set_attr(scope, html, "dir", Some(&value));
        }
        Ok(())
    }

    fn get_images(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(collection(scope, this, IMAGES, &["img"], false))
    }

    fn get_embeds(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(collection(scope, this, EMBEDS, &["embed"], false))
    }

    fn get_plugins(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Self::get_embeds(scope, this)
    }

    fn get_links(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(collection(scope, this, LINKS, &["a", "area"], true))
    }

    fn get_forms(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(collection(scope, this, FORMS, &["form"], false))
    }

    fn get_scripts(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(collection(scope, this, SCRIPTS, &["script"], false))
    }

    fn element_from_point(scope: &mut Scope<'_, '_>, this: NodeId, x: f64, y: f64) -> Result<Option<NodeId>> {
        Ok(Self::elements_from_point(scope, this, x, y)?.into_iter().next())
    }

    fn elements_from_point(scope: &mut Scope<'_, '_>, this: NodeId, x: f64, y: f64) -> Result<Vec<NodeId>> {
        // CSSOM View: nothing outside the viewport (the engine knows only
        // its near edges), and the root element under every point in it.
        if !(x >= 0.0 && y >= 0.0) {
            return Ok(Vec::new());
        }
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        let hit = host.renderer.borrow().hit_test(&dom, x as f32, y as f32);
        let mut out: Vec<NodeId> = hit
            .filter(|n| dom.node(*n).owner == this)
            .map(|n| {
                std::iter::once(n)
                    .chain(dom.ancestors(n))
                    .filter(|a| matches!(dom.node(*a).data, NodeData::Element(_)))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(root) = dom.document_element(this)
            && !out.contains(&root)
        {
            out.push(root);
        }
        Ok(out)
    }

    fn get_scrolling_element(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        let quirks = read(scope, |d| d.document_data(this).is_some_and(|x| x.quirks));
        if quirks {
            Self::get_body(scope, this)
        } else {
            Self::get_document_element(scope, this)
        }
    }

    /// The player shows inline and cannot take the screen (see
    /// `Element.requestFullscreen`).
    fn get_fullscreen(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<bool> {
        Ok(false)
    }

    fn get_fullscreen_enabled(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<bool> {
        Ok(false)
    }

    fn get_fullscreen_element(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<Option<NodeId>> {
        Ok(None)
    }

    fn exit_fullscreen<'s>(scope: &mut Scope<'s, '_>, _this: NodeId) -> Result<Value<'s>> {
        glue::rejected_type_error(scope, "Nothing is fullscreen.")
    }

    fn get_last_element_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            d.children(this)
                .filter(|c| matches!(d.node(*c).data, NodeData::Element(_)))
                .last()
        }))
    }

    fn prepend<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::prepend(scope, this, nodes)
    }

    fn append<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::append(scope, this, nodes)
    }

    fn replace_children<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::replace_children(scope, this, nodes)
    }

    fn query_selector(scope: &mut Scope<'_, '_>, this: NodeId, selectors: String) -> Result<Option<NodeId>> {
        super::node::query_selector(scope, this, &selectors)
    }

    fn query_selector_all(scope: &mut Scope<'_, '_>, this: NodeId, selectors: String) -> Result<PlatformRef> {
        super::node::query_selector_all(scope, this, &selectors)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn last_modified_is_formatted_as_browsers_do() {
        assert_eq!(super::last_modified(0), "01/01/1970 00:00:00");
        assert_eq!(super::last_modified(1_700_000_000), "11/14/2023 22:13:20");
    }
}
