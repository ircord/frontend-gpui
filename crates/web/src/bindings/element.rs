//! `Element`: names, attributes, selectors, markup and geometry.

use super::Impl;
use super::generated::*;
use super::html_element::{border_box, handlers};
use crate::dom::{Attr, Dom, LocalName, Namespace, NodeData, NodeId, Prefix, QualName, ns};
use crate::events::{self, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

fn read<R>(scope: &mut Scope<'_, '_>, f: impl FnOnce(&Dom) -> R) -> R {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    f(&dom)
}

fn is_element(d: &Dom, n: NodeId) -> bool {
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

/// An attribute's qualified name, `prefix:local` or `local`.
pub(crate) fn qualified(name: &QualName) -> String {
    match &name.prefix {
        Some(p) => format!("{p}:{}", name.local),
        None => name.local.to_string(),
    }
}

/// The first attribute whose qualified name is `qname` (the DOM's "get an
/// attribute by name").
pub(crate) fn find_by_name<'d>(d: &'d Dom, el: NodeId, qname: &str) -> Option<&'d Attr> {
    d.node(el)
        .element()?
        .attrs
        .iter()
        .find(|a| qualified(&a.name) == qname)
}

/// The DOM's "valid attribute local name": anything but whitespace, NUL,
/// `/`, `>` and `=`.
pub(crate) fn valid_attribute_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\t', '\n', '\x0c', '\r', ' ', '\0', '/', '>', '='])
}

/// The namespace argument as an atom: `null` and `""` are no namespace.
pub(crate) fn namespace(ns: Option<String>) -> Namespace {
    Namespace::from(ns.unwrap_or_default())
}

const ASCII_SPACE: [char; 5] = ['\t', '\n', '\x0c', '\r', ' '];

/// The DOM's "valid element local name": after an ASCII letter anything
/// but whitespace, NUL, `/` and `>`; otherwise `:`, `_` or a non-ASCII
/// character first, then only name characters.
pub(crate) fn valid_element_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => !name.contains(ASCII_SPACE) && !name.contains(['\0', '/', '>']),
        Some(c) if c == ':' || c == '_' || !c.is_ascii() => {
            chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '_') || !c.is_ascii())
        }
        _ => false,
    }
}

/// The DOM's "valid namespace prefix".
fn valid_prefix(prefix: &str) -> bool {
    !prefix.is_empty() && !prefix.contains(ASCII_SPACE) && !prefix.contains(['\0', '/', '>'])
}

/// The DOM's "valid doctype name".
pub(crate) fn valid_doctype_name(name: &str) -> bool {
    !name.contains(ASCII_SPACE) && !name.contains(['\0', '>'])
}

/// What a qualified name names, for its local name's rule.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameOf {
    Element,
    Attribute,
}

/// The DOM's "validate and extract": a qualified name in a namespace,
/// split at its first `:` and checked against the name and namespace
/// rules.
pub(crate) fn validate_and_extract(ns: Option<String>, qname: &str, of: NameOf) -> Result<QualName> {
    let (prefix, local) = match qname.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, qname),
    };
    let local_ok = match of {
        NameOf::Element => valid_element_name(local),
        NameOf::Attribute => valid_attribute_name(local),
    };
    if !prefix.is_none_or(valid_prefix) || !local_ok {
        return Err(Error::Dom(
            "InvalidCharacterError",
            format!("'{qname}' is not a valid qualified name."),
        ));
    }
    let ns = namespace(ns);
    let xml = "http://www.w3.org/XML/1998/namespace";
    let xmlns = "http://www.w3.org/2000/xmlns/";
    let bad = (prefix.is_some() && ns.is_empty())
        || (prefix == Some("xml") && &*ns != xml)
        || ((qname == "xmlns" || prefix == Some("xmlns")) && &*ns != xmlns)
        || (&*ns == xmlns && qname != "xmlns" && prefix != Some("xmlns"));
    if bad {
        return Err(Error::Dom(
            "NamespaceError",
            format!("'{qname}' cannot be in namespace '{ns}'."),
        ));
    }
    Ok(QualName::new(prefix.map(Prefix::from), ns, LocalName::from(local)))
}

/// `insertAdjacent*`'s positions; the node to insert into and before.
enum Where {
    BeforeBegin,
    AfterBegin,
    BeforeEnd,
    AfterEnd,
}

