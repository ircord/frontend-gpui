//! The engine's renderer: `ircord-web-render`'s page (Stylo, Blitz, Taffy,
//! Parley, `vello_cpu`), kept in step with the core's document.
//!
//! The core's document is the truth; this keeps a copy of the top
//! document's tree in a Blitz document and a map between the two kinds of
//! node ID. The mutation log only says *where* something changed: each
//! update reads the current state of the changed places from the core's
//! tree (a parent's children, a node's attribute, a text's data), so the
//! order changes come in and nodes made and dropped between two updates do
//! not matter. A subtree inserted into the copied tree is copied whole as
//! it is now; one that leaves it is freed. Frame documents are not copied:
//! the player's frames are `about:blank` helpers that draw nothing.
//!
//! Every `<video>` is attached as a media cut-out (`Page::attach_media`),
//! so its picture can be put under the page's.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use ircord_web_render as wr;
use url::Url;

use super::{MediaLayer, Picture, Rect, Renderer, Resource, ResourceRequest, Viewport};
use crate::dom::{Dom, Mutation, NodeData, NodeId, QualName, ns};
use crate::protocol::Cursor;

pub struct BlitzRenderer {
    page: wr::Page,
    viewport: Viewport,
    /// The core's top document the copy is of.
    document: Option<NodeId>,
    to_blitz: HashMap<NodeId, wr::NodeId>,
    from_blitz: HashMap<wr::NodeId, NodeId>,
    /// The page's animation clock starts with the renderer.
    start: Instant,
    /// The serial of the last picture handed out.
    painted: u64,
    /// Something to update that no mutation shows.
    pending: bool,
    /// Each video's natural size, kept for when it is copied (a player can
    /// know it before the first frame copies the element) and copied again.
    media_sizes: HashMap<NodeId, (u32, u32)>,
}

impl Default for BlitzRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl BlitzRenderer {
    pub fn new() -> Self {
        let viewport = Viewport::default();
        Self {
            page: wr::Page::new(config(&viewport, "about:blank")),
            viewport,
            document: None,
            to_blitz: HashMap::new(),
            from_blitz: HashMap::new(),
            start: Instant::now(),
            painted: 0,
            pending: true,
            media_sizes: HashMap::new(),
        }
    }

    /// The Blitz page, for what the trait does not cover yet (the CSSOM,
    /// client rects, `offset*`, `matchMedia`, ResizeObserver entries).
    pub fn page(&self) -> &wr::Page {
        &self.page
    }

    pub fn page_mut(&mut self) -> &mut wr::Page {
        &mut self.page
    }

    /// The Blitz node standing for a node of the core's document.
    pub fn blitz_node(&self, node: NodeId) -> Option<wr::NodeId> {
        self.to_blitz.get(&node).copied()
    }

    /// Start the copy over for a new top document.
    fn reset(&mut self, dom: &Dom, document: NodeId) {
        let url = dom
            .document_data(document)
            .and_then(|d| d.url.as_ref())
            .map_or_else(|| "about:blank".to_owned(), Url::to_string);
        self.page = wr::Page::new(config(&self.viewport, &url));
        // The new page counts its pictures from 1 again.
        self.painted = 0;
        self.to_blitz.clear();
        self.from_blitz.clear();
        self.document = Some(document);
        let root = self.page.root();
        self.to_blitz.insert(document, root);
        self.from_blitz.insert(root, document);
        self.reconcile(dom, document);
    }

    /// Make `node` and its subtree exist in the copy, as they are now.
    /// `None` for nodes the copy leaves out (doctypes, processing
    /// instructions, fragments, documents).
    fn ensure(&mut self, dom: &Dom, node: NodeId) -> Option<wr::NodeId> {
        if let Some(b) = self.to_blitz.get(&node) {
            return Some(*b);
        }
        let b = match &dom.node(node).data {
            NodeData::Element(e) => {
                let b = self.page.create_element(&e.name.ns, &e.name.local);
                for a in &e.attrs {
                    self.page
                        .set_qualified_attribute(b, a.name.clone(), Some(&a.value));
                }
                if e.name.ns == ns!(html) && &*e.name.local == "video" {
                    self.page.attach_media(b);
                    if let Some(&(w, h)) = self.media_sizes.get(&node) {
                        self.page.set_media_size(b, w, h);
                    }
                }
                b
            }
            NodeData::Text(t) => self.page.create_text(t),
            NodeData::Comment(t) => self.page.create_comment(t),
            _ => return None,
        };
        self.to_blitz.insert(node, b);
        self.from_blitz.insert(b, node);
        let children: Vec<NodeId> = dom.children(node).collect();
        for c in children {
            if let Some(bc) = self.ensure(dom, c) {
                self.page.append_child(b, bc);
            }
        }
        Some(b)
    }

