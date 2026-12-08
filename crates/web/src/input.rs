//! Input from the app, turned into DOM events.
//!
//! Pointer events go to the element the renderer finds under the pointer
//! (the body while there is no renderer), or to the element that captured
//! the pointer; keys go to the focused element, else the body. The mouse
//! is pointer 1, the primary one. Each pointer event is followed by its
//! compatibility mouse event, except that canceling `pointerdown` holds
//! back the mouse events until the button is released (Pointer Events
//! §11); moving onto another element fires the over, out, enter and leave
//! events, and pressing a button moves the focus. A release clicks only
//! where a press of that button went down: at the nearest element both
//! share. A click on a link the person made (never one from script) asks
//! the app to open the link in the system browser. The renderer also
//! hears where the pointer is, for `:hover`, and says which cursor the
//! page's style asks for there. A page that is not shown pauses its
//! videos, as the app asks (`Shown(false)`).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::bindings::generated::iface;
use crate::bindings::keyboard_event::{char_code, key_code, location};
use crate::dom::{NodeData, NodeId};
use crate::events::{self, EventData, Target, UiFields};
use crate::host::{Host, RealmId};
use crate::js::glue::Scope;
use crate::protocol::{
    ALT, CONTROL, Cursor, FromEngine, META, Pointer, PointerKind, SHIFT, ToEngine,
};

/// The mouse's pointer id.
pub(crate) const MOUSE: i32 = 1;

/// Presses this close in time (ms) and place (px) make a double click.
const DOUBLE_CLICK_MS: f64 = 500.0;
const DOUBLE_CLICK_PX: f32 = 4.0;

/// The mouse's state between input messages.
#[derive(Default)]
pub struct PointerState {
    /// A canceled `pointerdown` holds back the compatibility mouse events
    /// until the `pointerup`.
    pub prevent_mouse: bool,
    /// Where each pressed button went down.
    pub pressed: HashMap<i32, NodeId>,
    /// The capture in effect; the pending one is `Host::pointer_capture`.
    pub capture: Option<NodeId>,
    /// Where the pointer was last, for `movementX` and `movementY`.
    pub last: Option<(f32, f32)>,
    /// The latest press: when, where, which button, and how many presses
    /// in a row it ends (`detail`).
    pub run: Option<(f64, f32, f32, i32, i32)>,
    /// The focus came from a pointer press (`:focus-visible` is off).
    pub focus_by_pointer: bool,
    /// Elements whose `click()` is running, which a nested `click()`
    /// does not fire again.
    pub clicking: HashSet<NodeId>,
}

pub fn queue(host: &Rc<Host>, realm: RealmId, msg: ToEngine) {
    let me = host.clone();
    host.queue_task(
        realm,
        Box::new(move |scope| dispatch(scope, &me, realm, msg)),
    );
}

fn body(host: &Host, realm: RealmId) -> Option<NodeId> {
    let doc = host.document_of(realm);
    let dom = host.dom.borrow();
    dom.find_html(doc, "body")
        .or_else(|| dom.document_element(doc))
}

/// The element at a point: text the renderer hits counts as its parent.
fn at(host: &Host, realm: RealmId, x: f32, y: f32) -> Option<NodeId> {
    let hit = {
        let dom = host.dom.borrow();
        host.renderer.borrow().hit_test(&dom, x, y).and_then(|n| {
            std::iter::once(n)
                .chain(dom.ancestors(n))
                .find(|a| matches!(dom.node(*a).data, NodeData::Element(_)))
        })
    };
    hit.or_else(|| body(host, realm))
}

/// Where a pointer event goes: the capturing element, else what is under
/// the pointer.
fn pointer_target(host: &Host, realm: RealmId, x: f32, y: f32) -> Option<NodeId> {
    host.pointer
        .borrow()
        .capture
        .or_else(|| at(host, realm, x, y))
}

/// Pointer Events' "process pending pointer capture": a capture set or
/// released since the last event takes effect now, with
/// `lostpointercapture` and `gotpointercapture`.
fn process_capture(scope: &mut Scope<'_, '_>, host: &Rc<Host>, m: &Mouse) {
    let pending = host.pointer_capture.borrow().get(&MOUSE).copied();
    let pending = pending.filter(|c| host.dom.borrow().is_connected(*c));
    if pending.is_none() {
        host.pointer_capture.borrow_mut().remove(&MOUSE);
    }
    let active = host.pointer.borrow().capture;
    if pending == active {
        return;
    }
    host.pointer.borrow_mut().capture = pending;
    if let Some(a) = active
        && host.dom.borrow().is_connected(a)
    {
        pointer(scope, m, a, "lostpointercapture", None);
    }
    if let Some(p) = pending {
        pointer(scope, m, p, "gotpointercapture", None);
    }
}

