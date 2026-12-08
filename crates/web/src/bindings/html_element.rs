//! `HTMLElement`, and what HTML elements and the documents share:
//! reflected attributes (`reflect!`), the `GlobalEventHandlers`
//! (`global_event_handlers!`), focus, `dataset` and `style`.

use super::Impl;
use super::generated::*;
use crate::dom::{NodeData, NodeId};
use crate::events::{self, EventData, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

/// Event handler attributes: `get_onx set_onx "x",`.
macro_rules! handlers {
    ($target:expr, $this:ty; $($get:ident $set:ident $ty:literal),* $(,)?) => {
        $(
            fn $get<'s>(
                scope: &mut $crate::js::glue::Scope<'s, '_>,
                this: $this,
            ) -> $crate::js::glue::Result<$crate::js::glue::Value<'s>> {
                Ok($crate::events::get_handler(scope, $target(this), $ty))
            }
            fn $set<'s>(
                scope: &mut $crate::js::glue::Scope<'s, '_>,
                this: $this,
                value: $crate::js::glue::Value<'s>,
            ) -> $crate::js::glue::Result<()> {
                $crate::events::set_handler(scope, $target(this), $ty, Some(value));
                Ok(())
            }
        )*
    };
}
pub(crate) use handlers;

/// Every `GlobalEventHandlers` member, for the interfaces that include
/// the mixin (HTML and SVG elements, documents, windows).
macro_rules! global_event_handlers {
    ($target:expr, $this:ty) => {
        $crate::bindings::html_element::handlers!($target, $this;
            get_onabort set_onabort "abort",
            get_onauxclick set_onauxclick "auxclick",
            get_onbeforeinput set_onbeforeinput "beforeinput",
            get_onbeforematch set_onbeforematch "beforematch",
            get_onbeforetoggle set_onbeforetoggle "beforetoggle",
            get_onblur set_onblur "blur",
            get_oncancel set_oncancel "cancel",
            get_oncanplay set_oncanplay "canplay",
            get_oncanplaythrough set_oncanplaythrough "canplaythrough",
            get_onchange set_onchange "change",
            get_onclick set_onclick "click",
            get_onclose set_onclose "close",
            get_oncontextlost set_oncontextlost "contextlost",
            get_oncontextmenu set_oncontextmenu "contextmenu",
            get_oncontextrestored set_oncontextrestored "contextrestored",
            get_oncopy set_oncopy "copy",
            get_oncuechange set_oncuechange "cuechange",
            get_oncut set_oncut "cut",
            get_ondblclick set_ondblclick "dblclick",
            get_ondrag set_ondrag "drag",
            get_ondragend set_ondragend "dragend",
            get_ondragenter set_ondragenter "dragenter",
            get_ondragleave set_ondragleave "dragleave",
            get_ondragover set_ondragover "dragover",
            get_ondragstart set_ondragstart "dragstart",
            get_ondrop set_ondrop "drop",
            get_ondurationchange set_ondurationchange "durationchange",
            get_onemptied set_onemptied "emptied",
            get_onended set_onended "ended",
            get_onerror set_onerror "error",
            get_onfocus set_onfocus "focus",
            get_onformdata set_onformdata "formdata",
            get_oninput set_oninput "input",
            get_oninvalid set_oninvalid "invalid",
            get_onkeydown set_onkeydown "keydown",
            get_onkeypress set_onkeypress "keypress",
            get_onkeyup set_onkeyup "keyup",
            get_onload set_onload "load",
            get_onloadeddata set_onloadeddata "loadeddata",
            get_onloadedmetadata set_onloadedmetadata "loadedmetadata",
            get_onloadstart set_onloadstart "loadstart",
            get_onmousedown set_onmousedown "mousedown",
            get_onmouseenter set_onmouseenter "mouseenter",
            get_onmouseleave set_onmouseleave "mouseleave",
            get_onmousemove set_onmousemove "mousemove",
            get_onmouseout set_onmouseout "mouseout",
            get_onmouseover set_onmouseover "mouseover",
            get_onmouseup set_onmouseup "mouseup",
            get_onpaste set_onpaste "paste",
            get_onpause set_onpause "pause",
            get_onplay set_onplay "play",
            get_onplaying set_onplaying "playing",
            get_onprogress set_onprogress "progress",
            get_onratechange set_onratechange "ratechange",
            get_onreset set_onreset "reset",
            get_onresize set_onresize "resize",
            get_onscroll set_onscroll "scroll",
            get_onscrollend set_onscrollend "scrollend",
            get_onsecuritypolicyviolation set_onsecuritypolicyviolation "securitypolicyviolation",
            get_onseeked set_onseeked "seeked",
            get_onseeking set_onseeking "seeking",
            get_onselect set_onselect "select",
            get_onslotchange set_onslotchange "slotchange",
            get_onstalled set_onstalled "stalled",
            get_onsubmit set_onsubmit "submit",
            get_onsuspend set_onsuspend "suspend",
            get_ontimeupdate set_ontimeupdate "timeupdate",
            get_ontoggle set_ontoggle "toggle",
            get_onvolumechange set_onvolumechange "volumechange",
            get_onwaiting set_onwaiting "waiting",
            get_onwheel set_onwheel "wheel",
            get_onanimationstart set_onanimationstart "animationstart",
            get_onanimationiteration set_onanimationiteration "animationiteration",
            get_onanimationend set_onanimationend "animationend",
            get_onanimationcancel set_onanimationcancel "animationcancel",
            get_ontransitionrun set_ontransitionrun "transitionrun",
            get_ontransitionstart set_ontransitionstart "transitionstart",
            get_ontransitionend set_ontransitionend "transitionend",
            get_ontransitioncancel set_ontransitioncancel "transitioncancel",
            get_ongotpointercapture set_ongotpointercapture "gotpointercapture",
            get_onlostpointercapture set_onlostpointercapture "lostpointercapture",
            get_onpointerdown set_onpointerdown "pointerdown",
            get_onpointermove set_onpointermove "pointermove",
            get_onpointerrawupdate set_onpointerrawupdate "pointerrawupdate",
            get_onpointerup set_onpointerup "pointerup",
            get_onpointercancel set_onpointercancel "pointercancel",
            get_onpointerover set_onpointerover "pointerover",
            get_onpointerout set_onpointerout "pointerout",
            get_onpointerenter set_onpointerenter "pointerenter",
            get_onpointerleave set_onpointerleave "pointerleave",
            get_onselectstart set_onselectstart "selectstart",
            get_onselectionchange set_onselectionchange "selectionchange",
        );
    };
}
pub(crate) use global_event_handlers;

