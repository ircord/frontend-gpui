//! One document: its DOM, style, layout and picture.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{
    Attribute, BaseDocument, CssRuleInfo, CssomError, DocumentConfig, LocalName, Namespace, NodeId,
    QualName, ScrollBehavior, UserAgentStylesheet, ns,
};
use blitz_html::{DocumentHtmlParser, HtmlProvider};
use blitz_traits::events::DomEventData;
use blitz_traits::shell::{ColorScheme, Viewport};
use html5ever::ParseOpts;
use html5ever::tendril::TendrilSink;
use html5ever::tree_builder::{QuirksMode, TreeBuilderOpts};

use crate::geometry::{ClientBox, OffsetBox, Rect, ResizeEntry, ScrollBox};
use crate::media::{MediaHole, MediaLayer, NaturalSize};
use crate::picture::{Damage, Picture, damage, rgba_to_bgra};
use crate::resources::{ResourceId, ResourceQueue, ResourceRequest, ResourceResponse};
use crate::svg::StyledSvg;
use crate::{clamp, media_query};

/// Defaults every browser's user-agent stylesheet has and Blitz's lacks.
/// Buttons size their border box in Chrome and Firefox alike; the player's
/// 48px buttons with 12px padding depend on it.
const ENGINE_UA_CSS: &str = "button, select, input[type=button i], input[type=submit i], \
                             input[type=reset i], input[type=color i] { box-sizing: border-box }";

/// What the line-clamp rules were built from: the stylesheet generation and
/// a hash of each counted sheet's text.
type ClampSources = (u64, Vec<(NodeId, u64)>);

/// How a page starts.
#[derive(Clone, Debug)]
pub struct PageConfig {
    /// The document's URL: relative URLs resolve against it.
    pub url: String,
    /// The viewport, in CSS pixels.
    pub width: u32,
    pub height: u32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
    pub color_scheme: ColorScheme,
}

impl Default for PageConfig {
    fn default() -> Self {
        PageConfig {
            url: "about:blank".to_owned(),
            width: 640,
            height: 360,
            scale: 1.0,
            color_scheme: ColorScheme::Light,
        }
    }
}

/// A document, laid out and painted. See the crate documentation for how
/// an engine drives it.
pub struct Page {
    doc: BaseDocument,
    resources: Arc<ResourceQueue>,
    config: PageConfig,
    renderer: Option<VelloCpuImageRenderer>,
    picture: Picture,
    scratch: Vec<u8>,
    /// Something changed since the last paint.
    dirty: bool,
    /// Something changed since the last update.
    stale: bool,
    styled_svg: StyledSvg,
    media: HashMap<NodeId, NaturalSize>,
    /// Text of stylesheets fetched for the page, by URL, for line clamps.
    fetched_css: HashMap<String, String>,
    clamp_sheet: Option<(String, UserAgentStylesheet)>,
    /// What the clamp rules were last built from: the stylesheet generation,
    /// the fetched sheets, and a hash of each `<style>` element's text.
    clamp_sources: Option<ClampSources>,
    resize_entries: Vec<ResizeEntry>,
}

impl Page {
    pub fn new(config: PageConfig) -> Self {
        let resources = Arc::new(ResourceQueue::default());
        let doc = BaseDocument::new(DocumentConfig {
            viewport: Some(viewport(&config)),
            base_url: Some(config.url.clone()),
            net_provider: Some(resources.clone()),
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            ua_stylesheets: vec![
                UserAgentStylesheet::default_sheet(),
                UserAgentStylesheet::parse(ENGINE_UA_CSS),
            ],
            ..Default::default()
        });
        Page {
            doc,
            resources,
            config,
            renderer: None,
            picture: Picture::default(),
            scratch: Vec::new(),
            dirty: true,
            stale: true,
            styled_svg: StyledSvg::default(),
            media: HashMap::new(),
            fetched_css: HashMap::new(),
            clamp_sheet: None,
            clamp_sources: None,
            resize_entries: Vec::new(),
        }
    }

    /// A page with `html` parsed into it.
    pub fn from_html(config: PageConfig, html: &str) -> Self {
        let mut page = Page::new(config);
        page.load_html(html);
        page
    }

