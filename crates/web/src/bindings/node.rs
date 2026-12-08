//! `Node`: reading and changing the tree. Every insertion goes through
//! [`insert`], which runs HTML's insertion steps (scripts, frames).

use super::Impl;
use super::generated::*;
use crate::dom::{Dom, Namespace, NodeData, NodeId, ns};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::page;
use crate::selector::{SelectorList, State};

fn hierarchy(msg: &str) -> Error {
    Error::Dom("HierarchyRequestError", msg.into())
}

/// The DOM standard's checks before `node` goes into `parent` before
/// `child`.
fn validate(
    dom: &crate::dom::Dom,
    parent: NodeId,
    node: NodeId,
    child: Option<NodeId>,
    replaced: Option<NodeId>,
) -> Result<()> {
        if !matches!(
            dom.node(parent).data,
            NodeData::Document(_) | NodeData::Element(_) | NodeData::Fragment
        ) {
            return Err(hierarchy("The parent cannot have children."));
        }
        if dom.is_host_including_inclusive_ancestor(node, parent) {
            return Err(hierarchy("The new child contains the parent."));
        }
        if let Some(c) = child
            && dom.parent(c) != Some(parent)
        {
            return Err(Error::Dom(
                "NotFoundError",
                "The node before which the new node is to be inserted is not a child of this node."
                    .into(),
            ));
        }
        if matches!(dom.node(node).data, NodeData::Document(_)) {
            return Err(hierarchy("A document cannot be inserted."));
        }
        if matches!(dom.node(parent).data, NodeData::Document(_))
            && matches!(dom.node(node).data, NodeData::Text(_))
        {
            return Err(hierarchy("Text cannot be a child of a document."));
        }
        if matches!(dom.node(node).data, NodeData::Doctype { .. })
            && !matches!(dom.node(parent).data, NodeData::Document(_))
        {
            return Err(hierarchy("A doctype can only be a child of a document."));
        }
        if matches!(dom.node(parent).data, NodeData::Document(_)) {
            document_rules(dom, parent, node, child, replaced)?;
        }
    Ok(())
}

/// The DOM's rules for a document's children: one element at most, one
/// doctype at most, the doctype before the element. `replaced` is the
/// child being replaced, which no longer counts.
fn document_rules(
    dom: &crate::dom::Dom,
    parent: NodeId,
    node: NodeId,
    child: Option<NodeId>,
    replaced: Option<NodeId>,
) -> Result<()> {
    let is_element = |n: &NodeId| matches!(dom.node(*n).data, NodeData::Element(_));
    let is_doctype = |n: &NodeId| matches!(dom.node(*n).data, NodeData::Doctype { .. });
    let others = || dom.children(parent).filter(|c| Some(*c) != replaced);
    let doctype_after = |c: NodeId| {
        std::iter::successors(dom.node(c).next_sibling, |s| dom.node(*s).next_sibling)
            .any(|s| is_doctype(&s))
    };
    let element_before = |c: NodeId| {
        std::iter::successors(dom.node(c).prev_sibling, |s| dom.node(*s).prev_sibling)
            .any(|s| Some(s) != replaced && is_element(&s))
    };
    // An element going in, alone or in a fragment.
    let element_fits = || {
        !(others().any(|c| is_element(&c))
            || (replaced.is_none() && child.is_some_and(|c| is_doctype(&c)))
            || child.is_some_and(doctype_after))
    };
    match &dom.node(node).data {
        NodeData::Fragment => {
            let elements = dom.children(node).filter(is_element).count();
            if elements > 1 || dom.children(node).any(|c| matches!(dom.node(c).data, NodeData::Text(_))) {
                return Err(hierarchy("A document can have only one element child and no text."));
            }
            if elements == 1 && !element_fits() {
                return Err(hierarchy("A document can have only one element child, after its doctype."));
            }
        }
        NodeData::Element(_) => {
            if !element_fits() {
                return Err(hierarchy("A document can have only one element child, after its doctype."));
            }
        }
        NodeData::Doctype { .. } => {
            let taken = others().any(|c| is_doctype(&c));
            let late = match child {
                Some(c) => element_before(c),
                None => others().any(|c| is_element(&c)),
            };
            if taken || late {
                return Err(hierarchy("A document can have only one doctype, before its element."));
            }
        }
        _ => {}
    }
    Ok(())
}