/// Attributes reflected as HTML says: `get_x set_x "attr": kind,` with
/// kind `string`, `bool`, `url` (resolved against the document),
/// `u32` (a non-negative integer, 0 by default) or `i32`.
macro_rules! reflect {
    ($($get:ident $set:ident $attr:literal: $kind:ident),* $(,)?) => {
        $( $crate::bindings::html_element::reflect!(@one $get $set $attr $kind); )*
    };
    (@one $get:ident $set:ident $attr:literal string) => {
        fn $get(scope: &mut $crate::js::glue::Scope<'_, '_>, this: $crate::dom::NodeId) -> $crate::js::glue::Result<String> {
            Ok($crate::bindings::html_element::attr(scope, this, $attr).unwrap_or_default())
        }
        fn $set(scope: &mut $crate::js::glue::Scope<'_, '_>, this: $crate::dom::NodeId, value: String) -> $crate::js::glue::Result<()> {
            $crate::bindings::html_element::set_attr(scope, this, $attr, Some(&value));
            Ok(())
        }
    };
    (@one $get:ident $set:ident $attr:literal bool) => {
        fn $get(scope: &mut $crate::js::glue::Scope<'_, '_>, this: $crate::dom::NodeId) -> $crate::js::glue::Result<bool> {
            Ok($crate::bindings::html_element::attr(scope, this, $attr).is_some())
        }
        fn $set(scope: &mut $crate::js::glue::Scope<'_, '_>, this: $crate::dom::NodeId, value: bool) -> $crate::js::glue::Result<()> {
            $crate::bindings::html_element::set_attr(scope, this, $attr, value.then_some(""));
            Ok(())
        }
    };
    (@one $get:ident $set:ident $attr:literal url) => {
        fn $get(scope: &mut $crate::js::glue::Scope<'_, '_>, this: $crate::dom::NodeId) -> $crate::js::glue::Result<String> {
            Ok($crate::bindings::html_element::url_attr(scope, this, $attr))
        }
        fn $set(scope: &mut $crate::js::glue::Scope<'_, '_>, this: $crate::dom::NodeId, value: String) -> $crate::js::glue::Result<()> {
            $crate::bindings::html_element::set_attr(scope, this, $attr, Some(&value));
            Ok(())
        }
    };
    (@one $get:ident $set:ident $attr:literal u32) => {
        fn $get(scope: &mut $crate::js::glue::Scope<'_, '_>, this: $crate::dom::NodeId) -> $crate::js::glue::Result<u32> {
            Ok($crate::bindings::html_element::attr(scope, this, $attr)
                .and_then(|v| $crate::bindings::html_element::parse_int(&v))
                .and_then(|v| u32::try_from(v).ok())
                .filter(|v| *v <= i32::MAX as u32)
                .unwrap_or(0))
        }
        fn $set(scope: &mut $crate::js::glue::Scope<'_, '_>, this: $crate::dom::NodeId, value: u32) -> $crate::js::glue::Result<()> {
            let value = if value > i32::MAX as u32 { 0 } else { value };
            $crate::bindings::html_element::set_attr(scope, this, $attr, Some(&value.to_string()));
            Ok(())
        }
    };
}
pub(crate) use reflect;