    /// Make the copy of `parent`'s children what they are now. Returns the
    /// copied nodes taken out, which may have gone elsewhere.
    fn reconcile(&mut self, dom: &Dom, parent: NodeId) -> Vec<wr::NodeId> {
        let Some(&bp) = self.to_blitz.get(&parent) else {
            return Vec::new();
        };
        let children: Vec<NodeId> = dom.children(parent).collect();
        let wanted: Vec<wr::NodeId> = children
            .into_iter()
            .filter_map(|c| self.ensure(dom, c))
            .collect();
        let current = self.page.children(bp);
        if current == wanted {
            return Vec::new();
        }
        let keep: HashSet<wr::NodeId> = wanted.iter().copied().collect();
        let mut out = Vec::new();
        let mut now = Vec::with_capacity(current.len());
        for c in current {
            if keep.contains(&c) {
                now.push(c);
            } else {
                self.page.remove(c);
                out.push(c);
            }
        }
        // Move only what is out of place: Blitz restyles every subtree it
        // moves.
        for (i, &b) in wanted.iter().enumerate() {
            if now.get(i) == Some(&b) {
                continue;
            }
            self.page.insert_before(bp, b, now.get(i).copied());
            now.retain(|&c| c != b);
            now.insert(i, b);
        }
        out
    }

    /// Free a node taken out of the copy and not put back, with its subtree.
    fn forget(&mut self, b: wr::NodeId) {
        let mut stack = vec![b];
        while let Some(n) = stack.pop() {
            stack.extend(self.page.children(n));
            if let Some(core) = self.from_blitz.remove(&n) {
                self.to_blitz.remove(&core);
            }
        }
        self.page.drop_node(b);
    }