/// Insert `node` into `parent` before `child`, after the DOM standard's
/// validity checks; then the insertion steps.
pub(crate) fn insert(
    scope: &mut Scope<'_, '_>,
    parent: NodeId,
    node: NodeId,
    child: Option<NodeId>,
) -> Result<NodeId> {
    let host = glue::host(scope);
    validate(&host.dom.borrow(), parent, node, child, None)?;
    // Inserting a node before itself inserts it before its next sibling.
    let child = if child == Some(node) {
        host.dom.borrow().node(node).next_sibling
    } else {
        child
    };
    let was_connected = host.dom.borrow().is_connected(node);
    let inserted = host.dom.borrow_mut().insert_before(parent, node, child);
    if was_connected {
        page::removed(&host);
    }
    page::inserted(scope, &host, &inserted);
    Ok(node)
}

pub(crate) fn remove(scope: &mut Scope<'_, '_>, node: NodeId) {
    let host = glue::host(scope);
    host.dom.borrow_mut().remove(node);
    page::removed(&host);
}

fn read<R>(scope: &mut Scope<'_, '_>, f: impl FnOnce(&crate::dom::Dom) -> R) -> R {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    f(&dom)
}

/// The document a node belongs to (a document's is itself).
pub(crate) fn document_of(scope: &mut Scope<'_, '_>, node: NodeId) -> NodeId {
    read(scope, |d| d.node(node).owner)
}

/// The DOM's "convert nodes into a node": the one node, a text node for
/// a string, or a fragment holding them all.
pub(crate) fn nodes_to_node<'s>(scope: &mut Scope<'s, '_>, doc: NodeId, values: Vec<Value<'s>>) -> Result<NodeId> {
    let mut nodes = Vec::with_capacity(values.len());
    for v in values {
        let node = match glue::to_node(scope, v, iface::Node, "Node") {
            Ok(n) => n,
            Err(_) => {
                let text = glue::to_string(scope, v)?;
                glue::host(scope).dom.borrow_mut().create_text(doc, text)
            }
        };
        nodes.push(node);
    }
    if nodes.len() == 1 {
        return Ok(nodes[0]);
    }
    let frag = glue::host(scope).dom.borrow_mut().create_fragment(doc);
    for n in nodes {
        insert(scope, frag, n, None)?;
    }
    Ok(frag)
}

/// The nodes among `(Node or DOMString)` arguments.
fn node_args<'s>(scope: &mut Scope<'s, '_>, values: &[Value<'s>]) -> Vec<NodeId> {
    values
        .iter()
        .filter_map(|v| glue::to_node(scope, *v, iface::Node, "Node").ok())
        .collect()
}

/// `ParentNode.prepend`.
pub(crate) fn prepend<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
    let doc = document_of(scope, this);
    let node = nodes_to_node(scope, doc, nodes)?;
    let first = read(scope, |d| d.node(this).first_child);
    insert(scope, this, node, first)?;
    Ok(())
}

/// `ParentNode.append`.
pub(crate) fn append<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
    let doc = document_of(scope, this);
    let node = nodes_to_node(scope, doc, nodes)?;
    insert(scope, this, node, None)?;
    Ok(())
}

/// `ParentNode.replaceChildren`.
pub(crate) fn replace_children<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
    let doc = document_of(scope, this);
    let node = nodes_to_node(scope, doc, nodes)?;
    {
        let host = glue::host(scope);
        validate(&host.dom.borrow(), this, node, None, None)?;
    }
    let children: Vec<NodeId> = read(scope, |d| d.children(this).collect());
    for c in children {
        remove(scope, c);
    }
    insert(scope, this, node, None)?;
    Ok(())
}

/// `ChildNode.before`.
pub(crate) fn before<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
    let Some(parent) = read(scope, |d| d.parent(this)) else {
        return Ok(());
    };
    let given = node_args(scope, &nodes);
    let prev = read(scope, |d| {
        std::iter::successors(d.node(this).prev_sibling, |s| d.node(*s).prev_sibling)
            .find(|s| !given.contains(s))
    });
    let doc = document_of(scope, this);
    let node = nodes_to_node(scope, doc, nodes)?;
    let reference = read(scope, |d| match prev {
        Some(p) => d.node(p).next_sibling,
        None => d.node(parent).first_child,
    });
    insert(scope, parent, node, reference)?;
    Ok(())
}