    /// Replaces the document's content with `html`, parsed as a browser with
    /// scripting on would (so `<noscript>` content stays text). Script
    /// elements are kept but never run here.
    pub fn load_html(&mut self, html: &str) {
        let root = self.doc.root_node().id;
        let mut mutator = self.doc.mutate();
        mutator.remove_and_drop_all_children(root);
        let sink = DocumentHtmlParser::new(&mut mutator);
        let opts = ParseOpts {
            tree_builder: TreeBuilderOpts {
                scripting_enabled: true,
                drop_doctype: true,
                quirks_mode: QuirksMode::NoQuirks,
                ..Default::default()
            },
            ..Default::default()
        };
        html5ever::parse_document(sink, opts)
            .from_utf8()
            .read_from(&mut html.as_bytes())
            .ok();
        drop(mutator);
        self.changed();
    }

    /// The Blitz document, for anything this API does not cover. Call
    /// [`Page::invalidate`] after changing it.
    pub fn document_mut(&mut self) -> &mut BaseDocument {
        &mut self.doc
    }

    pub fn document(&self) -> &BaseDocument {
        &self.doc
    }

    /// Marks the page as needing a new update and paint.
    pub fn invalidate(&mut self) {
        self.changed();
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.stale = true;
    }

    // ---- The tree

    /// The document node.
    pub fn root(&self) -> NodeId {
        self.doc.root_node().id
    }

    pub fn create_element(&mut self, namespace: &str, local: &str) -> NodeId {
        let name = QualName::new(None, Namespace::from(namespace), LocalName::from(local));
        self.doc.mutate().create_element(name, Vec::new())
    }

    /// An element in the HTML namespace.
    pub fn create_html_element(&mut self, local: &str) -> NodeId {
        self.create_element("http://www.w3.org/1999/xhtml", local)
    }

    pub fn create_text(&mut self, text: &str) -> NodeId {
        self.doc.mutate().create_text_node(text)
    }

    pub fn create_comment(&mut self, text: &str) -> NodeId {
        self.doc.mutate().create_comment_node(text)
    }

