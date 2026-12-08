//! html5ever, building into [`Dom`], and stopping at each `</script>`.
//!
//! [`DocumentParser::run`] parses until the input runs out or a script
//! element ends; then the page runs (or fetches) that script and calls
//! `run` again, which is how a script sees the document only as far as the
//! parser has got, as in a browser. `document.write` is not supported.

use std::borrow::Cow;
use std::cell::{Ref, RefCell};
use std::rc::Rc;

use html5ever::TokenizerResult;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{BufferQueue, Tokenizer, TokenizerOpts};
use html5ever::tree_builder::{
    ElementFlags, NodeOrText, QuirksMode, TreeBuilder, TreeBuilderOpts, TreeSink,
};
use html5ever::{Attribute, LocalName, QualName, local_name, ns};

use crate::dom::{Attr, Dom, NodeData, NodeId};

pub struct Sink {
    dom: Rc<RefCell<Dom>>,
    document: NodeId,
}

fn attrs(list: Vec<Attribute>) -> Vec<Attr> {
    list.into_iter()
        .map(|a| Attr {
            name: a.name,
            value: a.value.to_string(),
        })
        .collect()
}

impl TreeSink for Sink {
    type Handle = NodeId;
    type Output = NodeId;
    type ElemName<'a> = Ref<'a, QualName>;

    fn finish(self) -> NodeId {
        self.document
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> NodeId {
        self.document
    }

    fn elem_name<'a>(&'a self, target: &'a NodeId) -> Ref<'a, QualName> {
        Ref::map(self.dom.borrow(), |d| match &d.node(*target).data {
            NodeData::Element(e) => &e.name,
            _ => panic!("elem_name of a node that is not an element"),
        })
    }

    fn create_element(&self, name: QualName, list: Vec<Attribute>, flags: ElementFlags) -> NodeId {
        let mut dom = self.dom.borrow_mut();
        let is_script = name.ns == ns!(html) && name.local == local_name!("script");
        let el = dom.create_element(self.document, name, attrs(list));
        if flags.template {
            let contents = dom.create_fragment(self.document);
            dom.set_template_contents(el, contents);
        }
        if is_script && let Some(e) = dom.element_mut(el) {
            e.parser_inserted = true;
        }
        el
    }

    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.dom
            .borrow_mut()
            .create_comment(self.document, text.to_string())
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> NodeId {
        self.dom.borrow_mut().create_processing_instruction(
            self.document,
            target.to_string(),
            data.to_string(),
        )
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        let mut dom = self.dom.borrow_mut();
        match child {
            NodeOrText::AppendNode(n) => {
                dom.append(*parent, n);
            }
            NodeOrText::AppendText(t) => dom.append_text(*parent, &t),
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        let has_parent = self.dom.borrow().parent(*element).is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        let mut dom = self.dom.borrow_mut();
        let d = dom.create_doctype(
            self.document,
            name.to_string(),
            public_id.to_string(),
            system_id.to_string(),
        );
        dom.append(self.document, d);
    }

    fn mark_script_already_started(&self, node: &NodeId) {
        if let Some(e) = self.dom.borrow_mut().element_mut(*node) {
            e.script_started = true;
        }
    }

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        self.dom
            .borrow()
            .node(*target)
            .element()
            .and_then(|e| e.template_contents)
            .expect("template contents of a template element")
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        if let Some(d) = self.dom.borrow_mut().document_data_mut(self.document) {
            d.quirks = mode == QuirksMode::Quirks;
        }
    }

    fn append_before_sibling(&self, sibling: &NodeId, new_node: NodeOrText<NodeId>) {
        let mut dom = self.dom.borrow_mut();
        match new_node {
            NodeOrText::AppendNode(n) => {
                if let Some(parent) = dom.parent(*sibling) {
                    dom.insert_before(parent, n, Some(*sibling));
                }
            }
            NodeOrText::AppendText(t) => dom.insert_text_before(*sibling, &t),
        }
    }

    fn add_attrs_if_missing(&self, target: &NodeId, list: Vec<Attribute>) {
        let mut dom = self.dom.borrow_mut();
        let Some(e) = dom.element_mut(*target) else {
            return;
        };
        for a in attrs(list) {
            if !e.attrs.iter().any(|x| x.name == a.name) {
                e.attrs.push(a);
            }
        }
    }

    fn remove_from_parent(&self, target: &NodeId) {
        self.dom.borrow_mut().remove(*target);
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        let mut dom = self.dom.borrow_mut();
        let children: Vec<_> = dom.children(*node).collect();
        for c in children {
            dom.append(*new_parent, c);
        }
    }

    fn allow_declarative_shadow_roots(&self, _intended_parent: &NodeId) -> bool {
        false
    }
}

/// What [`DocumentParser::run`] stopped for.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// A `<script>` element ended; run it, then call `run` again.
    Script(NodeId),
    /// All input given so far is parsed; give more or `finish`.
    NeedInput,
    /// The document is complete.
    Done,
}

