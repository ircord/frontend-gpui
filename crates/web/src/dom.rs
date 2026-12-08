//! The document tree scripts change and the renderer draws.
//!
//! Nodes live in one arena per page, addressed by [`NodeId`], and every
//! document of the page (the top one and each frame's) is a tree in it.
//! Every change is also written to a log of [`Mutation`]s, which the
//! renderer takes (`Dom::take_mutations`) to keep its own layout tree in
//! step without walking the whole document.
//!
//! This layer keeps the tree consistent and nothing more: the checks the
//! DOM standard makes before an insertion (`HierarchyRequestError` and the
//! rest) belong to the bindings, and so do the insertion steps that run
//! scripts or create frames (`crate::page`).

pub use html5ever::{LocalName, Namespace, Prefix, QualName, local_name, ns};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr {
    pub name: QualName,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadyState {
    #[default]
    Loading,
    Interactive,
    Complete,
}

#[derive(Clone, Debug, Default)]
pub struct DocumentData {
    pub url: Option<url::Url>,
    pub ready_state: ReadyState,
    pub quirks: bool,
}

#[derive(Clone, Debug)]
pub struct ElementData {
    pub name: QualName,
    pub attrs: Vec<Attr>,
    /// A `<template>`'s contents.
    pub template_contents: Option<NodeId>,
    /// HTML's "already started" flag of a `<script>`: once set, the
    /// element never runs again.
    pub script_started: bool,
    /// The document parser made this `<script>`; the parser, not its
    /// insertion, runs it.
    pub parser_inserted: bool,
}

#[derive(Clone, Debug)]
pub enum NodeData {
    Document(DocumentData),
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
    Element(ElementData),
    Text(String),
    Comment(String),
    ProcessingInstruction {
        target: String,
        data: String,
    },
    Fragment,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub data: NodeData,
    /// The document this node belongs to (itself for a document).
    pub owner: NodeId,
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub prev_sibling: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
}

impl Node {
    pub fn element(&self) -> Option<&ElementData> {
        match &self.data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    /// An HTML element's local name, such as `div`.
    pub fn html_name(&self) -> Option<&str> {
        self.element()
            .filter(|e| e.name.ns == ns!(html))
            .map(|e| &*e.name.local)
    }
}

/// One change to the tree, in the order it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mutation {
    /// A detached node was made; read its data from the tree.
    Created(NodeId),
    Inserted {
        parent: NodeId,
        node: NodeId,
        before: Option<NodeId>,
    },
    Removed {
        parent: NodeId,
        node: NodeId,
    },
    /// An attribute was set (`Some`) or removed (`None`).
    Attribute {
        node: NodeId,
        name: QualName,
        value: Option<String>,
    },
    /// A text, comment or processing instruction's data changed.
    Data(NodeId),
}

/// A change as `MutationObserver` reports it, with what it replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    ChildList {
        target: NodeId,
        added: Vec<NodeId>,
        removed: Vec<NodeId>,
        previous: Option<NodeId>,
        next: Option<NodeId>,
    },
    Attribute {
        target: NodeId,
        name: QualName,
        old: Option<String>,
    },
    CharacterData {
        target: NodeId,
        old: String,
    },
}

#[derive(Default)]
pub struct Dom {
    nodes: Vec<Node>,
    mutations: Vec<Mutation>,
    /// Kept only while [`Dom::record`] is set: while some
    /// `MutationObserver` observes, which takes them
    /// ([`Dom::take_records`]).
    records: Vec<Record>,
    record: bool,
    /// Each template contents fragment's template (its "host").
    template_hosts: std::collections::HashMap<NodeId, NodeId>,
}

