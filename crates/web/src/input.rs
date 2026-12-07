//! Input from the app, turned into DOM events.
//!
//! Pointer events go to the node the renderer finds under the pointer (the
//! body while there is no renderer), keys to the body. These are plain
//! `Event`s of the right type: `MouseEvent`, `KeyboardEvent`, `WheelEvent`
//! and their coordinates come with the event interfaces.

use std::rc::Rc;

use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::host::{Host, RealmId};
use crate::protocol::{PointerKind, ToEngine};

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

fn at(host: &Host, realm: RealmId, x: f32, y: f32) -> Option<NodeId> {
    let hit = {
        let dom = host.dom.borrow();
        host.renderer.borrow().hit_test(&dom, x, y)
    };
    hit.or_else(|| body(host, realm))
}

fn dispatch(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>, realm: RealmId, msg: ToEngine) {
    match msg {
        ToEngine::Pointer(p) => {
            let Some(target) = at(host, realm, p.x, p.y) else {
                return;
            };
            let types: &[&str] = match p.kind {
                PointerKind::Move => &["pointermove", "mousemove"],
                PointerKind::Down => &["pointerdown", "mousedown"],
                PointerKind::Up => &["pointerup", "mouseup", "click"],
                PointerKind::Leave => &["pointerout", "mouseout"],
            };
            for ty in types {
                events::fire(scope, Target::Node(target), ty, true, true);
            }
        }
        ToEngine::Wheel(w) => {
            if let Some(target) = at(host, realm, w.x, w.y) {
                events::fire(scope, Target::Node(target), "wheel", true, true);
            }
        }
        ToEngine::Key(k) => {
            if let Some(target) = body(host, realm) {
                let ty = if k.down { "keydown" } else { "keyup" };
                events::fire(scope, Target::Node(target), ty, true, true);
            }
        }
        ToEngine::Focus(f) => {
            host.focused.set(f);
            let ty = if f { "focus" } else { "blur" };
            events::fire(scope, Target::Window(realm), ty, false, false);
        }
        ToEngine::Shown(v) => {
            if host.visible.replace(v) != v {
                let doc = host.document_of(realm);
                events::fire(scope, Target::Node(doc), "visibilitychange", true, false);
            }
        }
        ToEngine::Text(_) | ToEngine::Load(_) | ToEngine::Viewport { .. } | ToEngine::Quit => {}
    }
}