pub struct DocumentParser {
    tokenizer: Tokenizer<TreeBuilder<NodeId, Sink>>,
    input: BufferQueue,
    input_ended: bool,
    done: bool,
}

impl DocumentParser {
    pub fn new(dom: Rc<RefCell<Dom>>, document: NodeId) -> Self {
        let sink = Sink { dom, document };
        let tb = TreeBuilder::new(
            sink,
            TreeBuilderOpts {
                scripting_enabled: true,
                ..Default::default()
            },
        );
        Self {
            tokenizer: Tokenizer::new(tb, TokenizerOpts::default()),
            input: BufferQueue::default(),
            input_ended: false,
            done: false,
        }
    }

    pub fn push(&mut self, text: &str) {
        if !text.is_empty() {
            self.input.push_back(StrTendril::from_slice(text));
        }
    }

    /// No more input will come.
    pub fn end_input(&mut self) {
        self.input_ended = true;
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn run(&mut self) -> Step {
        if self.done {
            return Step::Done;
        }
        loop {
            match self.tokenizer.feed(&self.input) {
                TokenizerResult::Script(node) => return Step::Script(node),
                // The text arrives decoded already; a `<meta charset>`
                // changes nothing.
                TokenizerResult::EncodingIndicator(_) => continue,
                TokenizerResult::Done => break,
            }
        }
        if self.input_ended {
            self.tokenizer.end();
            self.done = true;
            Step::Done
        } else {
            Step::NeedInput
        }
    }
}

/// Parse `text` as the children of an element named `context`
/// (`innerHTML`, `insertAdjacentHTML`) into a new fragment owned by
/// `owner`. Scripts in it never run.
pub fn parse_fragment(
    dom: &Rc<RefCell<Dom>>,
    owner: NodeId,
    context: QualName,
    text: &str,
) -> NodeId {
    use html5ever::tendril::TendrilSink;
    // The tree builder puts its own root element into a document of its
    // own; the fragment takes that root's children.
    let scratch = dom.borrow_mut().create_document(None);
    let ctx = dom
        .borrow_mut()
        .create_element(scratch, context, Vec::new());
    let sink = Sink {
        dom: dom.clone(),
        document: scratch,
    };
    let opts = html5ever::ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: true,
            ..Default::default()
        },
        ..Default::default()
    };
    html5ever::driver::parse_fragment_for_element(sink, opts, ctx, true, None).one(text);
    let mut d = dom.borrow_mut();
    let frag = d.create_fragment(owner);
    if let Some(root) = d.document_element(scratch) {
        let children: Vec<_> = d.children(root).collect();
        for c in children {
            d.append(frag, c);
        }
    }
    let scripts: Vec<_> = d
        .descendants(frag)
        .filter(|n| d.node(*n).html_name() == Some("script"))
        .collect();
    for s in scripts {
        if let Some(e) = d.element_mut(s) {
            e.script_started = true;
            e.parser_inserted = false;
        }
    }
    frag
}