impl Dom {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0 as usize]
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn push(&mut self, owner: Option<NodeId>, data: NodeData) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            data,
            owner: owner.unwrap_or(id),
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
        });
        self.mutations.push(Mutation::Created(id));
        id
    }

    pub fn create_document(&mut self, url: Option<url::Url>) -> NodeId {
        self.push(
            None,
            NodeData::Document(DocumentData {
                url,
                ..Default::default()
            }),
        )
    }

    pub fn create_element(&mut self, owner: NodeId, name: QualName, attrs: Vec<Attr>) -> NodeId {
        self.push(
            Some(owner),
            NodeData::Element(ElementData {
                name,
                attrs,
                template_contents: None,
                script_started: false,
                parser_inserted: false,
            }),
        )
    }

    /// An element in the HTML namespace.
    pub fn create_html_element(&mut self, owner: NodeId, local: &str) -> NodeId {
        let name = QualName::new(None, ns!(html), LocalName::from(local));
        self.create_element(owner, name, Vec::new())
    }

    pub fn create_text(&mut self, owner: NodeId, text: impl Into<String>) -> NodeId {
        self.push(Some(owner), NodeData::Text(text.into()))
    }

    pub fn create_comment(&mut self, owner: NodeId, text: impl Into<String>) -> NodeId {
        self.push(Some(owner), NodeData::Comment(text.into()))
    }

    pub fn create_fragment(&mut self, owner: NodeId) -> NodeId {
        self.push(Some(owner), NodeData::Fragment)
    }

    pub fn create_doctype(
        &mut self,
        owner: NodeId,
        name: String,
        public_id: String,
        system_id: String,
    ) -> NodeId {
        self.push(
            Some(owner),
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            },
        )
    }

    pub fn create_processing_instruction(
        &mut self,
        owner: NodeId,
        target: String,
        data: String,
    ) -> NodeId {
        self.push(
            Some(owner),
            NodeData::ProcessingInstruction { target, data },
        )
    }

    pub fn document_data(&self, doc: NodeId) -> Option<&DocumentData> {
        match &self.node(doc).data {
            NodeData::Document(d) => Some(d),
            _ => None,
        }
    }

    pub fn document_data_mut(&mut self, doc: NodeId) -> Option<&mut DocumentData> {
        match &mut self.node_mut(doc).data {
            NodeData::Document(d) => Some(d),
            _ => None,
        }
    }

    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut ElementData> {
        match &mut self.node_mut(id).data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    /// Take the changes made since the last call.
    pub fn take_mutations(&mut self) -> Vec<Mutation> {
        std::mem::take(&mut self.mutations)
    }

    pub fn has_mutations(&self) -> bool {
        !self.mutations.is_empty()
    }

    /// Keep [`Record`]s from now on (`true`), or stop and drop them.
    pub fn record(&mut self, on: bool) {
        self.record = on;
        if !on {
            self.records.clear();
        }
    }

    pub fn has_records(&self) -> bool {
        !self.records.is_empty()
    }

    pub fn take_records(&mut self) -> Vec<Record> {
        std::mem::take(&mut self.records)
    }

    fn note(&mut self, r: impl FnOnce(&Self) -> Record) {
        if self.record {
            let r = r(self);
            self.records.push(r);
        }
    }

    // Tree reading.

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            dom: self,
            next: self.node(id).first_child,
        }
    }

    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.parent(id), move |&n| self.parent(n))
    }

    /// `id` and every node under it, in tree order.
    pub fn descendants(&self, id: NodeId) -> Descendants<'_> {
        Descendants {
            dom: self,
            root: id,
            next: Some(id),
        }
    }

    /// The root of the tree `id` is in.
    pub fn root(&self, id: NodeId) -> NodeId {
        self.ancestors(id).last().unwrap_or(id)
    }

    /// In a document (not a detached tree or a fragment).
    pub fn is_connected(&self, id: NodeId) -> bool {
        matches!(self.node(self.root(id)).data, NodeData::Document(_))
    }

    pub fn is_inclusive_ancestor(&self, ancestor: NodeId, id: NodeId) -> bool {
        ancestor == id || self.ancestors(id).any(|a| a == ancestor)
    }

    /// Give `template` its contents fragment.
    pub fn set_template_contents(&mut self, template: NodeId, contents: NodeId) {
        if let Some(e) = self.element_mut(template) {
            e.template_contents = Some(contents);
            self.template_hosts.insert(contents, template);
        }
    }

    /// The template whose contents `fragment` is.
    pub fn template_host(&self, fragment: NodeId) -> Option<NodeId> {
        self.template_hosts.get(&fragment).copied()
    }

    /// The DOM's "host-including inclusive ancestor": the walk up goes on
    /// from a template's contents to the template, so nothing can be put
    /// inside itself through a template.
    pub fn is_host_including_inclusive_ancestor(&self, ancestor: NodeId, id: NodeId) -> bool {
        let mut n = Some(id);
        while let Some(c) = n {
            if c == ancestor {
                return true;
            }
            n = self.node(c).parent.or_else(|| self.template_host(c));
        }
        false
    }

    pub fn document_element(&self, doc: NodeId) -> Option<NodeId> {
        self.children(doc)
            .find(|&c| matches!(self.node(c).data, NodeData::Element(_)))
    }

    /// The first HTML element named `local` under `root`, in tree order.
    pub fn find_html(&self, root: NodeId, local: &str) -> Option<NodeId> {
        self.descendants(root)
            .find(|&n| self.node(n).html_name() == Some(local))
    }

    pub fn get_element_by_id(&self, root: NodeId, id: &str) -> Option<NodeId> {
        if id.is_empty() {
            return None;
        }
        self.descendants(root)
            .find(|&n| self.attribute(n, "id") == Some(id))
    }

    /// The text of every text node under `id`, joined (`textContent`).
    pub fn text_content(&self, id: NodeId) -> String {
        match &self.node(id).data {
            NodeData::Text(t) | NodeData::Comment(t) => t.clone(),
            NodeData::ProcessingInstruction { data, .. } => data.clone(),
            _ => {
                let mut out = String::new();
                for n in self.descendants(id) {
                    if let NodeData::Text(t) = &self.node(n).data {
                        out.push_str(t);
                    }
                }
                out
            }
        }
    }

    /// The text of `id`'s child text nodes (a `<script>`'s source).
    pub fn child_text(&self, id: NodeId) -> String {
        let mut out = String::new();
        for c in self.children(id) {
            if let NodeData::Text(t) = &self.node(c).data {
                out.push_str(t);
            }
        }
        out
    }

    // Attributes, by name without a namespace.

    pub fn attribute(&self, id: NodeId, name: &str) -> Option<&str> {
        self.node(id).element().and_then(|e| {
            e.attrs
                .iter()
                .find(|a| a.name.ns == ns!() && &*a.name.local == name)
                .map(|a| a.value.as_str())
        })
    }

    pub fn has_attribute(&self, id: NodeId, name: &str) -> bool {
        self.attribute(id, name).is_some()
    }

    pub fn set_attribute(&mut self, id: NodeId, name: &str, value: &str) {
        let qual = QualName::new(None, ns!(), LocalName::from(name));
        if self.node(id).element().is_none() {
            return;
        }
        self.note(|d| Record::Attribute {
            target: id,
            name: qual.clone(),
            old: d.attribute(id, name).map(str::to_string),
        });
        let Some(e) = self.element_mut(id) else {
            return;
        };
        match e.attrs.iter_mut().find(|a| a.name == qual) {
            Some(a) => a.value = value.to_string(),
            None => e.attrs.push(Attr {
                name: qual.clone(),
                value: value.to_string(),
            }),
        }
        self.mutations.push(Mutation::Attribute {
            node: id,
            name: qual,
            value: Some(value.to_string()),
        });
    }

    pub fn remove_attribute(&mut self, id: NodeId, name: &str) {
        let qual = QualName::new(None, ns!(), LocalName::from(name));
        let Some(e) = self.element_mut(id) else {
            return;
        };
        let old = e
            .attrs
            .iter()
            .find(|a| a.name == qual)
            .map(|a| a.value.clone());
        e.attrs.retain(|a| a.name != qual);
        if let Some(old) = old {
            self.note(|_| Record::Attribute {
                target: id,
                name: qual.clone(),
                old: Some(old),
            });
            self.mutations.push(Mutation::Attribute {
                node: id,
                name: qual,
                value: None,
            });
        }
    }

    // Attributes by namespace and local name, as the DOM identifies them.

    pub fn attribute_ns(&self, id: NodeId, ns: &Namespace, local: &str) -> Option<&str> {
        self.node(id).element().and_then(|e| {
            e.attrs
                .iter()
                .find(|a| &a.name.ns == ns && &*a.name.local == local)
                .map(|a| a.value.as_str())
        })
    }

    /// Set the attribute with `name`'s namespace and local name, keeping
    /// its place (and prefix) if it is there.
    pub fn set_attribute_ns(&mut self, id: NodeId, name: QualName, value: &str) {
        if self.node(id).element().is_none() {
            return;
        }
        self.note(|d| Record::Attribute {
            target: id,
            name: name.clone(),
            old: d
                .attribute_ns(id, &name.ns, &name.local)
                .map(str::to_string),
        });
        let Some(e) = self.element_mut(id) else {
            return;
        };
        match e
            .attrs
            .iter_mut()
            .find(|a| a.name.ns == name.ns && a.name.local == name.local)
        {
            Some(a) => a.value = value.to_string(),
            None => e.attrs.push(Attr {
                name: name.clone(),
                value: value.to_string(),
            }),
        }
        self.mutations.push(Mutation::Attribute {
            node: id,
            name,
            value: Some(value.to_string()),
        });
    }

    /// Remove the attribute with this namespace and local name; true if
    /// there was one.
    pub fn remove_attribute_ns(&mut self, id: NodeId, ns: &Namespace, local: &str) -> bool {
        let Some(e) = self.element_mut(id) else {
            return false;
        };
        let Some(i) = e
            .attrs
            .iter()
            .position(|a| &a.name.ns == ns && &*a.name.local == local)
        else {
            return false;
        };
        let removed = e.attrs.remove(i);
        self.note(|_| Record::Attribute {
            target: id,
            name: removed.name.clone(),
            old: Some(removed.value.clone()),
        });
        self.mutations.push(Mutation::Attribute {
            node: id,
            name: removed.name,
            value: None,
        });
        true
    }

    /// Move `id` and everything under it (template contents too) to
    /// document `owner` (`adoptNode`); `id` must have no parent.
    pub fn adopt(&mut self, id: NodeId, owner: NodeId) {
        let mut todo = vec![id];
        while let Some(n) = todo.pop() {
            self.nodes[n.0 as usize].owner = owner;
            todo.extend(self.children(n));
            if let Some(t) = self.node(n).element().and_then(|e| e.template_contents) {
                todo.push(t);
            }
        }
    }

    /// A copy of `id` owned by `owner`, with its descendants if `deep`
    /// (`cloneNode`, `importNode`). A script's "already started" flag
    /// travels with it, as HTML's cloning steps say. The walk keeps its
    /// own stack: a tree script built deep cannot overflow this one.
    pub fn clone_node(&mut self, id: NodeId, owner: NodeId, deep: bool) -> NodeId {
        let (copy, child_owner) = self.clone_one(id, owner);
        if deep {
            let mut todo = vec![(id, copy)];
            while let Some((from, to)) = todo.pop() {
                let contents =
                    |d: &Self, n: NodeId| d.node(n).element().and_then(|e| e.template_contents);
                if let (Some(a), Some(b)) = (contents(self, from), contents(self, to)) {
                    todo.push((a, b));
                }
                let children: Vec<_> = self.children(from).collect();
                for c in children {
                    let (cc, _) = self.clone_one(c, child_owner);
                    self.append(to, cc);
                    todo.push((c, cc));
                }
            }
        }
        copy
    }

    /// One node's copy, with empty template contents if it is a template;
    /// and the document its descendants' copies belong to.
    fn clone_one(&mut self, id: NodeId, owner: NodeId) -> (NodeId, NodeId) {
        let data = match &self.node(id).data {
            NodeData::Element(e) => NodeData::Element(ElementData {
                name: e.name.clone(),
                attrs: e.attrs.clone(),
                template_contents: None,
                script_started: e.script_started,
                parser_inserted: false,
            }),
            NodeData::Document(d) => NodeData::Document(DocumentData {
                url: d.url.clone(),
                ready_state: ReadyState::Complete,
                quirks: d.quirks,
            }),
            other => other.clone(),
        };
        let is_document = matches!(data, NodeData::Document(_));
        let copy = self.push((!is_document).then_some(owner), data);
        let child_owner = if is_document { copy } else { owner };
        if self
            .node(id)
            .element()
            .and_then(|e| e.template_contents)
            .is_some()
        {
            let contents = self.create_fragment(child_owner);
            self.set_template_contents(copy, contents);
        }
        (copy, child_owner)
    }

    /// Set a text, comment or processing instruction's data.
    pub fn set_data(&mut self, id: NodeId, value: &str) {
        self.note_data(id);
        match &mut self.node_mut(id).data {
            NodeData::Text(t) | NodeData::Comment(t) => *t = value.to_string(),
            NodeData::ProcessingInstruction { data, .. } => *data = value.to_string(),
            _ => return,
        }
        self.mutations.push(Mutation::Data(id));
    }

    /// Replace every child of `id` with one text node (`textContent = …`).
    pub fn set_text_content(&mut self, id: NodeId, value: &str) {
        match self.node(id).data {
            NodeData::Text(_) | NodeData::Comment(_) | NodeData::ProcessingInstruction { .. } => {
                self.set_data(id, value)
            }
            NodeData::Element(_) | NodeData::Fragment => {
                // "Replace all": one record for every child removed and
                // the text added, not one per step.
                let recording = std::mem::replace(&mut self.record, false);
                let children: Vec<_> = self.children(id).collect();
                for c in &children {
                    self.remove(*c);
                }
                let mut added = Vec::new();
                if !value.is_empty() {
                    let owner = self.node(id).owner;
                    let t = self.create_text(owner, value);
                    self.append(id, t);
                    added.push(t);
                }
                self.record = recording;
                if !children.is_empty() || !added.is_empty() {
                    self.note(|_| Record::ChildList {
                        target: id,
                        added,
                        removed: children,
                        previous: None,
                        next: None,
                    });
                }
            }
            _ => {}
        }
    }

    /// Note the data of a text, comment or processing instruction before
    /// it changes.
    fn note_data(&mut self, id: NodeId) {
        let old = match &self.node(id).data {
            NodeData::Text(t) | NodeData::Comment(t) => t.clone(),
            NodeData::ProcessingInstruction { data, .. } => data.clone(),
            _ => return,
        };
        self.note(|_| Record::CharacterData { target: id, old });
    }

    // Tree changes.

    /// Take `id` out of its parent, if it has one.
    pub fn remove(&mut self, id: NodeId) {
        let Some(parent) = self.node(id).parent else {
            return;
        };
        let (prev, next) = {
            let n = self.node(id);
            (n.prev_sibling, n.next_sibling)
        };
        self.note(|_| Record::ChildList {
            target: parent,
            added: Vec::new(),
            removed: vec![id],
            previous: prev,
            next,
        });
        match prev {
            Some(p) => self.node_mut(p).next_sibling = next,
            None => self.node_mut(parent).first_child = next,
        }
        match next {
            Some(n) => self.node_mut(n).prev_sibling = prev,
            None => self.node_mut(parent).last_child = prev,
        }
        let n = self.node_mut(id);
        n.parent = None;
        n.prev_sibling = None;
        n.next_sibling = None;
        self.mutations.push(Mutation::Removed { parent, node: id });
    }

    /// Insert `node` into `parent` before `before` (at the end for `None`),
    /// taking it from where it was. A fragment's children are inserted in
    /// its place. Returns the nodes inserted.
    pub fn insert_before(
        &mut self,
        parent: NodeId,
        node: NodeId,
        before: Option<NodeId>,
    ) -> Vec<NodeId> {
        let nodes: Vec<NodeId> = if matches!(self.node(node).data, NodeData::Fragment) {
            self.children(node).collect()
        } else {
            vec![node]
        };
        for &n in &nodes {
            self.remove(n);
            self.link(parent, n, before);
        }
        nodes
    }

    pub fn append(&mut self, parent: NodeId, node: NodeId) -> Vec<NodeId> {
        self.insert_before(parent, node, None)
    }

    fn link(&mut self, parent: NodeId, node: NodeId, before: Option<NodeId>) {
        let before = before.filter(|b| self.node(*b).parent == Some(parent));
        let prev = match before {
            Some(b) => self.node(b).prev_sibling,
            None => self.node(parent).last_child,
        };
        self.note(|_| Record::ChildList {
            target: parent,
            added: vec![node],
            removed: Vec::new(),
            previous: prev,
            next: before,
        });
        {
            let n = self.node_mut(node);
            n.parent = Some(parent);
            n.prev_sibling = prev;
            n.next_sibling = before;
        }
        match prev {
            Some(p) => self.node_mut(p).next_sibling = Some(node),
            None => self.node_mut(parent).first_child = Some(node),
        }
        match before {
            Some(b) => self.node_mut(b).prev_sibling = Some(node),
            None => self.node_mut(parent).last_child = Some(node),
        }
        let owner = self.node(parent).owner;
        if self.node(node).owner != owner {
            let moved: Vec<_> = self.descendants(node).collect();
            for m in moved {
                self.node_mut(m).owner = owner;
            }
        }
        self.mutations.push(Mutation::Inserted {
            parent,
            node,
            before,
        });
    }

    /// Append text to `parent`, joining it to a text node that ends it (the
    /// parser's way of adding text).
    pub fn append_text(&mut self, parent: NodeId, text: &str) {
        if let Some(last) = self.node(parent).last_child
            && matches!(self.node(last).data, NodeData::Text(_))
        {
            self.note_data(last);
            if let NodeData::Text(t) = &mut self.node_mut(last).data {
                t.push_str(text);
            }
            self.mutations.push(Mutation::Data(last));
            return;
        }
        let owner = self.node(parent).owner;
        let t = self.create_text(owner, text);
        self.append(parent, t);
    }

    /// Insert text before `sibling`, joining it to a text node right
    /// before it.
    pub fn insert_text_before(&mut self, sibling: NodeId, text: &str) {
        let Some(parent) = self.parent(sibling) else {
            return;
        };
        if let Some(prev) = self.node(sibling).prev_sibling
            && matches!(self.node(prev).data, NodeData::Text(_))
        {
            self.note_data(prev);
            if let NodeData::Text(t) = &mut self.node_mut(prev).data {
                t.push_str(text);
            }
            self.mutations.push(Mutation::Data(prev));
            return;
        }
        let owner = self.node(parent).owner;
        let t = self.create_text(owner, text);
        self.insert_before(parent, t, Some(sibling));
    }
}