fn modifiers(ui: &mut UiFields, bits: u8) {
    ui.shift = bits & SHIFT != 0;
    ui.ctrl = bits & CONTROL != 0;
    ui.alt = bits & ALT != 0;
    ui.meta = bits & META != 0;
}

/// What a pointer or mouse event carries.
#[derive(Clone, Copy)]
struct Mouse {
    realm: RealmId,
    x: f32,
    y: f32,
    /// -1 for a move, which pointer events report; mouse events say 0.
    button: i32,
    buttons: u8,
    modifiers: u8,
    movement: (f32, f32),
    /// Presses in a row, for `detail`.
    clicks: i32,
}

impl Mouse {
    fn fields(&self, ui: &mut UiFields, related: Option<NodeId>, detail: i32) {
        ui.view = Some(self.realm);
        ui.detail = detail;
        ui.client_x = self.x as f64;
        ui.client_y = self.y as f64;
        ui.screen_x = self.x as f64;
        ui.screen_y = self.y as f64;
        ui.movement_x = self.movement.0 as f64;
        ui.movement_y = self.movement.1 as f64;
        ui.button = self.button;
        ui.buttons = self.buttons as u32;
        ui.related_target = related.map(Target::Node);
        modifiers(ui, self.modifiers);
    }
}

/// Fire a `MouseEvent`; false when a listener canceled it.
fn mouse(
    scope: &mut Scope<'_, '_>,
    m: &Mouse,
    target: NodeId,
    ty: &str,
    related: Option<NodeId>,
) -> bool {
    let host = crate::js::glue::host(scope);
    let (bubbles, cancelable) = match ty {
        "mouseenter" | "mouseleave" => (false, false),
        _ => (true, true),
    };
    let mut data = EventData::new(ty, bubbles, cancelable, host.now_ms());
    data.composed = bubbles;
    let detail = match ty {
        "click" | "auxclick" | "mousedown" | "mouseup" | "dblclick" => m.clicks,
        _ => 0,
    };
    m.fields(data.ui(), related, detail);
    data.ui().button = m.button.max(0);
    let iface = if matches!(ty, "click" | "auxclick" | "contextmenu") {
        iface::PointerEvent
    } else {
        iface::MouseEvent
    };
    if iface == iface::PointerEvent {
        pointer_fields(data.ui(), m);
    }
    events::fire_trusted(scope, Target::Node(target), iface, data)
}

fn pointer_fields(ui: &mut UiFields, m: &Mouse) {
    ui.pointer_id = MOUSE;
    ui.width = 1.0;
    ui.height = 1.0;
    ui.pressure = if m.buttons != 0 { 0.5 } else { 0.0 };
    ui.pointer_type = "mouse".into();
    ui.is_primary = true;
}

/// Fire a `PointerEvent` for the mouse; false when a listener canceled it.
fn pointer(
    scope: &mut Scope<'_, '_>,
    m: &Mouse,
    target: NodeId,
    ty: &str,
    related: Option<NodeId>,
) -> bool {
    let host = crate::js::glue::host(scope);
    let (bubbles, cancelable) = match ty {
        "pointerenter" | "pointerleave" => (false, false),
        "pointermove" | "pointerdown" | "pointerup" | "pointerover" | "pointerout" => (true, true),
        _ => (true, false),
    };
    let mut data = EventData::new(ty, bubbles, cancelable, host.now_ms());
    data.composed = bubbles;
    m.fields(data.ui(), related, 0);
    pointer_fields(data.ui(), m);
    events::fire_trusted(scope, Target::Node(target), iface::PointerEvent, data)
}

/// `node` and its ancestor elements, innermost first.
fn chain(host: &Host, node: Option<NodeId>) -> Vec<NodeId> {
    let Some(node) = node else {
        return Vec::new();
    };
    let dom = host.dom.borrow();
    if !dom.is_connected(node) {
        return Vec::new();
    }
    std::iter::once(node)
        .chain(dom.ancestors(node))
        .filter(|a| matches!(dom.node(*a).data, NodeData::Element(_)))
        .collect()
}