fn position(text: &str) -> Result<Where> {
    Ok(match text.to_ascii_lowercase().as_str() {
        "beforebegin" => Where::BeforeBegin,
        "afterbegin" => Where::AfterBegin,
        "beforeend" => Where::BeforeEnd,
        "afterend" => Where::AfterEnd,
        _ => {
            return Err(Error::Dom(
                "SyntaxError",
                format!("'{text}' is not a valid position."),
            ));
        }
    })
}

/// The DOM's "insert adjacent": `node` placed at `at` relative to `this`;
/// `None` when it has no parent to go into.
fn insert_adjacent(scope: &mut Scope<'_, '_>, this: NodeId, at: Where, node: NodeId) -> Result<Option<NodeId>> {
    let (parent, next) = read(scope, |d| match at {
        Where::BeforeBegin => d.parent(this).map(|p| (p, Some(this))),
        Where::AfterBegin => Some((this, d.node(this).first_child)),
        Where::BeforeEnd => Some((this, None)),
        Where::AfterEnd => d.parent(this).map(|p| (p, d.node(this).next_sibling)),
    })
    .map_or((None, None), |(p, n)| (Some(p), n));
    let Some(parent) = parent else {
        return Ok(None);
    };
    super::node::insert(scope, parent, node, next)?;
    Ok(Some(node))
}

/// Where fragment parsing for `insertAdjacentHTML` and `outerHTML`
/// happens: the element, or the body for a document or fragment parent.
fn context_for(d: &Dom, node: NodeId) -> Result<QualName> {
    match &d.node(node).data {
        NodeData::Element(e) if !(e.name.ns == ns!(html) && &*e.name.local == "html") => Ok(e.name.clone()),
        NodeData::Element(_) | NodeData::Fragment => Ok(QualName::new(None, ns!(html), LocalName::from("body"))),
        _ => Err(Error::Dom(
            "NoModificationAllowedError",
            "The element's parent is not an element.".into(),
        )),
    }
}

/// Parse `markup` as `context`'s children would be, into a fragment
/// owned by `this`'s document.
fn fragment(scope: &mut Scope<'_, '_>, this: NodeId, context: QualName, markup: &str) -> NodeId {
    let host = glue::host(scope);
    let owner = host.dom.borrow().node(this).owner;
    crate::html::parse_fragment(&host.dom, owner, context, markup)
}

fn sides(r: crate::render::Rect) -> super::dom_rect_read_only::RectData {
    r.into()
}

/// Pointer Events: a pointer ID that is not one of the active pointers
/// (the mouse, and any pointer with a button down) is a `NotFoundError`.
fn known_pointer(scope: &mut Scope<'_, '_>, id: i32) -> Result<()> {
    let host = glue::host(scope);
    if id == crate::input::MOUSE || host.pointer.borrow().pressed.contains_key(&id) {
        Ok(())
    } else {
        Err(Error::Dom(
            "NotFoundError",
            format!("No active pointer with the ID {id}."),
        ))
    }
}