/// An attribute's value (`name` is lower case).
pub(crate) fn attr(scope: &mut Scope<'_, '_>, this: NodeId, name: &str) -> Option<String> {
    glue::host(scope).dom.borrow().attribute(this, name).map(str::to_string)
}

/// Set an attribute, or remove it for `None`.
pub(crate) fn set_attr(scope: &mut Scope<'_, '_>, this: NodeId, name: &str, value: Option<&str>) {
    match value {
        Some(v) => super::attr::set_local(scope, this, name, v),
        None => {
            super::attr::remove_local(scope, this, name);
        }
    }
}

/// HTML's "rules for parsing integers".
pub(crate) fn parse_int(text: &str) -> Option<i64> {
    let t = text.trim_start_matches([' ', '\t', '\n', '\x0c', '\r']);
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let end = digits.bytes().position(|b| !b.is_ascii_digit()).unwrap_or(digits.len());
    let n: i64 = digits[..end].parse().ok()?;
    Some(if neg { -n } else { n })
}

/// The document's URL, against which attributes resolve.
pub(crate) fn base_url(scope: &mut Scope<'_, '_>, node: NodeId) -> Option<url::Url> {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    let doc = dom.node(node).owner;
    dom.document_data(doc).and_then(|d| d.url.clone())
}

/// A URL attribute: resolved, the text itself when it does not parse,
/// empty when missing.
pub(crate) fn url_attr(scope: &mut Scope<'_, '_>, this: NodeId, name: &str) -> String {
    let Some(v) = attr(scope, this, name) else {
        return String::new();
    };
    let base = base_url(scope, this);
    match url::Url::options().base_url(base.as_ref()).parse(v.trim()) {
        Ok(u) => u.to_string(),
        Err(_) => v,
    }
}

