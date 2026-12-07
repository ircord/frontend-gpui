//! Inline `<svg>` styled by the page's CSS.
//!
//! Blitz draws an inline `<svg>` by serializing its subtree and handing it to
//! usvg, which sees only the attributes: a `fill` set by a stylesheet rule
//! (YouTube colours every icon that way) is lost and the icon comes out
//! black. After each restyle this writes each element's computed paint
//! properties into the serialization as a `style` attribute and swaps the
//! parsed result in. Elements CSS hides are left out.
//!
//! An inherited property is written only where it differs from the parent's,
//! so values still reach a `<use>` clone by inheritance from the `<use>`
//! (YouTube's icon outlines are drawn that way).

use std::collections::HashMap;
use std::sync::Arc;

use blitz_dom::node::{ImageData, SpecialElementData, SvgImageData};
use blitz_dom::{BaseDocument, NodeData, NodeId, local_name, ns};

/// The inherited properties that change how usvg paints, copied from the
/// computed style.
const INHERITED_PAINT: &[&str] = &[
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "visibility",
];

/// The properties that are not inherited, with their initial values. The
/// root's `opacity` is left out: Blitz applies it to the box.
const OWN_PAINT: &[(&str, &str)] = &[
    ("opacity", "1"),
    ("stop-color", "rgb(0, 0, 0)"),
    ("stop-opacity", "1"),
];

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

#[derive(Default)]
pub(crate) struct StyledSvg {
    /// For each inline `<svg>`: the source last parsed, and the tree set.
    done: HashMap<NodeId, (String, Arc<usvg::Tree>)>,
    /// For each element inside one: its root and what it draws, in the
    /// root's border box (CSS pixels).
    bounds: HashMap<NodeId, (NodeId, kurbo::Rect)>,
}

impl StyledSvg {
    /// Re-serializes every inline `<svg>` with its computed paint and
    /// replaces Blitz's tree where the result differs.
    pub(crate) fn apply(&mut self, doc: &mut BaseDocument) {
        let roots = svg_roots(doc);
        self.done.retain(|id, _| roots.contains(id));
        self.bounds.clear();
        for root in roots {
            let mut ids = Vec::new();
            let source = styled_source(doc, root, &mut ids);
            let current = current_tree(doc, root);
            if let (Some((done_source, done_tree)), Some(current)) =
                (self.done.get(&root), &current)
                && *done_source == source
                && Arc::ptr_eq(done_tree, current)
            {
                self.measure(doc, root, &ids);
                continue;
            }
            let options = usvg::Options::default();
            let Ok(svg) = SvgImageData::from_data(source.as_bytes(), &options) else {
                continue;
            };
            let tree = Arc::clone(&svg.tree);
            if let Some(element) = doc.get_node_mut(root).and_then(|n| n.element_data_mut()) {
                element.special_data = SpecialElementData::Image(Box::new(ImageData::Svg(svg)));
                self.done.insert(root, (source, tree));
            }
            self.measure(doc, root, &ids);
        }
    }

    /// The root and drawn bounds of an element inside an inline `<svg>`.
    pub(crate) fn bounds(&self, node: NodeId) -> Option<(NodeId, kurbo::Rect)> {
        self.bounds.get(&node).copied()
    }

    fn measure(&mut self, doc: &BaseDocument, root: NodeId, ids: &[(NodeId, String)]) {
        let Some(node) = doc.get_node(root) else {
            return;
        };
        let Some(ImageData::Svg(svg)) = node.element_data().and_then(|e| e.image_data()) else {
            return;
        };
        let layout = node.unrounded_layout();
        let content_x = (layout.border.left + layout.padding.left) as f64;
        let content_y = (layout.border.top + layout.padding.top) as f64;
        let width = layout.size.width
            - layout.border.left
            - layout.border.right
            - layout.padding.left
            - layout.padding.right;
        let height = layout.size.height
            - layout.border.top
            - layout.border.bottom
            - layout.padding.top
            - layout.padding.bottom;
        let t = svg.viewport_transform(width, height);
        let to_box = kurbo::Affine::new([
            t.sx as f64,
            t.ky as f64,
            t.kx as f64,
            t.sy as f64,
            t.tx as f64 + content_x,
            t.ty as f64 + content_y,
        ]);
        for (id, svg_id) in ids {
            let Some(bounds) = svg
                .tree
                .node_by_id(svg_id)
                .and_then(|n| n.abs_bounding_box())
            else {
                continue;
            };
            let rect = kurbo::Rect::new(
                bounds.left() as f64,
                bounds.top() as f64,
                bounds.right() as f64,
                bounds.bottom() as f64,
            );
            self.bounds
                .insert(*id, (root, to_box.transform_rect_bbox(rect)));
        }
    }
}