/// The first following sibling not among `given`.
fn viable_next(scope: &mut Scope<'_, '_>, this: NodeId, given: &[NodeId]) -> Option<NodeId> {
    read(scope, |d| {
        std::iter::successors(d.node(this).next_sibling, |s| d.node(*s).next_sibling)
            .find(|s| !given.contains(s))
    })
}

/// `ChildNode.after`.
pub(crate) fn after<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
    let Some(parent) = read(scope, |d| d.parent(this)) else {
        return Ok(());
    };
    let given = node_args(scope, &nodes);
    let next = viable_next(scope, this, &given);
    let doc = document_of(scope, this);
    let node = nodes_to_node(scope, doc, nodes)?;
    insert(scope, parent, node, next)?;
    Ok(())
}

/// `ChildNode.replaceWith`.
pub(crate) fn replace_with<'s>(scope: &mut Scope<'s, '_>, this: NodeId, nodes: Vec<Value<'s>>) -> Result<()> {
    let Some(parent) = read(scope, |d| d.parent(this)) else {
        return Ok(());
    };
    let given = node_args(scope, &nodes);
    let next = viable_next(scope, this, &given);
    let doc = document_of(scope, this);
    let node = nodes_to_node(scope, doc, nodes)?;
    if read(scope, |d| d.parent(this)) == Some(parent) {
        <Impl as NodeImpl>::replace_child(scope, parent, node, this)?;
    } else {
        insert(scope, parent, node, next)?;
    }
    Ok(())
}

fn selectors(text: &str) -> Result<SelectorList> {
    SelectorList::parse(text).map_err(|_| {
        Error::Dom(
            "SyntaxError",
            format!("'{text}' is not a valid selector."),
        )
    })
}