/// The pointer moved from the hovered element to `new`: out and leave
/// on the old side, over and enter on the new.
fn hover(scope: &mut Scope<'_, '_>, host: &Rc<Host>, m: &Mouse, new: Option<NodeId>) {
    let old = host.hovered.get();
    if old == new {
        return;
    }
    host.hovered.set(new);
    let old_chain = chain(host, old);
    let new_chain = chain(host, new);
    let left: Vec<NodeId> = old_chain
        .iter()
        .copied()
        .filter(|a| !new_chain.contains(a))
        .collect();
    let entered: Vec<NodeId> = new_chain
        .iter()
        .rev()
        .copied()
        .filter(|a| !old_chain.contains(a))
        .collect();
    // The pointer events, then their compatibility mouse events.
    if let Some(o) = old_chain.first().copied() {
        pointer(scope, m, o, "pointerout", new);
        for l in &left {
            pointer(scope, m, *l, "pointerleave", new);
        }
        mouse(scope, m, o, "mouseout", new);
        for l in &left {
            mouse(scope, m, *l, "mouseleave", new);
        }
    }
    if let Some(n) = new_chain.first().copied() {
        pointer(scope, m, n, "pointerover", old);
        for e in &entered {
            pointer(scope, m, *e, "pointerenter", old);
        }
        mouse(scope, m, n, "mouseover", old);
        for e in &entered {
            mouse(scope, m, *e, "mouseenter", old);
        }
    }
}

/// Pressing a button focuses the nearest focusable element around the
/// target, or takes the focus away.
fn focus_from_press(scope: &mut Scope<'_, '_>, host: &Rc<Host>, target: NodeId) {
    let focusable = {
        let dom = host.dom.borrow();
        chain(host, Some(target))
            .into_iter()
            .find(|el| crate::bindings::html_element::focusable(&dom, *el))
    };
    crate::bindings::html_element::move_focus(scope, focusable);
    host.pointer.borrow_mut().focus_by_pointer = true;
}

/// The nearest element that is an inclusive ancestor of both `a` and `b`.
fn common_ancestor(host: &Host, a: NodeId, b: NodeId) -> Option<NodeId> {
    let dom = host.dom.borrow();
    std::iter::once(a)
        .chain(dom.ancestors(a))
        .filter(|n| matches!(dom.node(*n).data, NodeData::Element(_)))
        .find(|n| dom.is_inclusive_ancestor(*n, b))
}

/// After a click the person made that no listener canceled: a link
/// around the target opens in the system browser. Only web links leave
/// the engine; another scheme is counted as not done.
fn follow_link(scope: &mut Scope<'_, '_>, host: &Rc<Host>, target: NodeId) {
    let link = {
        let dom = host.dom.borrow();
        std::iter::once(target)
            .chain(dom.ancestors(target))
            .find(|n| {
                let Some(e) = dom.node(*n).element() else {
                    return false;
                };
                let html =
                    e.name.ns == crate::dom::ns!(html) && matches!(&*e.name.local, "a" | "area");
                let svg = e.name.ns == crate::dom::ns!(svg) && &*e.name.local == "a";
                (html || svg) && link_href(&dom, *n).is_some()
            })
    };
    let Some(link) = link else {
        return;
    };
    let href = link_href(&host.dom.borrow(), link).unwrap_or_default();
    let base = crate::bindings::html_element::base_url(scope, link);
    match url::Url::options()
        .base_url(base.as_ref())
        .parse(href.trim())
    {
        Ok(u) if matches!(u.scheme(), "http" | "https") => {
            host.send(FromEngine::Open(u.to_string()))
        }
        Ok(u) => host
            .diagnostics
            .borrow_mut()
            .unimplemented(&format!("following a {}: link", u.scheme())),
        Err(_) => {}
    }
}

/// A link's `href`, or an SVG link's `xlink:href`.
fn link_href(dom: &crate::dom::Dom, el: NodeId) -> Option<String> {
    dom.attribute(el, "href")
        .or_else(|| dom.attribute_ns(el, &crate::dom::ns!(xlink), "href"))
        .map(str::to_string)
}