/// `classList` and the other token lists of an element: one object per
/// element and attribute, keyed by the interface whose attribute it is.
pub(crate) fn token_list(scope: &mut Scope<'_, '_>, this: NodeId, key: u16, attr: &'static str, supported: Option<&'static [&'static str]>) -> PlatformRef {
    glue::host(scope).same_object_keyed(this, key, iface::DOMTokenList, || {
        Box::new(super::dom_token_list::Tokens {
            element: this,
            attr,
            supported,
        })
    })
}

impl ElementImpl for Impl {
    handlers!(Target::Node, NodeId;
        get_onfullscreenchange set_onfullscreenchange "fullscreenchange",
        get_onfullscreenerror set_onfullscreenerror "fullscreenerror",
    );

    fn get_children(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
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
        super::attr::set_local(scope, this, "id", &value);
        Ok(())
    }

    fn get_class_name(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| d.attribute(this, "class").unwrap_or("").to_string()))
    }

    fn set_class_name(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        super::attr::set_local(scope, this, "class", &value);
        Ok(())
    }

    fn get_class_list(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(token_list(scope, this, iface::DOMTokenList, "class", None))
    }

    fn get_slot(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| d.attribute(this, "slot").unwrap_or("").to_string()))
    }

    fn set_slot(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        super::attr::set_local(scope, this, "slot", &value);
        Ok(())
    }

    fn has_attributes(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(read(scope, |d| {
            d.node(this).element().is_some_and(|e| !e.attrs.is_empty())
        }))
    }

    fn get_attributes(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(glue::host(scope).same_object(this, iface::NamedNodeMap, || {
            Box::new(super::named_node_map::Attributes(this))
        }))
    }

    fn get_attribute_names(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Vec<String>> {
        Ok(read(scope, |d| {
            d.node(this)
                .element()
                .map(|e| e.attrs.iter().map(|a| qualified(&a.name)).collect())
                .unwrap_or_default()
        }))
    }

    fn get_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<Option<String>> {
        let name = attr_name(scope, this, &name);
        Ok(read(scope, |d| find_by_name(d, this, &name).map(|a| a.value.clone())))
    }

    fn get_attribute_ns(scope: &mut Scope<'_, '_>, this: NodeId, ns: Option<String>, local: String) -> Result<Option<String>> {
        let ns = namespace(ns);
        Ok(read(scope, |d| d.attribute_ns(this, &ns, &local).map(str::to_string)))
    }

    fn set_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String, value: String) -> Result<()> {
        if !valid_attribute_name(&name) {
            return Err(Error::Dom(
                "InvalidCharacterError",
                format!("'{name}' is not a valid attribute name."),
            ));
        }
        let name = attr_name(scope, this, &name);
        let existing = read(scope, |d| find_by_name(d, this, &name).map(|a| a.name.clone()));
        match existing {
            Some(q) => super::attr::set(scope, this, q, &value),
            None => super::attr::set_local(scope, this, &name, &value),
        }
        Ok(())
    }

    fn set_attribute_ns(scope: &mut Scope<'_, '_>, this: NodeId, ns: Option<String>, qname: String, value: String) -> Result<()> {
        let q = validate_and_extract(ns, &qname, NameOf::Attribute)?;
        super::attr::set(scope, this, q, &value);
        Ok(())
    }

    fn remove_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<()> {
        let name = attr_name(scope, this, &name);
        let existing = read(scope, |d| find_by_name(d, this, &name).map(|a| a.name.clone()));
        if let Some(q) = existing {
            super::attr::remove(scope, this, &q.ns, &q.local);
        }
        Ok(())
    }

    fn remove_attribute_ns(scope: &mut Scope<'_, '_>, this: NodeId, ns: Option<String>, local: String) -> Result<()> {
        let ns = namespace(ns);
        super::attr::remove(scope, this, &ns, &local);
        Ok(())
    }

    fn toggle_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String, force: Option<bool>) -> Result<bool> {
        if !valid_attribute_name(&name) {
            return Err(Error::Dom(
                "InvalidCharacterError",
                format!("'{name}' is not a valid attribute name."),
            ));
        }
        let name = attr_name(scope, this, &name);
        let has = read(scope, |d| find_by_name(d, this, &name).is_some());
        let want = force.unwrap_or(!has);
        if want && !has {
            super::attr::set_local(scope, this, &name, "");
        } else if !want && has {
            Self::remove_attribute(scope, this, name)?;
        }
        Ok(want)
    }

    fn has_attribute(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<bool> {
        let name = attr_name(scope, this, &name);
        Ok(read(scope, |d| find_by_name(d, this, &name).is_some()))
    }

    fn has_attribute_ns(scope: &mut Scope<'_, '_>, this: NodeId, ns: Option<String>, local: String) -> Result<bool> {
        let ns = namespace(ns);
        Ok(read(scope, |d| d.attribute_ns(this, &ns, &local).is_some()))
    }

    fn get_attribute_node(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<Option<PlatformRef>> {
        let name = attr_name(scope, this, &name);
        let found = read(scope, |d| find_by_name(d, this, &name).map(|a| a.name.clone()));
        Ok(found.map(|q| super::attr::attached(scope, this, q)))
    }

    fn get_attribute_node_ns(scope: &mut Scope<'_, '_>, this: NodeId, ns: Option<String>, local: String) -> Result<Option<PlatformRef>> {
        let ns = namespace(ns);
        let found = read(scope, |d| {
            d.node(this)
                .element()
                .and_then(|e| e.attrs.iter().find(|a| a.name.ns == ns && *a.name.local == *local))
                .map(|a| a.name.clone())
        });
        Ok(found.map(|q| super::attr::attached(scope, this, q)))
    }

    fn set_attribute_node(scope: &mut Scope<'_, '_>, this: NodeId, attr: PlatformRef) -> Result<Option<PlatformRef>> {
        super::attr::set_on(scope, this, attr)
    }

    fn set_attribute_node_ns(scope: &mut Scope<'_, '_>, this: NodeId, attr: PlatformRef) -> Result<Option<PlatformRef>> {
        super::attr::set_on(scope, this, attr)
    }

    fn remove_attribute_node(scope: &mut Scope<'_, '_>, this: NodeId, attr: PlatformRef) -> Result<PlatformRef> {
        super::attr::remove_from(scope, this, attr)
    }

    fn closest(scope: &mut Scope<'_, '_>, this: NodeId, selectors: String) -> Result<Option<NodeId>> {
        super::node::closest(scope, this, &selectors)
    }

    fn matches(scope: &mut Scope<'_, '_>, this: NodeId, selectors: String) -> Result<bool> {
        super::node::matches(scope, this, &selectors)
    }

    fn webkit_matches_selector(scope: &mut Scope<'_, '_>, this: NodeId, selectors: String) -> Result<bool> {
        super::node::matches(scope, this, &selectors)
    }

    fn get_elements_by_tag_name(scope: &mut Scope<'_, '_>, this: NodeId, name: String) -> Result<PlatformRef> {
        Ok(super::node_list::collection(scope, this, super::node_list::Filter::QualifiedName(name)))
    }

    fn get_elements_by_tag_name_ns(scope: &mut Scope<'_, '_>, this: NodeId, ns: Option<String>, local: String) -> Result<PlatformRef> {
        let ns = ns.filter(|n| !n.is_empty());
        Ok(super::node_list::collection(scope, this, super::node_list::Filter::Namespaced(ns, local)))
    }

    fn get_elements_by_class_name(scope: &mut Scope<'_, '_>, this: NodeId, names: String) -> Result<PlatformRef> {
        let filter = super::node_list::classes(&names);
        Ok(super::node_list::collection(scope, this, filter))
    }

    fn insert_adjacent_element(scope: &mut Scope<'_, '_>, this: NodeId, r#where: String, element: NodeId) -> Result<Option<NodeId>> {
        let at = position(&r#where)?;
        insert_adjacent(scope, this, at, element)
    }

    fn insert_adjacent_text(scope: &mut Scope<'_, '_>, this: NodeId, r#where: String, data: String) -> Result<()> {
        let at = position(&r#where)?;
        let text = {
            let host = glue::host(scope);
            let mut dom = host.dom.borrow_mut();
            let owner = dom.node(this).owner;
            dom.create_text(owner, data)
        };
        insert_adjacent(scope, this, at, text)?;
        Ok(())
    }

    fn get_inner_html(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| crate::html::serialize(d, this, false)))
    }

    fn set_inner_html(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        let (context, template) = read(scope, |d| {
            let e = d.node(this).element().expect("an element");
            (e.name.clone(), d.node(this).html_name() == Some("template"))
        });
        // A template's markup goes into its contents.
        let target = if template {
            <Impl as HTMLTemplateElementImpl>::get_content(scope, this)?
        } else {
            this
        };
        let frag = fragment(scope, this, context, &value);
        let children: Vec<NodeId> = read(scope, |d| d.children(target).collect());
        for c in children {
            super::node::remove(scope, c);
        }
        super::node::insert(scope, target, frag, None)?;
        Ok(())
    }

    fn get_outer_html(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| crate::html::serialize(d, this, true)))
    }

    fn set_outer_html(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        let Some(parent) = read(scope, |d| d.parent(this)) else {
            return Ok(());
        };
        let context = read(scope, |d| context_for(d, parent))?;
        let frag = fragment(scope, this, context, &value);
        <Impl as NodeImpl>::replace_child(scope, parent, frag, this)?;
        Ok(())
    }

    fn insert_adjacent_html(scope: &mut Scope<'_, '_>, this: NodeId, pos: String, markup: String) -> Result<()> {
        let at = position(&pos)?;
        let context = match at {
            Where::BeforeBegin | Where::AfterEnd => {
                let parent = read(scope, |d| d.parent(this)).ok_or_else(|| {
                    Error::Dom(
                        "NoModificationAllowedError",
                        "The element has no parent.".into(),
                    )
                })?;
                read(scope, |d| context_for(d, parent))?
            }
            Where::AfterBegin | Where::BeforeEnd => read(scope, |d| context_for(d, this))?,
        };
        let frag = fragment(scope, this, context, &markup);
        insert_adjacent(scope, this, at, frag)?;
        Ok(())
    }

    fn get_client_rects(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        let rects = border_box(scope, this).map(sides).into_iter().collect();
        Ok(super::dom_rect_list::new_list(scope, rects))
    }

    fn get_bounding_client_rect(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        let r = border_box(scope, this).map(sides).unwrap_or_default();
        Ok(super::dom_rect_read_only::new_rect(scope, iface::DOMRect, r))
    }

    fn check_visibility<'s>(scope: &mut Scope<'s, '_>, this: NodeId, _options: Value<'s>) -> Result<bool> {
        Ok(border_box(scope, this).is_some())
    }

    /// The page shows at its own size and never scrolls, so scrolling
    /// does nothing and every scroll offset is 0.
    fn scroll_into_view<'s>(_scope: &mut Scope<'s, '_>, _this: NodeId, _arg: Value<'s>) -> Result<()> {
        Ok(())
    }

    fn scroll<'s>(_scope: &mut Scope<'s, '_>, _this: NodeId, _x: Value<'s>, _y: Option<f64>) -> Result<()> {
        Ok(())
    }

    fn scroll_to<'s>(_scope: &mut Scope<'s, '_>, _this: NodeId, _x: Value<'s>, _y: Option<f64>) -> Result<()> {
        Ok(())
    }

    fn scroll_by<'s>(_scope: &mut Scope<'s, '_>, _this: NodeId, _x: Value<'s>, _y: Option<f64>) -> Result<()> {
        Ok(())
    }

    fn get_scroll_top(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<f64> {
        Ok(0.0)
    }

    fn set_scroll_top(_scope: &mut Scope<'_, '_>, _this: NodeId, _value: f64) -> Result<()> {
        Ok(())
    }

    fn get_scroll_left(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<f64> {
        Ok(0.0)
    }

    fn set_scroll_left(_scope: &mut Scope<'_, '_>, _this: NodeId, _value: f64) -> Result<()> {
        Ok(())
    }

    fn get_scroll_width(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        Self::get_client_width(scope, this)
    }

    fn get_scroll_height(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        Self::get_client_height(scope, this)
    }

    /// Borders are not known here: the client box is the border box.
    fn get_client_top(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<i32> {
        Ok(0)
    }

    fn get_client_left(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<i32> {
        Ok(0)
    }

    fn get_client_width(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        Ok(border_box(scope, this).map_or(0, |r| r.width as i32))
    }

    fn get_client_height(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        Ok(border_box(scope, this).map_or(0, |r| r.height as i32))
    }

    fn set_pointer_capture(scope: &mut Scope<'_, '_>, this: NodeId, pointer_id: i32) -> Result<()> {
        if !read(scope, |d| d.is_connected(this)) {
            return Err(Error::Dom(
                "InvalidStateError",
                "The element is not in a document.".into(),
            ));
        }
        known_pointer(scope, pointer_id)?;
        // Only a pointer with a button down can be captured.
        if !glue::host(scope).pointer.borrow().pressed.contains_key(&pointer_id) {
            return Ok(());
        }
        glue::host(scope).pointer_capture.borrow_mut().insert(pointer_id, this);
        Ok(())
    }

    fn release_pointer_capture(scope: &mut Scope<'_, '_>, this: NodeId, pointer_id: i32) -> Result<()> {
        known_pointer(scope, pointer_id)?;
        let host = glue::host(scope);
        let mut capture = host.pointer_capture.borrow_mut();
        if capture.get(&pointer_id) == Some(&this) {
            capture.remove(&pointer_id);
        }
        Ok(())
    }

    fn has_pointer_capture(scope: &mut Scope<'_, '_>, this: NodeId, pointer_id: i32) -> Result<bool> {
        Ok(glue::host(scope).pointer_capture.borrow().get(&pointer_id) == Some(&this))
    }

    /// The player shows inline in a message and cannot take the screen:
    /// fullscreen is refused, as a browser refuses it without permission.
    fn request_fullscreen<'s>(scope: &mut Scope<'s, '_>, this: NodeId, _options: Value<'s>) -> Result<Value<'s>> {
        // Fullscreen's "reject": a trusted, composed `fullscreenerror` in
        // a later task, never synchronously inside the call.
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        events::queue_trusted(&host, realm, Target::Node(this), "fullscreenerror", true, true);
        glue::rejected_type_error(scope, "Fullscreen is not available.")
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

    fn before<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::before(scope, this, nodes)
    }

    fn after<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::after(scope, this, nodes)
    }

    fn replace_with<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
        super::node::replace_with(scope, this, nodes)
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