/// An enumerated attribute: its value lower-cased if among `known`,
/// else `missing` or `invalid`.
pub(crate) fn enumerated(
    scope: &mut Scope<'_, '_>,
    this: NodeId,
    name: &str,
    known: &[&str],
    missing: &str,
    invalid: &str,
) -> String {
    match attr(scope, this, name) {
        None => missing.to_string(),
        Some(v) => {
            let v = v.to_ascii_lowercase();
            if known.contains(&v.as_str()) { v } else { invalid.to_string() }
        }
    }
}

/// `crossOrigin`-like attributes: null, "anonymous" or
/// "use-credentials".
pub(crate) fn cors_setting(scope: &mut Scope<'_, '_>, this: NodeId) -> Option<String> {
    attr(scope, this, "crossorigin").map(|v| {
        if v.eq_ignore_ascii_case("use-credentials") {
            "use-credentials".into()
        } else {
            "anonymous".into()
        }
    })
}

/// Whether an element can take focus without a `tabindex`.
/// HTML's default `tabIndex`: 0 for the elements that are focusable
/// controls or links by kind, -1 for the rest.
fn default_tab_index(dom: &crate::dom::Dom, el: NodeId) -> i32 {
    let Some(e) = dom.node(el).element() else {
        return -1;
    };
    let html = e.name.ns == crate::dom::ns!(html)
        && matches!(
            &*e.name.local,
            "a" | "area" | "button" | "frame" | "iframe" | "input" | "object" | "select" | "textarea" | "summary"
        );
    let svg_link = e.name.ns == crate::dom::ns!(svg) && &*e.name.local == "a";
    if html || svg_link { 0 } else { -1 }
}