/// The click a key makes on a focused button or link (Enter, or Space on
/// a button): a trusted `click` with no pointer, then the link's action.
fn key_click(scope: &mut Scope<'_, '_>, host: &Rc<Host>, realm: RealmId, target: NodeId) {
    let mut data = EventData::new("click", true, true, host.now_ms());
    data.composed = true;
    let ui = data.ui();
    ui.view = Some(realm);
    ui.pointer_id = -1;
    if events::fire_trusted(scope, Target::Node(target), iface::PointerEvent, data) {
        follow_link(scope, host, target);
    }
}

/// What a key does to the focused element by default: Enter clicks a
/// link or a button, Space (on release) clicks a button.
fn key_activates(host: &Host, target: NodeId, key: &str, down: bool) -> bool {
    let dom = host.dom.borrow();
    let name = dom.node(target).html_name();
    let button = match name {
        Some("button") => true,
        Some("input") => dom.attribute(target, "type").is_some_and(|t| {
            ["button", "submit", "reset", "checkbox", "radio", "image"]
                .iter()
                .any(|k| t.eq_ignore_ascii_case(k))
        }),
        _ => false,
    };
    let link = matches!(name, Some("a") | Some("area")) && dom.has_attribute(target, "href");
    match (key, down) {
        ("Enter", true) => button || link,
        (" ", false) => button,
        _ => false,
    }
}