pub struct Children<'a> {
    dom: &'a Dom,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let cur = self.next?;
        self.next = self.dom.node(cur).next_sibling;
        Some(cur)
    }
}

pub struct Descendants<'a> {
    dom: &'a Dom,
    root: NodeId,
    next: Option<NodeId>,
}

impl Iterator for Descendants<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let cur = self.next?;
        let node = self.dom.node(cur);
        self.next = if let Some(c) = node.first_child {
            Some(c)
        } else {
            let mut at = cur;
            loop {
                if at == self.root {
                    break None;
                }
                let n = self.dom.node(at);
                if let Some(s) = n.next_sibling {
                    break Some(s);
                }
                match n.parent {
                    Some(p) => at = p,
                    None => break None,
                }
            }
        };
        Some(cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> (Dom, NodeId, NodeId, NodeId) {
        let mut dom = Dom::new();
        let doc = dom.create_document(None);
        let html = dom.create_html_element(doc, "html");
        dom.append(doc, html);
        let body = dom.create_html_element(doc, "body");
        dom.append(html, body);
        (dom, doc, html, body)
    }

    #[test]
    fn insert_move_and_remove_keep_links_consistent() {
        let (mut dom, doc, _html, body) = tree();
        let a = dom.create_html_element(doc, "a");
        let b = dom.create_html_element(doc, "b");
        let c = dom.create_html_element(doc, "c");
        dom.append(body, a);
        dom.append(body, c);
        dom.insert_before(body, b, Some(c));
        assert_eq!(dom.children(body).collect::<Vec<_>>(), vec![a, b, c]);
        // Moving a node takes it from its old place.
        dom.append(body, a);
        assert_eq!(dom.children(body).collect::<Vec<_>>(), vec![b, c, a]);
        dom.remove(c);
        assert_eq!(dom.children(body).collect::<Vec<_>>(), vec![b, a]);
        assert_eq!(dom.node(b).next_sibling, Some(a));
        assert_eq!(dom.node(a).prev_sibling, Some(b));
        assert!(!dom.is_connected(c));
        assert!(dom.is_connected(a));
    }

    #[test]
    fn fragments_insert_their_children() {
        let (mut dom, doc, _html, body) = tree();
        let frag = dom.create_fragment(doc);
        let x = dom.create_text(doc, "x");
        let y = dom.create_text(doc, "y");
        dom.append(frag, x);
        dom.append(frag, y);
        let inserted = dom.append(body, frag);
        assert_eq!(inserted, vec![x, y]);
        assert_eq!(dom.children(frag).count(), 0);
        assert_eq!(dom.text_content(body), "xy");
    }

    #[test]
    fn adoption_moves_the_whole_subtree() {
        let (mut dom, doc, _html, body) = tree();
        let other = dom.create_document(None);
        let div = dom.create_html_element(other, "div");
        let t = dom.create_text(other, "t");
        dom.append(div, t);
        dom.append(body, div);
        assert_eq!(dom.node(div).owner, doc);
        assert_eq!(dom.node(t).owner, doc);
    }

    #[test]
    fn descendants_attributes_and_mutations() {
        let (mut dom, doc, html, body) = tree();
        dom.take_mutations();
        let span = dom.create_html_element(doc, "span");
        dom.set_attribute(span, "id", "s");
        dom.append(body, span);
        assert_eq!(dom.get_element_by_id(doc, "s"), Some(span));
        assert_eq!(
            dom.descendants(html).collect::<Vec<_>>(),
            vec![html, body, span]
        );
        dom.remove_attribute(span, "id");
        assert_eq!(dom.attribute(span, "id"), None);
        let log = dom.take_mutations();
        assert_eq!(log.first(), Some(&Mutation::Created(span)));
        assert!(log.contains(&Mutation::Inserted {
            parent: body,
            node: span,
            before: None
        }));
        assert!(matches!(
            log.last(),
            Some(Mutation::Attribute { value: None, .. })
        ));
    }

    #[test]
    fn clones_copy_attributes_and_optionally_children() {
        let (mut dom, doc, _html, body) = tree();
        let div = dom.create_html_element(doc, "div");
        dom.set_attribute(div, "id", "d");
        let t = dom.create_text(doc, "x");
        dom.append(div, t);
        dom.append(body, div);
        let shallow = dom.clone_node(div, doc, false);
        assert_eq!(dom.attribute(shallow, "id"), Some("d"));
        assert_eq!(dom.children(shallow).count(), 0);
        assert_eq!(dom.parent(shallow), None);
        let deep = dom.clone_node(div, doc, true);
        assert_eq!(dom.text_content(deep), "x");
        assert_ne!(dom.children(deep).next(), Some(t));
    }

    #[test]
    fn namespaced_attributes() {
        let (mut dom, doc, _html, body) = tree();
        let xlink = Namespace::from("http://www.w3.org/1999/xlink");
        let name = QualName::new(
            Some(Prefix::from("xlink")),
            xlink.clone(),
            LocalName::from("href"),
        );
        dom.set_attribute_ns(body, name, "#a");
        assert_eq!(dom.attribute_ns(body, &xlink, "href"), Some("#a"));
        assert_eq!(dom.attribute(body, "href"), None);
        assert!(dom.remove_attribute_ns(body, &xlink, "href"));
        assert!(!dom.remove_attribute_ns(body, &xlink, "href"));
        let _ = doc;
    }

    #[test]
    fn text_content_replaces_children() {
        let (mut dom, _doc, _html, body) = tree();
        dom.append_text(body, "a");
        dom.append_text(body, "b");
        assert_eq!(dom.children(body).count(), 1);
        dom.set_text_content(body, "new");
        assert_eq!(dom.text_content(body), "new");
        assert_eq!(dom.children(body).count(), 1);
    }
}