/// `node` as HTML (`outerHTML`), or only its children (`innerHTML`).
pub fn serialize(dom: &Dom, node: NodeId, include_node: bool) -> String {
    use html5ever::serialize::{SerializeOpts, TraversalScope};
    let mut out = Vec::new();
    let opts = SerializeOpts {
        traversal_scope: if include_node {
            TraversalScope::IncludeNode
        } else {
            // The element's name, so the text of `style`, `script` and
            // the other raw-text elements is written unescaped.
            TraversalScope::ChildrenOnly(dom.node(node).element().map(|e| e.name.clone()))
        },
        create_missing_parent: true,
        ..Default::default()
    };
    let _ = html5ever::serialize::serialize(&mut out, &Tree { dom, node }, opts);
    String::from_utf8(out).unwrap_or_default()
}

struct Tree<'a> {
    dom: &'a Dom,
    node: NodeId,
}

impl html5ever::serialize::Serialize for Tree<'_> {
    fn serialize<S: html5ever::serialize::Serializer>(
        &self,
        s: &mut S,
        scope: html5ever::serialize::TraversalScope,
    ) -> std::io::Result<()> {
        let start = match scope {
            html5ever::serialize::TraversalScope::IncludeNode => vec![Emit::Node(self.node)],
            html5ever::serialize::TraversalScope::ChildrenOnly(_) => children(self.dom, self.node),
        };
        write(self.dom, start, s)
    }
}

enum Emit {
    Node(NodeId),
    End(QualName),
}

/// A node's children to write, last first; a `<template>`'s are its
/// contents.
fn children(dom: &Dom, node: NodeId) -> Vec<Emit> {
    let parent = dom
        .node(node)
        .element()
        .and_then(|e| e.template_contents)
        .unwrap_or(node);
    let mut v: Vec<Emit> = dom.children(parent).map(Emit::Node).collect();
    v.reverse();
    v
}

/// Write the nodes on `stack`, with a stack of its own rather than
/// recursion: a tree script built deep cannot overflow this one.
/// HTML's serialized name of an element outside the HTML, SVG and
/// MathML namespaces: its qualified name (the serializer writes only the
/// local name).
fn serialized_element(name: &QualName) -> QualName {
    match (&name.ns, &name.prefix) {
        (ns, Some(prefix)) if *ns != ns!(html) && *ns != ns!(svg) && *ns != ns!(mathml) => {
            QualName::new(
                None,
                name.ns.clone(),
                LocalName::from(format!("{prefix}:{}", name.local)),
            )
        }
        _ => name.clone(),
    }
}

/// HTML's serialized name of an attribute: the serializer knows the XML,
/// XMLNS and XLink namespaces; any other is written as the qualified name
/// (it would write `unknown_namespace:`).
fn serialized_attribute(name: &QualName) -> QualName {
    if name.ns == ns!() || name.ns == ns!(xml) || name.ns == ns!(xmlns) || name.ns == ns!(xlink) {
        return name.clone();
    }
    let local = match &name.prefix {
        Some(prefix) => format!("{prefix}:{}", name.local),
        None => name.local.to_string(),
    };
    QualName::new(None, ns!(), LocalName::from(local))
}

fn write<S: html5ever::serialize::Serializer>(
    dom: &Dom,
    mut stack: Vec<Emit>,
    s: &mut S,
) -> std::io::Result<()> {
    while let Some(step) = stack.pop() {
        let node = match step {
            Emit::End(name) => {
                s.end_elem(name)?;
                continue;
            }
            Emit::Node(n) => n,
        };
        match &dom.node(node).data {
            NodeData::Element(e) => {
                let name = serialized_element(&e.name);
                let attrs: Vec<(QualName, &str)> = e
                    .attrs
                    .iter()
                    .map(|a| (serialized_attribute(&a.name), a.value.as_str()))
                    .collect();
                s.start_elem(name.clone(), attrs.iter().map(|(n, v)| (n, *v)))?;
                stack.push(Emit::End(name));
                stack.extend(children(dom, node));
            }
            NodeData::Text(t) => s.write_text(t)?,
            NodeData::Comment(t) => s.write_comment(t)?,
            NodeData::Doctype { name, .. } => s.write_doctype(name)?,
            NodeData::ProcessingInstruction { target, data } => {
                s.write_processing_instruction(target, data)?
            }
            NodeData::Document(_) | NodeData::Fragment => stack.extend(children(dom, node)),
        }
    }
    Ok(())
}