    /// Moves `child` to the end of `parent`'s children.
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.doc.mutate().append_children(parent, &[child]);
        self.changed();
    }

    /// Moves `child` before `reference` among `parent`'s children, or to the
    /// end when there is no reference.
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, reference: Option<NodeId>) {
        match reference {
            Some(reference) => self.doc.mutate().insert_nodes_before(reference, &[child]),
            None => self.doc.mutate().append_children(parent, &[child]),
        }
        self.changed();
    }

    /// Takes `node` out of the tree; it can be inserted again.
    pub fn remove(&mut self, node: NodeId) {
        self.doc.mutate().remove_node(node);
        self.changed();
    }

    /// Takes `node` out of the tree and frees it and its descendants.
    pub fn drop_node(&mut self, node: NodeId) {
        self.doc.mutate().remove_and_drop_node(node);
        self.changed();
    }

    pub fn clone_node(&mut self, node: NodeId) -> NodeId {
        self.doc.mutate().deep_clone_node(node)
    }

    pub fn set_attribute(&mut self, node: NodeId, name: &str, value: &str) {
        let name = QualName::new(None, ns!(), LocalName::from(name));
        self.doc.mutate().set_attribute(node, name, value);
        self.changed();
    }

    pub fn remove_attribute(&mut self, node: NodeId, name: &str) {
        let name = QualName::new(None, ns!(), LocalName::from(name));
        self.doc.mutate().clear_attribute(node, name);
        self.changed();
    }

    /// Sets (`Some`) or removes (`None`) an attribute by its full name, as
    /// the engine core's `Mutation::Attribute` carries it, so a namespaced
    /// one (`xlink:href` on an SVG `<use>`) stays in its namespace.
    pub fn set_qualified_attribute(&mut self, node: NodeId, name: QualName, value: Option<&str>) {
        match value {
            Some(value) => self.doc.mutate().set_attribute(node, name, value),
            None => self.doc.mutate().clear_attribute(node, name),
        }
        self.changed();
    }

    pub fn attribute(&self, node: NodeId, name: &str) -> Option<String> {
        let node = self.doc.get_node(node)?;
        node.attr(LocalName::from(name)).map(str::to_owned)
    }

    /// The attributes in order, as (name, value).
    pub fn attributes(&self, node: NodeId) -> Vec<(String, String)> {
        let Some(attrs) = self.doc.get_node(node).and_then(|n| n.attrs()) else {
            return Vec::new();
        };
        attrs
            .iter()
            .map(|Attribute { name, value }| (name.local.to_string(), value.to_string()))
            .collect()
    }

    /// Sets the data of a text or comment node.
    pub fn set_text(&mut self, node: NodeId, text: &str) {
        self.doc.mutate().set_node_text(node, text);
        self.changed();
    }

    /// `textContent = text` on an element: its children become one text node.
    pub fn set_text_content(&mut self, node: NodeId, text: &str) {
        let mut mutator = self.doc.mutate();
        mutator.remove_and_drop_all_children(node);
        if !text.is_empty() {
            let text = mutator.create_text_node(text);
            mutator.append_children(node, &[text]);
        }
        drop(mutator);
        self.changed();
    }

    pub fn set_inner_html(&mut self, node: NodeId, html: &str) {
        self.doc.mutate().set_inner_html(node, html);
        self.changed();
    }

    pub fn text_content(&self, node: NodeId) -> String {
        self.doc
            .get_node(node)
            .map(|n| n.text_content())
            .unwrap_or_default()
    }

    pub fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.doc.get_node(node)?.parent
    }

    pub fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.doc
            .get_node(node)
            .map(|n| n.children.to_vec())
            .unwrap_or_default()
    }

    /// The element's local name, `None` for other nodes.
    pub fn local_name(&self, node: NodeId) -> Option<String> {
        Some(
            self.doc
                .get_node(node)?
                .element_data()?
                .name
                .local
                .to_string(),
        )
    }

    pub fn query_selector(&self, selector: &str) -> Option<NodeId> {
        self.doc.query_selector(selector).ok().flatten()
    }

    pub fn query_selector_all(&self, selector: &str) -> Vec<NodeId> {
        self.doc
            .query_selector_all(selector)
            .map(|nodes| nodes.to_vec())
            .unwrap_or_default()
    }

    /// Elements in document order, under and including `node`.
    pub fn elements_in_order(&self, node: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![node];
        while let Some(id) = stack.pop() {
            let Some(n) = self.doc.get_node(id) else {
                continue;
            };
            if n.element_data().is_some() {
                out.push(id);
            }
            stack.extend(n.children.iter().rev().copied());
        }
        out
    }

    // ---- Resources

    /// Resources the page asked for since the last call. Answer each with
    /// [`Page::finish_resource`].
    pub fn take_resource_requests(&mut self) -> Vec<ResourceRequest> {
        self.resources.take_requests()
    }

    /// Requests not yet answered. While a stylesheet in the `<head>` is
    /// among them, [`Page::update`] lays nothing out (as browsers block
    /// rendering on it).
    pub fn waiting_resources(&self) -> usize {
        self.resources.waiting()
    }

    /// Answers a request with the bytes fetched, or with an error.
    pub fn finish_resource(&mut self, id: ResourceId, result: Result<ResourceResponse, String>) {
        if let Ok(response) = &result {
            let is_css = response
                .content_type
                .as_deref()
                .map(|t| t.trim_start().starts_with("text/css"))
                .unwrap_or_else(|| self.resources.url(id).is_some_and(|u| looks_like_css(&u)));
            if is_css && let Ok(text) = std::str::from_utf8(&response.body) {
                let url = self
                    .resources
                    .url(id)
                    .unwrap_or_else(|| response.url.clone());
                self.fetched_css.insert(url, text.to_owned());
            }
        }
        if self.resources.finish(id, result) {
            self.changed();
        }
    }

    // ---- Frames

    pub fn config(&self) -> &PageConfig {
        &self.config
    }

    /// Resizes the viewport (CSS pixels) and sets the device scale.
    pub fn set_viewport(&mut self, width: u32, height: u32, scale: f32) {
        self.config.width = width;
        self.config.height = height;
        self.config.scale = scale;
        self.doc.set_viewport(viewport(&self.config));
        self.changed();
    }

    /// `prefers-color-scheme`.
    pub fn set_color_scheme(&mut self, scheme: ColorScheme) {
        self.config.color_scheme = scheme;
        self.doc.set_viewport(viewport(&self.config));
        self.changed();
    }

    /// Whether an update and paint would change anything: the page changed,
    /// or a transition or animation is running.
    pub fn needs_frame(&self) -> bool {
        self.stale || self.dirty || self.doc.is_animating()
    }

    /// Restyles and lays out the page at `now`, in seconds on the page's
    /// animation clock. Geometry, computed style and resize entries are
    /// current afterwards.
    pub fn update(&mut self, now: f64) {
        if self.stale {
            self.refresh_clamps();
        }
        if !self.stale && !self.doc.is_animating() {
            return;
        }
        self.doc.resolve(now);
        // Blitz attaches a fetched stylesheet while resolving, so its clamps
        // are known only now.
        if self.refresh_clamps() {
            self.doc.resolve(now);
        }
        // Videos dropped with an ancestor or a new document.
        let doc = &self.doc;
        self.media.retain(|id, _| doc.get_node(*id).is_some());
        self.styled_svg.apply(&mut self.doc);
        self.collect_events();
        self.stale = false;
        self.dirty = true;
    }

    fn collect_events(&mut self) {
        let mut kept = Vec::new();
        while let Some(event) = self.doc.pop_pending_event() {
            match event.data {
                DomEventData::Resize(size) => self.resize_entries.push(ResizeEntry {
                    node: event.target,
                    border_box_width: size.border_box_width as f64,
                    border_box_height: size.border_box_height as f64,
                    content_box_width: size.content_box_width as f64,
                    content_box_height: size.content_box_height as f64,
                }),
                _ => kept.push(event),
            }
        }
        for event in kept {
            self.doc.queue_event(event);
        }
    }

    /// Paints the page if it changed since the last paint. Returns the
    /// rectangles that differ from the previous picture (the whole picture
    /// the first time), or `None` when nothing was painted.
    pub fn paint(&mut self) -> Option<Vec<Damage>> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        let scale = self.config.scale as f64;
        let width = ((self.config.width as f64 * scale).round() as u32).max(1);
        let height = ((self.config.height as f64 * scale).round() as u32).max(1);
        let renderer = match &mut self.renderer {
            Some(renderer) if self.picture.width == width && self.picture.height == height => {
                renderer
            }
            slot => {
                self.picture.bgra.clear();
                slot.insert(VelloCpuImageRenderer::new(width, height))
            }
        };
        renderer.reset();
        let doc = &mut self.doc;
        renderer.render_to_vec(
            |scene| blitz_paint::paint_scene(scene, doc, scale, width, height, 0, 0),
            &mut self.scratch,
        );
        rgba_to_bgra(&mut self.scratch);
        let changed = damage(&self.picture.bgra, &self.scratch, width, height);
        if changed.is_empty() {
            return Some(changed);
        }
        std::mem::swap(&mut self.picture.bgra, &mut self.scratch);
        self.picture.width = width;
        self.picture.height = height;
        self.picture.serial += 1;
        Some(changed)
    }

    /// The last painted picture.
    pub fn picture(&self) -> &Picture {
        &self.picture
    }

    // ---- Style

    /// `getComputedStyle(node).getPropertyValue(property)`, with used values
    /// for layout-dependent properties.
    pub fn computed_style(&self, node: NodeId, property: &str) -> String {
        self.doc.resolved_style_value(node, property)
    }

    /// The property names `getComputedStyle` lists.
    pub fn computed_style_names() -> &'static [&'static str] {
        blitz_dom::resolved_style_property_names()
    }

    /// `CSS.supports(property, value)`.
    pub fn css_supports(&self, property: &str, value: &str) -> bool {
        self.doc.css_declaration_is_valid(property, value)
    }

    /// `CSS.supports(condition)`.
    pub fn css_supports_condition(&self, condition: &str) -> bool {
        self.doc.css_supports_condition(condition)
    }

    /// `matchMedia(query).matches`, against the current viewport and colour
    /// scheme.
    pub fn match_media(&mut self, query: &str) -> bool {
        media_query::matches(&mut self.doc, query)
    }

    // ---- CSSOM

    /// The nodes (`<style>`, `<link>`) that own a stylesheet, in document
    /// order: `document.styleSheets`.
    pub fn style_sheets(&self) -> Vec<NodeId> {
        let owners: HashSet<NodeId> = self.doc.stylesheet_owner_nodes().collect();
        self.elements_in_order(self.root())
            .into_iter()
            .filter(|id| owners.contains(id))
            .collect()
    }

    /// Changes whenever the set of stylesheets changes.
    pub fn style_sheet_generation(&self) -> u64 {
        self.doc.stylesheet_generation()
    }

    /// A rule list is named by its sheet's owner and a path of indexes:
    /// `[]` is the sheet's `cssRules`, `[3]` the rules inside rule 3.
    pub fn rule_count(&self, owner: NodeId, path: &[usize]) -> Option<usize> {
        self.doc.stylesheet_rule_count(owner, path)
    }

    /// The rule at `path` (the last index picks the rule).
    pub fn rule(&self, owner: NodeId, path: &[usize]) -> Option<CssRuleInfo> {
        self.doc.stylesheet_rule_info(owner, path)
    }

    pub fn insert_rule(
        &mut self,
        owner: NodeId,
        path: &[usize],
        rule: &str,
        index: usize,
    ) -> Result<usize, CssomError> {
        let result = self.doc.stylesheet_insert_rule(owner, path, rule, index);
        self.changed();
        result
    }

    pub fn delete_rule(
        &mut self,
        owner: NodeId,
        path: &[usize],
        index: usize,
    ) -> Result<(), CssomError> {
        let result = self.doc.stylesheet_delete_rule(owner, path, index);
        self.changed();
        result
    }

    /// `rule.style.getPropertyValue(property)` and whether it is important.
    pub fn rule_property(
        &self,
        owner: NodeId,
        path: &[usize],
        property: &str,
    ) -> Option<(String, bool)> {
        self.doc
            .stylesheet_rule_style_get_property(owner, path, property)
    }

    pub fn set_rule_property(
        &mut self,
        owner: NodeId,
        path: &[usize],
        property: &str,
        value: &str,
        important: bool,
    ) -> Result<(), CssomError> {
        let result = self
            .doc
            .stylesheet_rule_style_set_property(owner, path, property, value, important);
        self.changed();
        result
    }

    /// `sheet.disabled = disabled`.
    pub fn set_sheet_disabled(&mut self, owner: NodeId, disabled: bool) {
        self.doc.set_stylesheet_disabled(owner, disabled);
        self.changed();
    }

    // ---- Geometry, current after `update`

    /// `getBoundingClientRect()`: the border box through every CSS transform
    /// on the way up, relative to the viewport. Elements inside an inline
    /// `<svg>` get the bounds of what they draw.
    pub fn bounding_client_rect(&self, node: NodeId) -> Option<Rect> {
        self.doc.get_node(node)?;
        let rects = self.client_rects(node);
        Some(rects.into_iter().reduce(union).unwrap_or_default())
    }

    /// `getClientRects()`: one rect per line box for inline elements.
    pub fn client_rects(&self, node: NodeId) -> Vec<Rect> {
        if let Some((root, bounds)) = self.styled_svg.bounds(node) {
            let Some(to_viewport) = self.box_to_viewport(root) else {
                return Vec::new();
            };
            return vec![to_rect(to_viewport.transform_rect_bbox(bounds))];
        }
        if !self.is_rendered(node) {
            return Vec::new();
        }
        let Some(n) = self.doc.get_node(node) else {
            return Vec::new();
        };
        if let Some(fragments) = self.doc.inline_fragment_rects(node) {
            // Blitz places line fragments without transforms; move them into
            // the inline root's box and map that box instead.
            let fragments: Vec<_> = fragments.collect();
            let (Some(root), true) = (n.inline_root_ancestor(), !fragments.is_empty()) else {
                return Vec::new();
            };
            let (Some(untransformed), Some(to_viewport)) = (
                self.doc.get_client_bounding_rect(root.id),
                self.box_to_viewport(root.id),
            ) else {
                return Vec::new();
            };
            return fragments
                .into_iter()
                .map(|f| {
                    let local = kurbo::Rect::new(
                        f.x - untransformed.x,
                        f.y - untransformed.y,
                        f.x - untransformed.x + f.width,
                        f.y - untransformed.y + f.height,
                    );
                    to_rect(to_viewport.transform_rect_bbox(local))
                })
                .collect();
        }
        let size = n.unrounded_layout().size;
        let Some(to_viewport) = self.box_to_viewport(node) else {
            return Vec::new();
        };
        let local = kurbo::Rect::new(0.0, 0.0, size.width as f64, size.height as f64);
        vec![to_rect(to_viewport.transform_rect_bbox(local))]
    }

    /// Maps a point in `node`'s border box (CSS pixels) to the viewport:
    /// each box's own transform, its place in its containing block, and the
    /// containing block's scroll, up to the root.
    fn box_to_viewport(&self, node: NodeId) -> Option<kurbo::Affine> {
        let scale = self.config.scale.max(0.1) as f64;
        let mut matrix = kurbo::Affine::IDENTITY;
        let mut current = node;
        loop {
            let n = self.doc.get_node(current)?;
            if (n.is_element() || n.is_anonymous())
                && let Some(t) = n.transform().as_deref()
            {
                // Blitz keeps transforms with device-pixel translations.
                let [a, b, c, d, e, f] = t.as_coeffs();
                matrix = kurbo::Affine::new([a, b, c, d, e / scale, f / scale]) * matrix;
            }
            let location = n.unrounded_layout().location;
            matrix = kurbo::Affine::translate((location.x as f64, location.y as f64)) * matrix;
            match n.containing_block() {
                Some(block) => {
                    let scroll = *self.doc.get_node(block)?.scroll_offset();
                    matrix = kurbo::Affine::translate((-scroll.x, -scroll.y)) * matrix;
                    current = block;
                }
                None => break,
            }
        }
        let (x, y) = self.viewport_scroll();
        Some(kurbo::Affine::translate((-x, -y)) * matrix)
    }

    /// `offsetLeft`/`Top`/`Width`/`Height`/`Parent`. `None` (all zero in
    /// script) for elements that are not rendered.
    pub fn offset(&self, node: NodeId) -> Option<OffsetBox> {
        if !self.is_rendered(node) {
            return None;
        }
        let rect = self.doc.offset_rect(node)?;
        let parent = self.doc.get_node(node)?.offset_parent().map(|p| p.id);
        Some(OffsetBox {
            left: rect.x,
            top: rect.y,
            width: rect.width,
            height: rect.height,
            parent,
        })
    }

    /// `clientLeft`/`Top`/`Width`/`Height`.
    pub fn client_box(&self, node: NodeId) -> ClientBox {
        let Some(n) = self.doc.get_node(node).filter(|_| self.is_rendered(node)) else {
            return ClientBox::default();
        };
        let layout = n.final_layout();
        ClientBox {
            left: layout.border.left as f64,
            top: layout.border.top as f64,
            width: n.client_width() as f64,
            height: n.client_height() as f64,
        }
    }

    /// `scrollLeft`/`Top`/`Width`/`Height`.
    pub fn scroll_box(&self, node: NodeId) -> ScrollBox {
        let Some(n) = self.doc.get_node(node).filter(|_| self.is_rendered(node)) else {
            return ScrollBox::default();
        };
        let offset = n.scroll_offset();
        ScrollBox {
            left: offset.x,
            top: offset.y,
            width: n.scroll_width() as f64,
            height: n.scroll_height() as f64,
        }
    }

    /// `scrollTo(x, y)` on an element, clamped to what it can scroll.
    pub fn scroll_to(&mut self, node: NodeId, x: f64, y: f64) {
        self.doc.scroll_to(node, x, y, ScrollBehavior::Instant);
        self.changed();
    }

    /// The viewport's scroll position.
    pub fn viewport_scroll(&self) -> (f64, f64) {
        let p = self.doc.viewport_scroll();
        (p.x, p.y)
    }

    pub fn set_viewport_scroll(&mut self, x: f64, y: f64) {
        self.doc.set_viewport_scroll(blitz_dom::Point { x, y });
        self.changed();
    }

    /// `document.elementFromPoint(x, y)`, viewport CSS pixels.
    pub fn element_from_point(&self, x: f32, y: f32) -> Option<NodeId> {
        self.doc.element_from_point(x, y)
    }

    /// `document.elementsFromPoint(x, y)`, topmost first.
    pub fn elements_from_point(&self, x: f32, y: f32) -> Vec<NodeId> {
        self.doc.elements_from_point(x, y)
    }

    /// Starts a ResizeObserver observation; each call needs one
    /// [`Page::unobserve_resize`].
    pub fn observe_resize(&mut self, node: NodeId) {
        self.doc.observe_resize(node);
        self.stale = true;
    }

    pub fn unobserve_resize(&mut self, node: NodeId) {
        self.doc.unobserve_resize(node);
    }

    /// Size changes of observed elements seen by updates since the last
    /// call, oldest first.
    pub fn take_resize_entries(&mut self) -> Vec<ResizeEntry> {
        std::mem::take(&mut self.resize_entries)
    }

    /// Whether the node generates a box: it is in the document, and it is
    /// neither `display: none` nor inside such an element (whose descendants
    /// Stylo leaves unstyled).
    fn is_rendered(&self, node: NodeId) -> bool {
        let Some(n) = self.doc.get_node(node) else {
            return false;
        };
        if !n.flags.is_in_document() {
            return false;
        }
        if !n.is_element() {
            return true;
        }
        n.primary_styles()
            .is_some_and(|style| !style.get_box().display.is_none())
    }

    // ---- Interaction state, for :hover, :focus and :active

    /// The pointer moved to (x, y), or left the page.
    pub fn set_pointer(&mut self, at: Option<(f32, f32)>) {
        let changed = match at {
            Some((x, y)) => self.doc.set_hover_to(x, y),
            None => self.doc.clear_hover(),
        };
        if changed {
            self.changed();
        }
    }

    pub fn focus(&mut self, node: NodeId) {
        if self.doc.set_focus_to(node) {
            self.changed();
        }
    }

    pub fn blur(&mut self) {
        self.doc.clear_focus();
        self.changed();
    }

    // ---- Media

    /// Makes `node` (a `<video>`) a cut-out the video's picture shows through.
    pub fn attach_media(&mut self, node: NodeId) {
        let size = NaturalSize::default();
        self.media.insert(node, size.clone());
        self.doc
            .mutate()
            .set_custom_widget(node, Box::new(MediaHole { size }));
        self.changed();
    }

    pub fn detach_media(&mut self, node: NodeId) {
        if self.media.remove(&node).is_some() {
            self.doc.mutate().remove_custom_widget(node);
            self.changed();
        }
    }

    /// The video's natural size, which sizes the element as CSS asks.
    pub fn set_media_size(&mut self, node: NodeId, width: u32, height: u32) {
        if let Some(size) = self.media.get(&node) {
            *size.lock().unwrap_or_else(|e| e.into_inner()) = Some((width as f32, height as f32));
            if let Some(n) = self.doc.get_node_mut(node) {
                n.invalidate_layout_cache();
                n.insert_damage(style::selector_parser::RestyleDamage::RELAYOUT);
            }
            self.changed();
        }
    }

    /// Where each attached video is, current after [`Page::update`].
    pub fn media_layers(&self) -> Vec<MediaLayer> {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: self.config.width as f64,
            height: self.config.height as f64,
        };
        let mut layers: Vec<MediaLayer> = self
            .media
            .keys()
            .filter(|&&node| self.is_rendered(node))
            .filter_map(|&node| {
                let rect = self.bounding_client_rect(node)?;
                let mut visible = intersect(rect, viewport);
                // `overflow` clips to the padding box, for boxes whose
                // containing block is inside the clipping element. The
                // root's `overflow`, and the body's when the root's is
                // `visible`, belong to the viewport (CSS Overflow 3, §3.3),
                // which is clipped already.
                let root = self.doc.try_root_element().map(|r| r.id);
                let body = root.and_then(|r| {
                    let visible = !clips(&self.doc.resolved_style_value(r, "overflow"));
                    let html = self.doc.get_node(r)?;
                    visible
                        .then(|| {
                            html.children.iter().copied().find(|&c| {
                                self.doc
                                    .get_node(c)
                                    .and_then(|n| n.element_data())
                                    .is_some_and(|e| &*e.name.local == "body")
                            })
                        })
                        .flatten()
                });
                let mut block = self.doc.get_node(node)?.containing_block();
                while let Some(id) = block {
                    let n = self.doc.get_node(id)?;
                    if n.is_element()
                        && Some(id) != root
                        && Some(id) != body
                        && clips(&self.doc.resolved_style_value(id, "overflow"))
                        && let Some(clip) = self.padding_box(id)
                    {
                        visible = intersect(visible, clip);
                    }
                    block = n.containing_block();
                }
                Some(MediaLayer {
                    node,
                    rect,
                    visible,
                })
            })
            .collect();
        layers.sort_by_key(|l| l.node.as_u64());
        layers
    }

    /// The padding box in the viewport, through transforms.
    fn padding_box(&self, node: NodeId) -> Option<Rect> {
        let layout = self.doc.get_node(node)?.unrounded_layout();
        let local = kurbo::Rect::new(
            layout.border.left as f64,
            layout.border.top as f64,
            (layout.size.width - layout.border.right) as f64,
            (layout.size.height - layout.border.bottom) as f64,
        );
        Some(to_rect(
            self.box_to_viewport(node)?.transform_rect_bbox(local),
        ))
    }

    // ---- Line clamps

    /// The CSS text a stylesheet owner was made from.
    fn sheet_text(&self, owner: NodeId) -> Option<String> {
        match self.local_name(owner)?.as_str() {
            "style" => Some(self.text_content(owner)),
            "link" => {
                let href = self.attribute(owner, "href")?;
                let url = self.doc.url().join(&href).ok()?;
                self.fetched_css.get(url.as_str()).cloned()
            }
            _ => None,
        }
    }

    /// Rebuilds the line-clamp rules when the page's stylesheets changed.
    /// Only sheets in the document and not disabled count: a `<style>` by
    /// its text, a `<link>` by what was fetched for it.
    /// Returns whether the rules changed.
    fn refresh_clamps(&mut self) -> bool {
        let sources: Vec<(NodeId, String)> = self
            .style_sheets()
            .into_iter()
            .filter(|&owner| !self.doc.stylesheet_disabled(owner))
            .filter_map(|owner| Some((owner, self.sheet_text(owner)?)))
            .collect();
        let key = (
            self.doc.stylesheet_generation(),
            sources.iter().map(|(id, text)| (*id, hash(text))).collect(),
        );
        if self.clamp_sources.as_ref() == Some(&key) {
            return false;
        }
        self.clamp_sources = Some(key);
        let refs: Vec<&str> = sources.iter().map(|(_, text)| text.as_str()).collect();
        let rules = clamp::rules_for(&refs);
        if self.clamp_sheet.as_ref().map(|(r, _)| r.as_str()) == Some(rules.as_str())
            || (self.clamp_sheet.is_none() && rules.is_empty())
        {
            return false;
        }
        if let Some((_, sheet)) = self.clamp_sheet.take() {
            self.doc.remove_user_agent_stylesheet(&sheet);
        }
        if !rules.is_empty() {
            let sheet = UserAgentStylesheet::parse(&rules);
            self.doc.add_user_agent_stylesheet(sheet.clone());
            self.clamp_sheet = Some((rules, sheet));
        }
        self.changed();
        true
    }
}

fn hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn viewport(config: &PageConfig) -> Viewport {
    let scale = config.scale.max(0.1);
    Viewport::new(
        (config.width as f32 * scale).round() as u32,
        (config.height as f32 * scale).round() as u32,
        scale,
        config.color_scheme,
    )
}

fn looks_like_css(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.path().ends_with(".css"))
}

fn clips(overflow: &str) -> bool {
    overflow
        .split_whitespace()
        .any(|v| matches!(v, "hidden" | "clip" | "scroll" | "auto"))
}

fn to_rect(r: kurbo::Rect) -> Rect {
    let snap = |v: f64| (v * 64.0).round() / 64.0;
    Rect {
        x: snap(r.x0),
        y: snap(r.y0),
        width: snap(r.width()),
        height: snap(r.height()),
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Rect {
        x,
        y,
        width: a.right().max(b.right()) - x,
        height: a.bottom().max(b.bottom()) - y,
    }
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = a.right().min(b.right());
    let bottom = a.bottom().min(b.bottom());
    Rect {
        x,
        y,
        width: (right - x).max(0.0),
        height: (bottom - y).max(0.0),
    }
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page")
            .field("config", &self.config)
            .field("serial", &self.picture.serial)
            .finish_non_exhaustive()
    }
}