/// Run `f` with the DOM and the element states selectors ask about.
fn with_state<R>(scope: &mut Scope<'_, '_>, f: impl FnOnce(&Dom, &State<'_>) -> R) -> R {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    let checked = |n: NodeId| super::html_input_element::checked_state(&host, n);
    let focused = host.active_element.get();
    let pointer = host.pointer.borrow();
    let state = State {
        focused,
        focus_visible: focused.is_some() && !pointer.focus_by_pointer,
        hovered: host.hovered.get(),
        active: pointer.pressed.values().next().copied(),
        checked: Some(&checked),
    };
    f(&dom, &state)
}

/// `querySelector` on a document, fragment or element.
pub(crate) fn query_selector(scope: &mut Scope<'_, '_>, this: NodeId, text: &str) -> Result<Option<NodeId>> {
    let list = selectors(text)?;
    Ok(with_state(scope, |d, s| list.query_first(d, this, s)))
}

/// `querySelectorAll`: a static `NodeList`.
pub(crate) fn query_selector_all(scope: &mut Scope<'_, '_>, this: NodeId, text: &str) -> Result<PlatformRef> {
    let list = selectors(text)?;
    let found = with_state(scope, |d, s| list.query_all(d, this, s));
    Ok(super::node_list::static_list(scope, found))
}

/// `matches`: whether `el` matches.
pub(crate) fn matches(scope: &mut Scope<'_, '_>, el: NodeId, text: &str) -> Result<bool> {
    let list = selectors(text)?;
    Ok(with_state(scope, |d, s| list.matches(d, el, Some(el), s)))
}

/// `closest`: `el` or its nearest ancestor element that matches.
pub(crate) fn closest(scope: &mut Scope<'_, '_>, el: NodeId, text: &str) -> Result<Option<NodeId>> {
    let list = selectors(text)?;
    Ok(with_state(scope, |d, s| {
        std::iter::once(el)
            .chain(d.ancestors(el))
            .take_while(|n| matches!(d.node(*n).data, NodeData::Element(_)))
            .find(|n| list.matches(d, *n, Some(el), s))
    }))
}

/// Whether `a` and `b` are equal in the DOM's sense (`isEqualNode`),
/// walking both trees with a stack of its own.
fn equal(d: &Dom, a: NodeId, b: NodeId) -> bool {
    let mut todo = vec![(a, b)];
    while let Some((a, b)) = todo.pop() {
        if !equal_one(d, a, b) || d.children(a).count() != d.children(b).count() {
            return false;
        }
        todo.extend(d.children(a).zip(d.children(b)));
    }
    true
}

fn equal_one(d: &Dom, a: NodeId, b: NodeId) -> bool {
    match (&d.node(a).data, &d.node(b).data) {
        (
            NodeData::Doctype {
                name: n1,
                public_id: p1,
                system_id: s1,
            },
            NodeData::Doctype {
                name: n2,
                public_id: p2,
                system_id: s2,
            },
        ) => n1 == n2 && p1 == p2 && s1 == s2,
        (NodeData::Element(x), NodeData::Element(y)) => {
            x.name == y.name
                && x.attrs.len() == y.attrs.len()
                && x.attrs.iter().all(|a| {
                    y.attrs.iter().any(|b| {
                        a.name.ns == b.name.ns && a.name.local == b.name.local && a.value == b.value
                    })
                })
        }
        (
            NodeData::ProcessingInstruction { target: t1, data: d1 },
            NodeData::ProcessingInstruction { target: t2, data: d2 },
        ) => t1 == t2 && d1 == d2,
        (NodeData::Text(x), NodeData::Text(y)) | (NodeData::Comment(x), NodeData::Comment(y)) => x == y,
        (NodeData::Document(_), NodeData::Document(_)) | (NodeData::Fragment, NodeData::Fragment) => true,
        _ => false,
    }
}

/// The namespace `prefix` stands for at `node` (the DOM's "locate a
/// namespace").
fn locate_namespace(d: &Dom, node: NodeId, prefix: Option<&str>) -> Option<String> {
    let xmlns = Namespace::from("http://www.w3.org/2000/xmlns/");
    match &d.node(node).data {
        NodeData::Element(e) => {
            if prefix == Some("xml") {
                return Some("http://www.w3.org/XML/1998/namespace".into());
            }
            if prefix == Some("xmlns") {
                return Some("http://www.w3.org/2000/xmlns/".into());
            }
            if e.name.ns != ns!() && e.name.prefix.as_deref() == prefix {
                return Some(e.name.ns.to_string());
            }
            let declared = e.attrs.iter().find(|a| {
                a.name.ns == xmlns
                    && match prefix {
                        Some(p) => a.name.prefix.as_deref() == Some("xmlns") && &*a.name.local == p,
                        None => a.name.prefix.is_none() && &*a.name.local == "xmlns",
                    }
            });
            if let Some(a) = declared {
                return (!a.value.is_empty()).then(|| a.value.clone());
            }
            d.parent(node)
                .filter(|p| matches!(d.node(*p).data, NodeData::Element(_)))
                .and_then(|p| locate_namespace(d, p, prefix))
        }
        NodeData::Document(_) => d
            .document_element(node)
            .and_then(|e| locate_namespace(d, e, prefix)),
        NodeData::Doctype { .. } | NodeData::Fragment => None,
        _ => d
            .parent(node)
            .filter(|p| matches!(d.node(*p).data, NodeData::Element(_)))
            .and_then(|p| locate_namespace(d, p, prefix)),
    }
}

/// The prefix bound to `namespace` at `node` (the DOM's "locate a
/// namespace prefix").
fn locate_prefix(d: &Dom, node: NodeId, namespace: &str) -> Option<String> {
    let element = match &d.node(node).data {
        NodeData::Element(_) => Some(node),
        NodeData::Document(_) => d.document_element(node),
        NodeData::Doctype { .. } | NodeData::Fragment => None,
        _ => d
            .parent(node)
            .filter(|p| matches!(d.node(*p).data, NodeData::Element(_))),
    }?;
    let xmlns = Namespace::from("http://www.w3.org/2000/xmlns/");
    let mut at = Some(element);
    while let Some(el) = at {
        let e = d.node(el).element()?;
        if &*e.name.ns == namespace
            && let Some(p) = &e.name.prefix
        {
            return Some(p.to_string());
        }
        if let Some(a) = e.attrs.iter().find(|a| {
            a.name.ns == xmlns && a.name.prefix.as_deref() == Some("xmlns") && a.value == namespace
        }) {
            return Some(a.name.local.to_string());
        }
        at = d
            .parent(el)
            .filter(|p| matches!(d.node(*p).data, NodeData::Element(_)));
    }
    None
}

impl NodeImpl for Impl {
    fn get_child_nodes(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<crate::js::glue::PlatformRef> {
        Ok(super::node_list::child_nodes(scope, this))
    }

    fn get_node_type(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(read(scope, |d| match d.node(this).data {
            NodeData::Element(_) => 1,
            NodeData::Text(_) => 3,
            NodeData::ProcessingInstruction { .. } => 7,
            NodeData::Comment(_) => 8,
            NodeData::Document(_) => 9,
            NodeData::Doctype { .. } => 10,
            NodeData::Fragment => 11,
        }))
    }

    fn get_node_name(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| match &d.node(this).data {
            NodeData::Element(e) => {
                let local = match &e.name.prefix {
                    Some(p) => format!("{p}:{}", e.name.local),
                    None => e.name.local.to_string(),
                };
                if e.name.ns == ns!(html) {
                    local.to_ascii_uppercase()
                } else {
                    local
                }
            }
            NodeData::Text(_) => "#text".into(),
            NodeData::ProcessingInstruction { target, .. } => target.clone(),
            NodeData::Comment(_) => "#comment".into(),
            NodeData::Document(_) => "#document".into(),
            NodeData::Doctype { name, .. } => name.clone(),
            NodeData::Fragment => "#document-fragment".into(),
        }))
    }

    fn get_base_uri(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(read(scope, |d| {
            d.document_data(d.node(this).owner)
                .and_then(|x| x.url.as_ref().map(|u| u.to_string()))
                .unwrap_or_else(|| "about:blank".into())
        }))
    }

    fn get_is_connected(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(read(scope, |d| d.is_connected(this)))
    }

    fn get_owner_document(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            let n = d.node(this);
            (!matches!(n.data, NodeData::Document(_))).then_some(n.owner)
        }))
    }

    fn get_parent_node(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.parent(this)))
    }

    fn get_parent_element(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| {
            d.parent(this)
                .filter(|p| matches!(d.node(*p).data, NodeData::Element(_)))
        }))
    }

    fn has_child_nodes(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(read(scope, |d| d.node(this).first_child.is_some()))
    }

    fn get_first_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.node(this).first_child))
    }

    fn get_last_child(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.node(this).last_child))
    }

    fn get_previous_sibling(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.node(this).prev_sibling))
    }

    fn get_next_sibling(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(read(scope, |d| d.node(this).next_sibling))
    }

    fn get_node_value(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(read(scope, |d| match &d.node(this).data {
            NodeData::Text(t) | NodeData::Comment(t) => Some(t.clone()),
            NodeData::ProcessingInstruction { data, .. } => Some(data.clone()),
            _ => None,
        }))
    }

    fn set_node_value(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<String>) -> Result<()> {
        let host = glue::host(scope);
        host.dom
            .borrow_mut()
            .set_data(this, value.as_deref().unwrap_or(""));
        Ok(())
    }

    fn get_text_content(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(read(scope, |d| match d.node(this).data {
            NodeData::Document(_) | NodeData::Doctype { .. } => None,
            _ => Some(d.text_content(this)),
        }))
    }

    fn set_text_content(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<String>) -> Result<()> {
        let host = glue::host(scope);
        host.dom
            .borrow_mut()
            .set_text_content(this, value.as_deref().unwrap_or(""));
        page::removed(&host);
        Ok(())
    }

    fn is_same_node(_scope: &mut Scope<'_, '_>, this: NodeId, other: Option<NodeId>) -> Result<bool> {
        Ok(other == Some(this))
    }

    fn contains(scope: &mut Scope<'_, '_>, this: NodeId, other: Option<NodeId>) -> Result<bool> {
        Ok(match other {
            Some(o) => read(scope, |d| d.is_inclusive_ancestor(this, o)),
            None => false,
        })
    }

    fn insert_before(scope: &mut Scope<'_, '_>, this: NodeId, node: NodeId, child: Option<NodeId>) -> Result<NodeId> {
        insert(scope, this, node, child)
    }

    fn append_child(scope: &mut Scope<'_, '_>, this: NodeId, node: NodeId) -> Result<NodeId> {
        insert(scope, this, node, None)
    }

    fn replace_child(scope: &mut Scope<'_, '_>, this: NodeId, node: NodeId, child: NodeId) -> Result<NodeId> {
        if read(scope, |d| d.parent(child)) != Some(this) {
            return Err(Error::Dom(
                "NotFoundError",
                "The node to be replaced is not a child of this node.".into(),
            ));
        }
        if node != child {
            // Checked as if `child` were already gone, before anything
            // changes: a throw leaves the tree as it was.
            let host = glue::host(scope);
            validate(&host.dom.borrow(), this, node, Some(child), Some(child))?;
            let next = read(scope, |d| d.node(child).next_sibling);
            let before = if next == Some(node) {
                read(scope, |d| d.node(node).next_sibling)
            } else {
                next
            };
            remove(scope, child);
            insert(scope, this, node, before)?;
        }
        Ok(child)
    }

    fn get_root_node<'s>(scope: &mut Scope<'s, '_>, this: NodeId, _options: Value<'s>) -> Result<NodeId> {
        Ok(read(scope, |d| d.root(this)))
    }

    fn normalize(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        let host = glue::host(scope);
        let mut dom = host.dom.borrow_mut();
        let texts: Vec<NodeId> = dom
            .descendants(this)
            .skip(1)
            .filter(|n| matches!(dom.node(*n).data, NodeData::Text(_)))
            .collect();
        for t in texts {
            // Already merged into an earlier one.
            if dom.parent(t).is_none() && t != this {
                continue;
            }
            let NodeData::Text(own) = &dom.node(t).data else {
                continue;
            };
            if own.is_empty() {
                dom.remove(t);
                continue;
            }
            let mut joined = own.clone();
            let mut merged = Vec::new();
            let mut next = dom.node(t).next_sibling;
            while let Some(n) = next {
                let NodeData::Text(more) = &dom.node(n).data else {
                    break;
                };
                joined.push_str(more);
                merged.push(n);
                next = dom.node(n).next_sibling;
            }
            if !merged.is_empty() {
                dom.set_data(t, &joined);
                for m in merged {
                    dom.remove(m);
                }
            }
        }
        Ok(())
    }

    fn clone_node(scope: &mut Scope<'_, '_>, this: NodeId, subtree: Option<bool>) -> Result<NodeId> {
        let host = glue::host(scope);
        let mut dom = host.dom.borrow_mut();
        let owner = dom.node(this).owner;
        Ok(dom.clone_node(this, owner, subtree.unwrap_or(false)))
    }

    fn is_equal_node(scope: &mut Scope<'_, '_>, this: NodeId, other_node: Option<NodeId>) -> Result<bool> {
        Ok(match other_node {
            Some(o) => read(scope, |d| equal(d, this, o)),
            None => false,
        })
    }

    fn compare_document_position(scope: &mut Scope<'_, '_>, this: NodeId, other: NodeId) -> Result<u32> {
        const DISCONNECTED: u32 = 0x01;
        const PRECEDING: u32 = 0x02;
        const FOLLOWING: u32 = 0x04;
        const CONTAINS: u32 = 0x08;
        const CONTAINED_BY: u32 = 0x10;
        const IMPLEMENTATION_SPECIFIC: u32 = 0x20;
        if this == other {
            return Ok(0);
        }
        Ok(read(scope, |d| {
            if d.root(this) != d.root(other) {
                let order = if other.0 < this.0 { PRECEDING } else { FOLLOWING };
                return DISCONNECTED | IMPLEMENTATION_SPECIFIC | order;
            }
            if d.is_inclusive_ancestor(other, this) {
                return CONTAINS | PRECEDING;
            }
            if d.is_inclusive_ancestor(this, other) {
                return CONTAINED_BY | FOLLOWING;
            }
            let root = d.root(this);
            let first = d.descendants(root).find(|n| *n == this || *n == other);
            if first == Some(other) { PRECEDING } else { FOLLOWING }
        }))
    }

    fn lookup_prefix(scope: &mut Scope<'_, '_>, this: NodeId, namespace: Option<String>) -> Result<Option<String>> {
        let Some(ns) = namespace.filter(|n| !n.is_empty()) else {
            return Ok(None);
        };
        Ok(read(scope, |d| locate_prefix(d, this, &ns)))
    }

    fn lookup_namespace_uri(scope: &mut Scope<'_, '_>, this: NodeId, prefix: Option<String>) -> Result<Option<String>> {
        let prefix = prefix.filter(|p| !p.is_empty());
        Ok(read(scope, |d| locate_namespace(d, this, prefix.as_deref())))
    }

    fn is_default_namespace(scope: &mut Scope<'_, '_>, this: NodeId, namespace: Option<String>) -> Result<bool> {
        let ns = namespace.filter(|n| !n.is_empty());
        Ok(read(scope, |d| locate_namespace(d, this, None)) == ns)
    }

    fn remove_child(scope: &mut Scope<'_, '_>, this: NodeId, child: NodeId) -> Result<NodeId> {
        if read(scope, |d| d.parent(child)) != Some(this) {
            return Err(Error::Dom(
                "NotFoundError",
                "The node to be removed is not a child of this node.".into(),
            ));
        }
        remove(scope, child);
        Ok(child)
    }
}