    fn core_node(&self, mut b: wr::NodeId) -> Option<NodeId> {
        // A hit can land on a box Blitz made itself (anonymous blocks, text
        // runs): the nearest copied ancestor is the answer.
        loop {
            if let Some(n) = self.from_blitz.get(&b) {
                return Some(*n);
            }
            b = self.page.parent(b)?;
        }
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

fn config(viewport: &Viewport, url: &str) -> wr::PageConfig {
    let scale = viewport.scale.max(0.1);
    wr::PageConfig {
        url: url.to_owned(),
        width: ((viewport.width as f32 / scale).round() as u32).max(1),
        height: ((viewport.height as f32 / scale).round() as u32).max(1),
        scale,
        ..wr::PageConfig::default()
    }
}

fn rect(r: wr::Rect) -> Rect {
    Rect {
        x: r.x as f32,
        y: r.y as f32,
        width: r.width as f32,
        height: r.height as f32,
    }
}

impl Renderer for BlitzRenderer {
    fn set_viewport(&mut self, viewport: Viewport) {
        if viewport == self.viewport {
            return;
        }
        self.viewport = viewport;
        let c = config(&viewport, "about:blank");
        self.page.set_viewport(c.width, c.height, c.scale);
        self.pending = true;
    }

    fn update(&mut self, dom: &Dom, document: NodeId, mutations: &[Mutation]) {
        if self.document != Some(document) {
            self.reset(dom, document);
        } else {
            let mut parents = Vec::new();
            let mut seen = HashSet::new();
            let mut attributes: HashMap<NodeId, HashSet<QualName>> = HashMap::new();
            let mut data = HashSet::new();
            for m in mutations {
                match m {
                    Mutation::Inserted { parent, .. } | Mutation::Removed { parent, .. } => {
                        if seen.insert(*parent) {
                            parents.push(*parent);
                        }
                    }
                    Mutation::Attribute { node, name, .. } => {
                        attributes.entry(*node).or_default().insert(name.clone());
                    }
                    Mutation::Data(node) => {
                        data.insert(*node);
                    }
                    Mutation::Created(_) => {}
                }
            }
            // Attributes and text first, for the nodes already copied: a
            // node copied below reads its state as it is now.
            for (node, names) in attributes {
                let Some(&b) = self.to_blitz.get(&node) else {
                    continue;
                };
                for name in names {
                    let value = dom.node(node).element().and_then(|e| {
                        e.attrs
                            .iter()
                            .find(|a| a.name == name)
                            .map(|a| a.value.clone())
                    });
                    self.page.set_qualified_attribute(b, name, value.as_deref());
                }
            }
            for node in data {
                let Some(&b) = self.to_blitz.get(&node) else {
                    continue;
                };
                match &dom.node(node).data {
                    NodeData::Text(t) | NodeData::Comment(t) => self.page.set_text(b, t),
                    _ => {}
                }
            }
            let mut out = Vec::new();
            for parent in parents {
                out.extend(self.reconcile(dom, parent));
            }
            for b in out {
                if self.from_blitz.contains_key(&b) && self.page.parent(b).is_none() {
                    self.forget(b);
                }
            }
        }
        self.page.update(self.now());
        self.pending = false;
    }

    fn paint(&mut self, _dom: &Dom) -> Option<Picture> {
        self.page.paint()?;
        let p = self.page.picture();
        if p.serial == self.painted || p.bgra.is_empty() {
            return None;
        }
        self.painted = p.serial;
        Some(Picture {
            width: p.width,
            height: p.height,
            bgra: p.bgra.clone(),
        })
    }

    fn hit_test(&self, _dom: &Dom, x: f32, y: f32) -> Option<NodeId> {
        let b = self.page.element_from_point(x, y)?;
        self.core_node(b)
    }

    fn border_box(&self, _dom: &Dom, node: NodeId) -> Option<Rect> {
        let b = self.to_blitz.get(&node)?;
        self.page.bounding_client_rect(*b).map(rect)
    }

    fn needs_frame(&self) -> bool {
        self.pending || self.page.needs_frame()
    }

    fn take_resource_requests(&mut self) -> Vec<ResourceRequest> {
        self.page
            .take_resource_requests()
            .into_iter()
            .filter_map(|r| {
                match Url::parse(&r.url) {
                    Ok(url) if r.method.eq_ignore_ascii_case("GET") => {
                        Some(ResourceRequest { id: r.id.0, url })
                    }
                    _ => {
                        // Answered at once, so the page does not wait for it.
                        self.page
                            .finish_resource(r.id, Err(format!("not fetched: {}", r.url)));
                        None
                    }
                }
            })
            .collect()
    }

    fn finish_resource(&mut self, id: u64, result: Result<Resource, String>) {
        let result = result.map(|r| wr::ResourceResponse {
            url: r.url.to_string(),
            content_type: r.content_type,
            body: r.body,
        });
        self.page.finish_resource(wr::ResourceId(id), result);
    }

    fn set_pointer(&mut self, at: Option<(f32, f32)>) {
        self.page.set_pointer(at);
    }

    fn cursor_at(&self, x: f32, y: f32) -> Cursor {
        let Some(b) = self.page.element_from_point(x, y) else {
            return Cursor::Default;
        };
        match self.page.computed_style(b, "cursor").trim() {
            "pointer" => Cursor::Pointer,
            "text" | "vertical-text" => Cursor::Text,
            _ => Cursor::Default,
        }
    }

    fn set_media_size(&mut self, node: NodeId, width: u32, height: u32) {
        self.media_sizes.insert(node, (width, height));
        if let Some(b) = self.to_blitz.get(&node) {
            self.page.set_media_size(*b, width, height);
        }
    }

    fn media_layers(&self) -> Vec<MediaLayer> {
        self.page
            .media_layers()
            .into_iter()
            .filter_map(|l| {
                let node = *self.from_blitz.get(&l.node)?;
                let background = parse_color(&self.page.computed_style(l.node, "background-color"))
                    .filter(|c| c[3] != 0)
                    .unwrap_or([0, 0, 0, 255]);
                Some(MediaLayer {
                    node,
                    rect: rect(l.rect),
                    visible: rect(l.visible),
                    background,
                    fit: fit(&self.page.computed_style(l.node, "object-fit")),
                })
            })
            .collect()
    }
}

/// `object-fit`. `none` and `scale-down` are taken as `contain`, which
/// they equal whenever the picture is larger than the box (the player is
/// asked for pictures no larger than the box).
fn fit(value: &str) -> ircord_web_media::Fit {
    match value.trim() {
        "cover" => ircord_web_media::Fit::Cover,
        "fill" => ircord_web_media::Fit::Fill,
        _ => ircord_web_media::Fit::Contain,
    }
}

/// A colour as Stylo's computed style serializes it, to premultiplied
/// BGRA: `rgb(r, g, b)`, `rgba(r, g, b, a)`, and `color(srgb r g b / a)`
/// (components 0 to 1). Other colour spaces (`oklch(…)`,
/// `color(display-p3 …)`) are not converted: `None`, and the letterbox is
/// black.
fn parse_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim();
    let (inner, unit) = if let Some(i) = s.strip_prefix("color(srgb ") {
        (i, 255.0)
    } else {
        let i = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb("))?;
        (i, 1.0)
    };
    let parts: Vec<f32> = inner
        .strip_suffix(')')?
        .split([',', ' ', '/'])
        .filter(|p| !p.is_empty())
        .map(|p| p.trim().parse::<f32>().ok())
        .collect::<Option<_>>()?;
    let (r, g, b) = (
        *parts.first()? * unit,
        *parts.get(1)? * unit,
        *parts.get(2)? * unit,
    );
    let a = parts.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0);
    let pm = |c: f32| (c.clamp(0.0, 255.0) * a).round() as u8;
    Some([pm(b), pm(g), pm(r), (a * 255.0).round() as u8])
}

#[cfg(test)]
mod tests {
    use super::parse_color;

    #[test]
    fn colours_from_computed_style() {
        assert_eq!(parse_color("rgb(255, 0, 0)"), Some([0, 0, 255, 255]));
        assert_eq!(parse_color("rgba(0, 0, 0, 0)"), Some([0, 0, 0, 0]));
        assert_eq!(
            parse_color("rgba(255, 255, 255, 0.5)"),
            Some([128, 128, 128, 128])
        );
        assert_eq!(parse_color("transparent"), None);
        assert_eq!(
            parse_color("color(srgb 1 0 0 / 0.5)"),
            Some([0, 0, 128, 128])
        );
        assert_eq!(parse_color("oklch(0.5 0.2 30)"), None);
    }
}