fn current_tree(doc: &BaseDocument, root: NodeId) -> Option<Arc<usvg::Tree>> {
    match doc.get_node(root)?.element_data()?.image_data()? {
        ImageData::Svg(svg) => Some(Arc::clone(&svg.tree)),
        _ => None,
    }
}

/// Outermost `<svg>` elements in the document that are laid out.
fn svg_roots(doc: &BaseDocument) -> Vec<NodeId> {
    let mut roots = Vec::new();
    let mut stack = vec![doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if let Some(element) = node.element_data()
            && element.name.ns == ns!(svg)
            && element.name.local == local_name!("svg")
        {
            if node.primary_styles().is_some() {
                roots.push(id);
            }
            continue;
        }
        stack.extend(node.children.iter().rev().copied());
    }
    roots
}

/// The `<svg>` subtree as SVG source with computed paint. `ids` gets the
/// usvg id of every element under the root, to find what each one draws.
fn styled_source(doc: &BaseDocument, root: NodeId, ids: &mut Vec<(NodeId, String)>) -> String {
    let mut out = String::new();
    write_element(doc, root, None, &mut out, ids);
    out
}

/// Writes `id` and its subtree. `parent` is the enclosing SVG element, or
/// `None` for the root.
fn write_element(
    doc: &BaseDocument,
    id: NodeId,
    parent: Option<NodeId>,
    out: &mut String,
    ids: &mut Vec<(NodeId, String)>,
) {
    let is_root = parent.is_none();
    let Some(node) = doc.get_node(id) else {
        return;
    };
    match &node.data {
        NodeData::Text(text) => escape(&text.content, false, out),
        NodeData::Element(element) => {
            if element.name.ns != ns!(svg) {
                return;
            }
            let styles = node.primary_styles();
            let hidden = match &styles {
                Some(_) => !is_root && doc.resolved_style_value(id, "display") == "none",
                None => true,
            };
            if !is_root && hidden && !is_resource(&element.name.local) {
                // Not rendered: display: none, or inside it.
                return;
            }
            let tag = &*element.name.local;
            out.push('<');
            out.push_str(tag);
            if is_root {
                out.push_str(" xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"");
                out.push_str(XLINK_NS);
                out.push('"');
            }
            if !is_root {
                let svg_id = match element.attr(local_name!("id")) {
                    Some(own) if !own.is_empty() => own.to_owned(),
                    _ => format!("ircord-node-{}", id.as_u64()),
                };
                out.push_str(" id=\"");
                escape(&svg_id, true, out);
                out.push('"');
                ids.push((id, svg_id));
            }
            let mut style = String::new();
            for attr in element.attrs() {
                let name = &*attr.name.local;
                if is_root && (name == "transform" || name == "style") {
                    // The box itself is placed and transformed by CSS.
                    continue;
                }
                if name == "style" || name == "class" || (!is_root && name == "id") {
                    continue;
                }
                out.push(' ');
                if &*attr.name.ns == XLINK_NS {
                    out.push_str("xlink:");
                } else if !attr.name.ns.is_empty() {
                    continue;
                }
                out.push_str(name);
                out.push_str("=\"");
                escape(&attr.value, true, out);
                out.push('"');
            }
            if styles.is_some() {
                let mut write = |property: &str, value: &str| {
                    style.push_str(property);
                    style.push(':');
                    style.push_str(value);
                    style.push(';');
                };
                for property in INHERITED_PAINT {
                    let value = doc.resolved_style_value(id, property);
                    let inherited = parent.map(|p| doc.resolved_style_value(p, property));
                    if !value.is_empty() && inherited.as_deref() != Some(value.as_str()) {
                        write(property, &value);
                    }
                }
                for (property, initial) in OWN_PAINT {
                    if is_root && *property == "opacity" {
                        continue;
                    }
                    let value = doc.resolved_style_value(id, property);
                    if !value.is_empty() && value != *initial {
                        write(property, &value);
                    }
                }
                if !is_root {
                    let transform = doc.resolved_style_value(id, "transform");
                    if !transform.is_empty() && transform != "none" {
                        style.push_str("transform:");
                        style.push_str(&transform);
                        style.push(';');
                    }
                }
            }
            if !style.is_empty() {
                out.push_str(" style=\"");
                escape(&style, true, out);
                out.push('"');
            }
            out.push('>');
            for &child in &node.children {
                write_element(doc, child, Some(id), out, ids);
            }
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
        }
        _ => {}
    }
}

/// Elements that are never rendered themselves but are used by others; the
/// style traversal may leave them unstyled.
fn is_resource(tag: &str) -> bool {
    matches!(
        tag,
        "defs"
            | "clipPath"
            | "mask"
            | "linearGradient"
            | "radialGradient"
            | "stop"
            | "pattern"
            | "symbol"
            | "filter"
            | "marker"
    ) || tag.starts_with("fe")
}

fn escape(text: &str, attribute: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}