/// A `tabindex` attribute that parses as an integer.
fn tabindex_attr(dom: &crate::dom::Dom, el: NodeId) -> Option<i32> {
    dom.attribute(el, "tabindex")
        .and_then(parse_int)
        .map(|n| n.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
}

/// Whether `el` can take the focus (HTML's "focusable area"): one with a
/// valid `tabindex`, or one focusable by kind, unless it is a disabled
/// control or a hidden input. The person's presses and `focus()` share it.
pub(crate) fn focusable(dom: &crate::dom::Dom, el: NodeId) -> bool {
    let Some(e) = dom.node(el).element() else {
        return false;
    };
    if !dom.is_connected(el) {
        return false;
    }
    let html = e.name.ns == crate::dom::ns!(html);
    let local = &*e.name.local;
    if html {
        let control = matches!(local, "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset");
        if control && dom.has_attribute(el, "disabled") {
            return false;
        }
        if local == "input" && dom.attribute(el, "type").is_some_and(|t| t.eq_ignore_ascii_case("hidden")) {
            return false;
        }
    }
    if tabindex_attr(dom, el).is_some() {
        return true;
    }
    if html {
        match local {
            "a" | "area" => dom.has_attribute(el, "href"),
            "button" | "input" | "select" | "textarea" | "iframe" | "object" | "summary" => true,
            "video" | "audio" => dom.has_attribute(el, "controls"),
            _ => matches!(
                dom.attribute(el, "contenteditable").map(str::to_ascii_lowercase).as_deref(),
                Some("") | Some("true") | Some("plaintext-only")
            ),
        }
    } else {
        e.name.ns == crate::dom::ns!(svg)
            && local == "a"
            && (dom.has_attribute(el, "href") || dom.attribute_ns(el, &crate::dom::ns!(xlink), "href").is_some())
    }
}

/// `tabIndex`: the attribute if it parses, else HTML's default.
pub(crate) fn tab_index(scope: &mut Scope<'_, '_>, this: NodeId) -> i32 {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    tabindex_attr(&dom, this).unwrap_or_else(|| default_tab_index(&dom, this))
}

fn focus_event(scope: &mut Scope<'_, '_>, target: NodeId, ty: &str, bubbles: bool, related: Option<NodeId>) {
    let host = glue::host(scope);
    let mut data = EventData::new(ty, bubbles, false, host.now_ms());
    data.composed = true;
    data.ui().related_target = related.map(Target::Node);
    events::fire_trusted(scope, Target::Node(target), iface::FocusEvent, data);
}

/// Move focus to `el` (`None`: back to the body), firing `blur`,
/// `focusout`, `focus` and `focusin` as browsers do.
/// While `blur` and `focusout` run, the focus is with the document (the
/// body is `activeElement`); a listener that moves the focus elsewhere
/// wins over `el`.
pub(crate) fn move_focus(scope: &mut Scope<'_, '_>, el: Option<NodeId>) {
    let host = glue::host(scope);
    let old = host.active_element.get();
    if old == el {
        return;
    }
    host.active_element.set(None);
    if let Some(old) = old {
        focus_event(scope, old, "blur", false, el);
        focus_event(scope, old, "focusout", true, el);
        if glue::host(scope).active_element.get().is_some() {
            return;
        }
    }
    let Some(new) = el else {
        return;
    };
    if !glue::host(scope).dom.borrow().is_connected(new) {
        return;
    }
    glue::host(scope).active_element.set(Some(new));
    focus_event(scope, new, "focus", false, old);
    if glue::host(scope).active_element.get() == Some(new) {
        focus_event(scope, new, "focusin", true, old);
    }
}

/// `focus()`: elements that can be focused and are in a document take it.
pub(crate) fn focus(scope: &mut Scope<'_, '_>, this: NodeId) {
    let ok = {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        focusable(&dom, this)
    };
    if ok {
        move_focus(scope, Some(this));
        glue::host(scope).pointer.borrow_mut().focus_by_pointer = false;
    }
}

/// `blur()`: give the focus back to the body if `this` has it.
pub(crate) fn blur(scope: &mut Scope<'_, '_>, this: NodeId) {
    if glue::host(scope).active_element.get() == Some(this) {
        move_focus(scope, None);
    }
}

/// `element.dataset`.
pub(crate) fn dataset(scope: &mut Scope<'_, '_>, this: NodeId) -> PlatformRef {
    glue::host(scope).same_object(this, iface::DOMStringMap, || {
        Box::new(super::dom_string_map::Dataset(this))
    })
}

/// `element.style`.
pub(crate) fn style(scope: &mut Scope<'_, '_>, this: NodeId) -> PlatformRef {
    glue::host(scope).same_object(this, iface::CSSStyleDeclaration, || {
        Box::new(super::css_style_declaration::Inline(this))
    })
}

/// The element's border box from the renderer.
pub(crate) fn border_box(scope: &mut Scope<'_, '_>, this: NodeId) -> Option<crate::render::Rect> {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    host.renderer.borrow().border_box(&dom, this)
}

/// `innerText` without layout: the text, with `<br>` as line breaks
/// and scripts, styles and templates left out.
fn inner_text(dom: &crate::dom::Dom, node: NodeId) -> String {
    // HTML's innerText, without layout: block elements stand for one
    // required line break on each side, `<p>` for two; runs of them
    // collapse to the largest and none lead or trail. The walk keeps its
    // own stack, so a deep tree cannot overflow this one.
    enum Piece {
        Text(String),
        Breaks(usize),
    }
    enum Step {
        Node(NodeId),
        Breaks(usize),
    }
    let push_children = |stack: &mut Vec<Step>, n: NodeId| {
        let mut c: Vec<Step> = dom.children(n).map(Step::Node).collect();
        c.reverse();
        stack.extend(c);
    };
    let mut pieces = Vec::new();
    let mut stack = Vec::new();
    push_children(&mut stack, node);
    while let Some(step) = stack.pop() {
        let c = match step {
            Step::Breaks(n) => {
                pieces.push(Piece::Breaks(n));
                continue;
            }
            Step::Node(c) => c,
        };
        match &dom.node(c).data {
            NodeData::Text(t) => pieces.push(Piece::Text(t.clone())),
            NodeData::Element(_) => {
                let breaks = match dom.node(c).html_name() {
                    Some("br") => {
                        pieces.push(Piece::Text("\n".into()));
                        continue;
                    }
                    Some("script" | "style" | "template" | "noscript" | "head" | "title") => continue,
                    Some("p") => 2,
                    Some(
                        "div" | "li" | "tr" | "ul" | "ol" | "dl" | "dt" | "dd" | "table" | "section" | "article"
                        | "header" | "footer" | "nav" | "aside" | "main" | "h1" | "h2" | "h3" | "h4" | "h5"
                        | "h6" | "blockquote" | "pre" | "form" | "fieldset" | "figure" | "figcaption"
                        | "address" | "details" | "summary" | "hr",
                    ) => 1,
                    _ => 0,
                };
                if breaks > 0 {
                    pieces.push(Piece::Breaks(breaks));
                    stack.push(Step::Breaks(breaks));
                }
                push_children(&mut stack, c);
            }
            _ => {}
        }
    }
    let mut out = String::new();
    let mut pending = 0;
    for p in pieces {
        match p {
            Piece::Breaks(n) => pending = pending.max(n),
            Piece::Text(t) if t.is_empty() => {}
            Piece::Text(t) => {
                if !out.is_empty() {
                    out.extend(std::iter::repeat_n('\n', pending));
                }
                pending = 0;
                out.push_str(&t);
            }
        }
    }
    out
}

fn read_siblings(scope: &mut Scope<'_, '_>, node: NodeId) -> (Option<NodeId>, Option<NodeId>) {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    let n = dom.node(node);
    (n.prev_sibling, n.next_sibling)
}

/// If `node` and the node before it are both Text, join them into the
/// one before.
fn merge_with_previous(scope: &mut Scope<'_, '_>, node: NodeId) {
    let joined = {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        let Some(prev) = dom.node(node).prev_sibling else {
            return;
        };
        match (&dom.node(prev).data, &dom.node(node).data) {
            (NodeData::Text(a), NodeData::Text(b)) => Some((prev, format!("{a}{b}"))),
            _ => None,
        }
    };
    if let Some((prev, text)) = joined {
        glue::host(scope).dom.borrow_mut().set_data(prev, &text);
        super::node::remove(scope, node);
    }
}

/// The fragment of text and `<br>`s `innerText` and `outerText` set.
fn text_fragment(scope: &mut Scope<'_, '_>, this: NodeId, value: &str) -> NodeId {
    let host = glue::host(scope);
    let mut dom = host.dom.borrow_mut();
    let owner = dom.node(this).owner;
    let frag = dom.create_fragment(owner);
    let value = value.replace("\r\n", "\n").replace('\r', "\n");
    for (i, line) in value.split('\n').enumerate() {
        if i > 0 {
            let br = dom.create_html_element(owner, "br");
            dom.append(frag, br);
        }
        if !line.is_empty() {
            let t = dom.create_text(owner, line);
            dom.append(frag, t);
        }
    }
    frag
}

impl HTMLElementImpl for Impl {
    global_event_handlers!(Target::Node, NodeId);

    reflect! {
        get_title set_title "title": string,
        get_lang set_lang "lang": string,
        get_hidden set_hidden "hidden": bool,
        get_inert set_inert "inert": bool,
        get_access_key set_access_key "accesskey": string,
        get_nonce set_nonce "nonce": string,
        get_autofocus set_autofocus "autofocus": bool,
    }

    fn click(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        let disabled = {
            let host = glue::host(scope);
            let dom = host.dom.borrow();
            matches!(dom.node(this).html_name(), Some("button") | Some("input") | Some("select") | Some("textarea"))
                && dom.has_attribute(this, "disabled")
        };
        // A `click()` inside this element's own click does nothing (HTML's
        // "click in progress" flag).
        if disabled || !glue::host(scope).pointer.borrow_mut().clicking.insert(this) {
            return Ok(());
        }
        let host = glue::host(scope);
        let mut data = EventData::new("click", true, true, host.now_ms());
        data.composed = true;
        let ui = data.ui();
        ui.detail = 0;
        ui.pointer_id = -1;
        let event = events::new_event(scope, iface::PointerEvent, data);
        let _ = events::dispatch(scope, event, Target::Node(this));
        let host = glue::host(scope);
        host.pointer.borrow_mut().clicking.remove(&this);
        // An event nobody kept leaves nothing behind.
        host.free_unseen(event);
        Ok(())
    }

    fn get_translate(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        for n in std::iter::once(this).chain(dom.ancestors(this)) {
            match dom.attribute(n, "translate").map(str::to_ascii_lowercase).as_deref() {
                Some("no") => return Ok(false),
                Some("yes") | Some("") => return Ok(true),
                _ => {}
            }
        }
        Ok(true)
    }

    fn set_translate(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_attr(scope, this, "translate", Some(if value { "yes" } else { "no" }));
        Ok(())
    }

    fn get_dir(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(scope, this, "dir", &["ltr", "rtl", "auto"], "", ""))
    }

    fn set_dir(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "dir", Some(&value));
        Ok(())
    }

    fn get_draggable(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(match attr(scope, this, "draggable").map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("true") => true,
            Some("false") => false,
            _ => {
                let host = glue::host(scope);
                let dom = host.dom.borrow();
                match dom.node(this).html_name() {
                    Some("img") => true,
                    Some("a") => dom.has_attribute(this, "href"),
                    _ => false,
                }
            }
        })
    }

    fn set_draggable(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_attr(scope, this, "draggable", Some(if value { "true" } else { "false" }));
        Ok(())
    }

    fn get_spellcheck(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(!matches!(
            attr(scope, this, "spellcheck").map(|v| v.to_ascii_lowercase()).as_deref(),
            Some("false")
        ))
    }

    fn set_spellcheck(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_attr(scope, this, "spellcheck", Some(if value { "true" } else { "false" }));
        Ok(())
    }

    fn get_autocapitalize(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(match attr(scope, this, "autocapitalize").map(|v| v.to_ascii_lowercase()).as_deref() {
            None | Some("") => String::new(),
            Some("off") | Some("none") => "none".into(),
            Some("on") | Some("sentences") => "sentences".into(),
            Some("words") => "words".into(),
            Some("characters") => "characters".into(),
            Some(_) => "sentences".into(),
        })
    }

    fn set_autocapitalize(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "autocapitalize", Some(&value));
        Ok(())
    }

    fn get_inner_text(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        Ok(inner_text(&dom, this))
    }

    fn set_inner_text(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        let frag = text_fragment(scope, this, &value);
        let children: Vec<NodeId> = glue::host(scope).dom.borrow().children(this).collect();
        for c in children {
            super::node::remove(scope, c);
        }
        super::node::insert(scope, this, frag, None)?;
        Ok(())
    }

    fn get_outer_text(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Self::get_inner_text(scope, this)
    }

    fn set_outer_text(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        let Some(parent) = glue::host(scope).dom.borrow().parent(this) else {
            return Err(Error::Dom(
                "NoModificationAllowedError",
                "The element has no parent.".into(),
            ));
        };
        let (prev, next) = read_siblings(scope, this);
        let frag = text_fragment(scope, this, &value);
        <Impl as NodeImpl>::replace_child(scope, parent, frag, this)?;
        // HTML merges the new text with Text nodes on either side.
        if let Some(n) = next {
            merge_with_previous(scope, n);
        }
        if let Some(p) = prev
            && let Some(after) = read_siblings(scope, p).1
        {
            merge_with_previous(scope, after);
        }
        Ok(())
    }

    fn get_popover(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(attr(scope, this, "popover").map(|v| match v.to_ascii_lowercase().as_str() {
            "" | "auto" => "auto".to_string(),
            "hint" => "hint".to_string(),
            _ => "manual".to_string(),
        }))
    }

    fn set_popover(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<String>) -> Result<()> {
        set_attr(scope, this, "popover", value.as_deref());
        Ok(())
    }

    fn get_content_editable(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(match attr(scope, this, "contenteditable").map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("") | Some("true") => "true".into(),
            Some("false") => "false".into(),
            Some("plaintext-only") => "plaintext-only".into(),
            _ => "inherit".into(),
        })
    }

    fn set_content_editable(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        match value.to_ascii_lowercase().as_str() {
            "inherit" => set_attr(scope, this, "contenteditable", None),
            v @ ("true" | "false" | "plaintext-only") => set_attr(scope, this, "contenteditable", Some(v)),
            _ => {
                return Err(Error::Dom(
                    "SyntaxError",
                    format!("'{value}' is not a valid contentEditable value."),
                ));
            }
        }
        Ok(())
    }

    fn get_is_content_editable(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        if !dom.is_connected(this) {
            return Ok(false);
        }
        for n in std::iter::once(this).chain(dom.ancestors(this)) {
            match dom.attribute(n, "contenteditable").map(str::to_ascii_lowercase).as_deref() {
                Some("") | Some("true") | Some("plaintext-only") => return Ok(true),
                Some("false") => return Ok(false),
                _ => {}
            }
        }
        Ok(false)
    }

    fn get_enter_key_hint(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(scope, this, "enterkeyhint", &["enter", "done", "go", "next", "previous", "search", "send"], "", ""))
    }

    fn set_enter_key_hint(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "enterkeyhint", Some(&value));
        Ok(())
    }

    fn get_input_mode(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(scope, this, "inputmode", &["none", "text", "tel", "url", "email", "numeric", "decimal", "search"], "", ""))
    }

    fn set_input_mode(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "inputmode", Some(&value));
        Ok(())
    }

    /// Without CSS positioning known here, the body stands in for the
    /// nearest positioned ancestor of anything rendered under it.
    fn get_offset_parent(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        if border_box(scope, this).is_none() {
            return Ok(None);
        }
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        if matches!(dom.node(this).html_name(), Some("body") | Some("html")) {
            return Ok(None);
        }
        let doc = dom.node(this).owner;
        Ok(dom
            .document_element(doc)
            .and_then(|h| dom.children(h).find(|c| dom.node(*c).html_name() == Some("body")))
            .filter(|b| dom.is_inclusive_ancestor(*b, this)))
    }

    fn get_offset_top(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        let parent = Self::get_offset_parent(scope, this)?;
        let own = border_box(scope, this).map_or(0.0, |r| r.y);
        let base = parent.and_then(|p| border_box(scope, p)).map_or(0.0, |r| r.y);
        Ok((own - base).round() as i32)
    }

    fn get_offset_left(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        let parent = Self::get_offset_parent(scope, this)?;
        let own = border_box(scope, this).map_or(0.0, |r| r.x);
        let base = parent.and_then(|p| border_box(scope, p)).map_or(0.0, |r| r.x);
        Ok((own - base).round() as i32)
    }

    fn get_offset_width(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        Ok(border_box(scope, this).map_or(0, |r| r.width.round() as i32))
    }

    fn get_offset_height(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        Ok(border_box(scope, this).map_or(0, |r| r.height.round() as i32))
    }

    fn get_dataset(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(dataset(scope, this))
    }

    fn get_tab_index(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        Ok(tab_index(scope, this))
    }

    fn set_tab_index(scope: &mut Scope<'_, '_>, this: NodeId, value: i32) -> Result<()> {
        set_attr(scope, this, "tabindex", Some(&value.to_string()));
        Ok(())
    }

    fn focus<'s>(scope: &mut Scope<'s, '_>, this: NodeId, _options: Value<'s>) -> Result<()> {
        focus(scope, this);
        Ok(())
    }

    fn blur(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        blur(scope, this);
        Ok(())
    }

    fn get_style(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(style(scope, this))
    }
}