/// Parse a whole document without running scripts (tests, `about:blank`).
pub fn parse_inert(dom: &Rc<RefCell<Dom>>, document: NodeId, text: &str) {
    let mut p = DocumentParser::new(dom.clone(), document);
    p.push(text);
    p.end_input();
    while p.run() != Step::Done {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_tree_and_stops_at_each_script() {
        let dom = Rc::new(RefCell::new(Dom::new()));
        let doc = dom.borrow_mut().create_document(None);
        let mut p = DocumentParser::new(dom.clone(), doc);
        p.push("<!doctype html><title>t</title><script>one()</script><p id=x>hi<script src=a.js></script><b>after</b>");
        p.end_input();
        let Step::Script(first) = p.run() else {
            panic!("expected the first script")
        };
        assert_eq!(dom.borrow().child_text(first), "one()");
        // The paragraph after it is not parsed yet.
        assert!(dom.borrow().get_element_by_id(doc, "x").is_none());
        let Step::Script(second) = p.run() else {
            panic!("expected the second script")
        };
        assert_eq!(dom.borrow().attribute(second, "src"), Some("a.js"));
        assert!(dom.borrow().get_element_by_id(doc, "x").is_some());
        assert!(dom.borrow().find_html(doc, "b").is_none());
        assert_eq!(p.run(), Step::Done);
        let d = dom.borrow();
        let b = d.find_html(doc, "b").expect("the rest parsed");
        assert_eq!(d.text_content(b), "after");
        assert!(d.node(first).element().unwrap().parser_inserted);
        let html = d.document_element(doc).unwrap();
        assert_eq!(d.node(html).html_name(), Some("html"));
    }

    #[test]
    fn fragments_parse_in_context_and_serialize_back() {
        let dom = Rc::new(RefCell::new(Dom::new()));
        let doc = dom.borrow_mut().create_document(None);
        let div = QualName::new(None, ns!(html), local_name!("div"));
        let frag = parse_fragment(
            &dom,
            doc,
            div,
            "<b class=\"x\">a &amp; b</b><br><script>run()</script><svg><path d=M0></path></svg>",
        );
        let d = dom.borrow();
        assert_eq!(d.children(frag).count(), 4);
        let script = d.find_html(frag, "script").unwrap();
        assert!(d.node(script).element().unwrap().script_started);
        assert_eq!(
            serialize(&d, frag, false),
            "<b class=\"x\">a &amp; b</b><br><script>run()</script><svg><path d=\"M0\"></path></svg>"
        );
        let b = d.children(frag).next().unwrap();
        assert_eq!(d.node(b).owner, doc);
        assert_eq!(serialize(&d, b, true), "<b class=\"x\">a &amp; b</b>");
        // A table row parses as a row only in a table's context.
        drop(d);
        let tbody = QualName::new(None, ns!(html), local_name!("tbody"));
        let rows = parse_fragment(&dom, doc, tbody, "<tr><td>1</td></tr>");
        let d = dom.borrow();
        let tr = d.children(rows).next().unwrap();
        assert_eq!(d.node(tr).html_name(), Some("tr"));
    }

    #[test]
    fn templates_get_contents() {
        let dom = Rc::new(RefCell::new(Dom::new()));
        let doc = dom.borrow_mut().create_document(None);
        parse_inert(&dom, doc, "<template id=t><span>in</span></template>");
        let d = dom.borrow();
        let t = d.get_element_by_id(doc, "t").unwrap();
        let contents = d.node(t).element().unwrap().template_contents.unwrap();
        assert_eq!(d.text_content(contents), "in");
        assert_eq!(d.children(t).count(), 0);
    }
}