fn dispatch(scope: &mut Scope<'_, '_>, host: &Rc<Host>, realm: RealmId, msg: ToEngine) {
    match msg {
        ToEngine::Pointer(p) => {
            pointer_moved(host, &p);
            let movement = host
                .pointer
                .borrow()
                .last
                .map_or((0.0, 0.0), |(x, y)| (p.x - x, p.y - y));
            let mut m = Mouse {
                realm,
                x: p.x,
                y: p.y,
                button: if p.kind == PointerKind::Move {
                    -1
                } else {
                    p.button as i32
                },
                buttons: p.buttons,
                modifiers: p.modifiers,
                movement,
                clicks: 0,
            };
            if p.kind == PointerKind::Leave {
                hover(scope, host, &m, None);
                host.pointer.borrow_mut().last = None;
                return;
            }
            host.pointer.borrow_mut().last = Some((p.x, p.y));
            process_capture(scope, host, &m);
            let under = at(host, realm, p.x, p.y);
            hover(scope, host, &m, under);
            let Some(target) = pointer_target(host, realm, p.x, p.y) else {
                return;
            };
            match p.kind {
                PointerKind::Move => {
                    pointer(scope, &m, target, "pointermove", None);
                    if !host.pointer.borrow().prevent_mouse {
                        mouse(scope, &m, target, "mousemove", None);
                    }
                }
                PointerKind::Down => {
                    m.clicks = {
                        let now = host.now_ms();
                        let mut st = host.pointer.borrow_mut();
                        let clicks = match st.run {
                            Some((t, x, y, b, n))
                                if b == m.button
                                    && now - t < DOUBLE_CLICK_MS
                                    && (p.x - x).abs() <= DOUBLE_CLICK_PX
                                    && (p.y - y).abs() <= DOUBLE_CLICK_PX =>
                            {
                                n + 1
                            }
                            _ => 1,
                        };
                        st.run = Some((now, p.x, p.y, m.button, clicks));
                        st.pressed.insert(m.button, target);
                        clicks
                    };
                    if !pointer(scope, &m, target, "pointerdown", None) {
                        host.pointer.borrow_mut().prevent_mouse = true;
                    }
                    if !host.pointer.borrow().prevent_mouse
                        && mouse(scope, &m, target, "mousedown", None)
                    {
                        focus_from_press(scope, host, target);
                    }
                    // Linux and macOS open the context menu on the press.
                    if m.button == 2 && !cfg!(windows) {
                        mouse(scope, &m, target, "contextmenu", None);
                    }
                }
                PointerKind::Up => {
                    m.clicks = match host.pointer.borrow().run {
                        Some((.., b, n)) if b == m.button => n,
                        _ => 1,
                    };
                    pointer(scope, &m, target, "pointerup", None);
                    host.pointer_capture.borrow_mut().remove(&MOUSE);
                    process_capture(scope, host, &m);
                    if !host.pointer.borrow().prevent_mouse {
                        mouse(scope, &m, target, "mouseup", None);
                    }
                    if p.buttons == 0 {
                        host.pointer.borrow_mut().prevent_mouse = false;
                    }
                    let down = host.pointer.borrow_mut().pressed.remove(&m.button);
                    let Some(at) = down.and_then(|d| common_ancestor(host, d, target)) else {
                        return;
                    };
                    match m.button {
                        0 => {
                            if mouse(scope, &m, at, "click", None) {
                                follow_link(scope, host, at);
                            }
                            if m.clicks == 2 {
                                mouse(scope, &m, at, "dblclick", None);
                            }
                        }
                        b => {
                            if b == 2 && cfg!(windows) {
                                mouse(scope, &m, at, "contextmenu", None);
                            }
                            mouse(scope, &m, at, "auxclick", None);
                        }
                    }
                }
                PointerKind::Leave => {}
            }
        }
        ToEngine::Wheel(w) => {
            if let Some(target) = at(host, realm, w.x, w.y) {
                let mut data = EventData::new("wheel", true, true, host.now_ms());
                data.composed = true;
                let m = Mouse {
                    realm,
                    x: w.x,
                    y: w.y,
                    button: 0,
                    buttons: 0,
                    modifiers: w.modifiers,
                    movement: (0.0, 0.0),
                    clicks: 0,
                };
                let ui = data.ui();
                m.fields(ui, None, 0);
                ui.delta_x = w.dx as f64;
                ui.delta_y = w.dy as f64;
                events::fire_trusted(scope, Target::Node(target), iface::WheelEvent, data);
            }
        }
        ToEngine::Key(k) => {
            let focused = host
                .active_element
                .get()
                .filter(|a| host.dom.borrow().is_connected(*a));
            let Some(target) = focused.or_else(|| body(host, realm)) else {
                return;
            };
            let key = |ty: &str, char_code: u32| {
                let mut data = EventData::new(ty, true, true, host.now_ms());
                data.composed = true;
                let ui = data.ui();
                ui.view = Some(realm);
                ui.key = k.key.clone();
                ui.code = k.code.clone();
                ui.location = location(&k.code);
                ui.repeat = k.repeat;
                modifiers(ui, k.modifiers);
                if ty == "keypress" {
                    ui.char_code = char_code;
                    ui.key_code = char_code;
                } else {
                    ui.key_code = key_code(&k.key, &k.code);
                }
                data
            };
            if !k.down {
                let data = key("keyup", 0);
                let go_on =
                    events::fire_trusted(scope, Target::Node(target), iface::KeyboardEvent, data);
                if go_on && focused.is_some() && key_activates(host, target, &k.key, false) {
                    key_click(scope, host, realm, target);
                }
                return;
            }
            let data = key("keydown", 0);
            let go_on =
                events::fire_trusted(scope, Target::Node(target), iface::KeyboardEvent, data);
            let printable = char_code(&k.key);
            if go_on && printable != 0 && k.modifiers & (CONTROL | META) == 0 {
                let data = key("keypress", printable);
                events::fire_trusted(scope, Target::Node(target), iface::KeyboardEvent, data);
            }
            if go_on && focused.is_some() && !k.repeat && key_activates(host, target, &k.key, true)
            {
                key_click(scope, host, realm, target);
            }
        }
        ToEngine::Focus(f) => {
            host.focused.set(f);
            let ty = if f { "focus" } else { "blur" };
            events::fire(scope, Target::Window(realm), ty, false, false);
        }
        ToEngine::Shown(v) => {
            if !v {
                crate::video::pause_all(host);
                crate::media::pause_all(scope);
            }
            if host.visible.replace(v) != v {
                let doc = host.document_of(realm);
                events::fire(scope, Target::Node(doc), "visibilitychange", true, false);
            }
        }
        ToEngine::Text(_) | ToEngine::Load(_) | ToEngine::Viewport { .. } | ToEngine::Quit => {}
    }
}

/// Tell the renderer where the pointer is, and the app which cursor to
/// show when it changes. A `:hover` style the move brings in applies at the
/// next frame, which looks at the cursor again (`Page::frame`).
fn pointer_moved(host: &Host, p: &Pointer) {
    let at = (p.kind != PointerKind::Leave).then_some((p.x, p.y));
    let cursor = {
        let mut renderer = host.renderer.borrow_mut();
        renderer.set_pointer(at);
        at.map_or(Cursor::Default, |(x, y)| renderer.cursor_at(x, y))
    };
    show_cursor(host, cursor);
}

/// Tell the app the cursor to show, if it changed.
pub fn show_cursor(host: &Host, cursor: Cursor) {
    if host.cursor.replace(cursor) != cursor {
        host.send(FromEngine::Cursor(cursor));
    }
}
