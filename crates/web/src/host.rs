//! The state a page's bindings share, reachable from any callback through
//! the isolate (`glue::host`).
//!
//! Nothing here may be borrowed across a call into script: script can call
//! back into any binding, which borrows again.

use std::any::{Any, TypeId};
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::dom::{Dom, NodeId};
use crate::events::{Listener, Target};
use crate::js::glue::PlatformRef;
use crate::net::{Net, NetEvent, Request, RequestId};
use crate::protocol::{FromEngine, ToEngine};
use crate::render::{Renderer, Viewport};

/// A realm: one global, one document, one JavaScript context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RealmId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WrapKey {
    Node(NodeId),
    Object(u32),
}

pub struct Realm {
    pub context: v8::Global<v8::Context>,
    /// The global proxy, which scripts see as `window`.
    pub window: v8::Global<v8::Object>,
    pub document: NodeId,
    /// The `<iframe>` this realm is the content of.
    pub frame: Option<NodeId>,
    pub parent: Option<RealmId>,
    /// Its frame left the document; the realm stays for script that still
    /// holds it but runs nothing new.
    pub detached: bool,
    pub wrappers: HashMap<WrapKey, Wrapper>,
}

/// A script object standing for an engine object.
///
/// A node's is strong: scripts expect what they stored on a node to be
/// there when they find it again in the tree. Any other's is weak, so V8
/// can collect it, and its object is freed when it does
/// ([`Host::sweep`]).
pub enum Wrapper {
    Strong(v8::Global<v8::Object>),
    Weak(v8::Weak<v8::Object>),
}

impl Wrapper {
    pub fn get<'s>(&self, scope: &v8::PinScope<'s, '_, ()>) -> Option<v8::Local<'s, v8::Object>> {
        match self {
            Wrapper::Strong(g) => Some(v8::Local::new(scope, g)),
            Wrapper::Weak(w) => w.to_local(scope),
        }
    }

    pub fn is_alive(&self) -> bool {
        match self {
            Wrapper::Strong(_) => true,
            Wrapper::Weak(w) => !w.is_empty(),
        }
    }
}

pub struct PlatformObject {
    pub iface: u16,
    pub realm: RealmId,
    pub data: Box<dyn Any>,
}

/// Something to do on the event loop, in a realm.
pub type TaskFn = Box<dyn for<'s, 'i> FnOnce(&mut v8::PinScope<'s, 'i>)>;
/// What a request's events go to.
pub type NetHandler = Box<dyn for<'s, 'i> FnMut(&mut v8::PinScope<'s, 'i>, NetEvent)>;

pub struct Task {
    pub realm: RealmId,
    pub run: TaskFn,
    /// When it was queued: due timers take turns with tasks by this.
    pub queued: Instant,
}

pub enum TimerCallback {
    Function(v8::Global<v8::Function>),
    Source(String),
}

pub struct Timer {
    pub realm: RealmId,
    pub due: Instant,
    pub repeat: Option<Duration>,
    pub callback: Rc<TimerCallback>,
    pub args: Rc<Vec<v8::Global<v8::Value>>>,
    pub nesting: u32,
}

#[derive(Default)]
pub struct Timers {
    pub next_id: i32,
    pub timers: BTreeMap<i32, Timer>,
}

impl Timers {
    /// The timer due first, if any is due by `now`.
    pub fn due(&self, now: Instant) -> Option<i32> {
        self.timers
            .iter()
            .filter(|(_, t)| t.due <= now)
            .min_by_key(|(id, t)| (t.due, **id))
            .map(|(id, _)| *id)
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.timers.values().map(|t| t.due).min()
    }
}

/// What woke the event loop up, from another thread.
pub enum Wake {
    Net(NetEvent),
    Control(ToEngine),
    /// The app closed the engine's input.
    Closed,
}

/// What the page has done that a person or test may want to know: the
/// members scripts reached that are not implemented, uncaught errors, and
/// the stream-protection statuses read.
#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    pub unimplemented: BTreeMap<String, u32>,
    pub errors: Vec<String>,
    pub rejections: Vec<String>,
    pub console: Vec<String>,
    pub scripts_run: u32,
    pub scripts_failed: u32,
    /// Every request, in order.
    pub requests: Vec<RequestLog>,
    pub protection: Vec<u64>,
    /// Media bytes the page fetched for a media element or appended to a
    /// source buffer: counted, never kept (`crate::media`).
    pub media_bytes: u64,
    /// What the engine left out on purpose (module scripts, frame loads).
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct RequestLog {
    pub id: u64,
    pub method: String,
    pub url: String,
    /// 0 until the answer's head arrives.
    pub status: u16,
}

const KEEP: usize = 500;

impl Diagnostics {
    pub fn unimplemented(&mut self, what: &str) {
        *self.unimplemented.entry(what.to_string()).or_default() += 1;
    }

    pub fn error(&mut self, text: String) {
        log::warn!("uncaught: {text}");
        if self.errors.len() < KEEP {
            self.errors.push(text);
        }
    }

    pub fn console(&mut self, text: String) {
        log::debug!("console: {text}");
        if self.console.len() < KEEP {
            self.console.push(text);
        }
    }

    pub fn skipped(&mut self, text: String) {
        if self.skipped.len() < KEEP {
            self.skipped.push(text);
        }
    }
}

pub struct Host {
    pub dom: Rc<RefCell<Dom>>,
    pub net: Arc<Net>,
    pub templates: RefCell<Vec<v8::Global<v8::FunctionTemplate>>>,
    pub realms: RefCell<Vec<Realm>>,
    pub objects: RefCell<Vec<Option<PlatformObject>>>,
    pub tasks: RefCell<VecDeque<Task>>,
    pub timers: RefCell<Timers>,
    /// `requestAnimationFrame` callbacks: id, realm, callback.
    pub frame_callbacks: RefCell<Vec<(u32, RealmId, v8::Global<v8::Function>)>>,
    pub next_frame_callback: Cell<u32>,
    pub requests: RefCell<HashMap<RequestId, (RealmId, NetHandler)>>,
    /// The request whose handler is running, and whether it was canceled
    /// meanwhile: such a request is not registered again afterwards.
    pub handling: Cell<Option<(RequestId, bool)>>,
    pub listeners: RefCell<HashMap<Target, Vec<Rc<Listener>>>>,
    /// Event handler attributes (`onload`…), by target and event type.
    pub handlers: RefCell<HashMap<(Target, String), v8::Global<v8::Value>>>,
    pub diagnostics: RefCell<Diagnostics>,
    pub wake: Sender<Wake>,
    pub renderer: RefCell<Box<dyn Renderer>>,
    /// The `<video>` elements playing through the system's player.
    pub videos: RefCell<crate::video::Videos>,
    /// Messages for the app, written out by the child loop.
    pub outbox: RefCell<Vec<FromEngine>>,
    pub loader: RefCell<crate::page::Loader>,
    pub time_origin: Instant,
    pub visible: Cell<bool>,
    /// The cursor the app was last told to show.
    pub cursor: Cell<crate::protocol::Cursor>,
    pub focused: Cell<bool>,
    /// The scripts running, innermost last (`document.currentScript`).
    pub current_script: RefCell<Vec<NodeId>>,
    /// The focused element (`document.activeElement`), if not the body.
    pub active_element: Cell<Option<NodeId>>,
    /// The element under the pointer, for `mouseover` and `mouseout`.
    pub hovered: Cell<Option<NodeId>>,
    /// Pointers captured by an element (`setPointerCapture`), by id: the
    /// pending capture, which takes effect at the next pointer event.
    pub pointer_capture: RefCell<HashMap<i32, NodeId>>,
    /// The mouse's state between the person's input messages.
    pub pointer: RefCell<crate::input::PointerState>,
    /// `[SameObject]` attributes of nodes (`childNodes`, `children`): one
    /// object per node and attribute.
    pub same_object: RefCell<HashMap<(NodeId, u16), PlatformRef>>,
    /// Which documents the page may show (`Config::allow`).
    pub allow: Box<dyn Fn(&url::Url) -> bool>,
    /// The nesting level of the timer whose callback is running, if one
    /// is: HTML clamps timers set five levels deep to 4 ms.
    pub timer_nesting: Cell<Option<u32>>,
    /// Platform objects whose wrappers V8 collected, by realm and id; the
    /// garbage collector's finalizers add to it, [`Host::sweep`] frees
    /// them. Its own cell, so a finalizer never meets a borrowed one.
    pub collected: Rc<RefCell<Vec<(RealmId, u32)>>>,
    /// Shared by every realm: they are all the page's own origin or
    /// `about:blank` frames of it, which may reach each other.
    pub security_token: RefCell<Option<v8::Global<v8::Value>>>,
    /// The size the app shows the page at (`ToEngine::Viewport`).
    pub viewport: Cell<Viewport>,
    /// What a binding keeps for the whole page, one value per type
    /// ([`Host::state`]).
    pub state: RefCell<HashMap<TypeId, Rc<dyn Any>>>,
}

impl Host {
    pub fn realm(&self, id: RealmId) -> Ref<'_, Realm> {
        Ref::map(self.realms.borrow(), |r| &r[id.0 as usize])
    }

    pub fn realm_of_document(&self, doc: NodeId) -> Option<RealmId> {
        self.realms
            .borrow()
            .iter()
            .position(|r| r.document == doc)
            .map(|i| RealmId(i as u32))
    }

    pub fn document_of(&self, realm: RealmId) -> NodeId {
        self.realm(realm).document
    }

    /// The realm whose content `frame` (an `<iframe>`) shows.
    pub fn realm_of_frame(&self, frame: NodeId) -> Option<RealmId> {
        self.realms
            .borrow()
            .iter()
            .position(|r| r.frame == Some(frame) && !r.detached)
            .map(|i| RealmId(i as u32))
    }

    pub fn queue_task(&self, realm: RealmId, run: TaskFn) {
        self.tasks.borrow_mut().push_back(Task {
            realm,
            run,
            queued: Instant::now(),
        });
    }

    /// The `[SameObject]` value of `node` for interface `iface`, made by
    /// `make` the first time.
    pub fn same_object(
        &self,
        node: NodeId,
        iface: u16,
        data: impl FnOnce() -> Box<dyn Any>,
    ) -> PlatformRef {
        self.same_object_keyed(node, iface, iface, data)
    }

    /// [`Host::same_object`] for a node with more than one attribute of
    /// one interface (`classList` and `relList`): `key` tells them apart.
    pub fn same_object_keyed(
        &self,
        node: NodeId,
        key: u16,
        iface: u16,
        data: impl FnOnce() -> Box<dyn Any>,
    ) -> PlatformRef {
        if let Some(r) = self.same_object.borrow().get(&(node, key)) {
            return *r;
        }
        let realm = {
            let dom = self.dom.borrow();
            self.realm_of_document(dom.node(node).owner)
        }
        .unwrap_or(RealmId(0));
        let r = self.new_object(realm, iface, data());
        self.same_object.borrow_mut().insert((node, key), r);
        r
    }

    /// Keep `data` as a platform object of interface `iface`.
    pub fn new_object(&self, realm: RealmId, iface: u16, data: Box<dyn Any>) -> PlatformRef {
        let mut objects = self.objects.borrow_mut();
        objects.push(Some(PlatformObject { iface, realm, data }));
        PlatformRef {
            iface,
            id: (objects.len() - 1) as u32,
        }
    }

    pub fn object<T: 'static>(&self, r: PlatformRef) -> Option<Ref<'_, T>> {
        Ref::filter_map(self.objects.borrow(), |o| {
            o.get(r.id as usize)?.as_ref()?.data.downcast_ref::<T>()
        })
        .ok()
    }

    pub fn object_mut<T: 'static>(&self, r: PlatformRef) -> Option<RefMut<'_, T>> {
        RefMut::filter_map(self.objects.borrow_mut(), |o| {
            o.get_mut(r.id as usize)?.as_mut()?.data.downcast_mut::<T>()
        })
        .ok()
    }

    /// Start a request whose events run `handler` in `realm` on the event
    /// loop.
    pub fn fetch(&self, realm: RealmId, request: Request, handler: NetHandler) -> RequestId {
        let wake = self.wake.clone();
        let method = request.method.clone();
        let url = request.url.to_string();
        let id = self.net.start(request, move |e| {
            let _ = wake.send(Wake::Net(e));
        });
        self.requests.borrow_mut().insert(id, (realm, handler));
        let mut d = self.diagnostics.borrow_mut();
        if d.requests.len() < KEEP {
            d.requests.push(RequestLog {
                id: id.0,
                method,
                url,
                status: 0,
            });
        }
        id
    }

    pub fn cancel(&self, id: RequestId) {
        self.net.cancel(id);
        self.requests.borrow_mut().remove(&id);
        if let Some((handled, _)) = self.handling.get()
            && handled == id
        {
            self.handling.set(Some((id, true)));
        }
    }

    /// Free the platform objects whose wrappers V8 collected, unless a new
    /// wrapper has been made for one since.
    pub fn sweep(&self) {
        let freed = std::mem::take(&mut *self.collected.borrow_mut());
        if freed.is_empty() {
            return;
        }
        let mut realms = self.realms.borrow_mut();
        let mut objects = self.objects.borrow_mut();
        let mut listeners = self.listeners.borrow_mut();
        let mut same = self.same_object.borrow_mut();
        for (realm, id) in freed {
            let key = WrapKey::Object(id);
            if let Some(r) = realms.get_mut(realm.0 as usize) {
                match r.wrappers.get(&key) {
                    Some(w) if w.is_alive() => continue,
                    _ => {
                        r.wrappers.remove(&key);
                    }
                }
            }
            if let Some(slot) = objects.get_mut(id as usize) {
                *slot = None;
            }
            listeners.remove(&Target::Object(id));
            same.retain(|_, r| r.id != id);
        }
    }

    /// Free a platform object no script has seen: one made for a dispatch
    /// that no listener received. Only the newest object can be freed this
    /// way, as nothing else can have learned its id.
    pub fn free_unseen(&self, r: PlatformRef) {
        let seen = self
            .realms
            .borrow()
            .iter()
            .any(|realm| realm.wrappers.contains_key(&WrapKey::Object(r.id)));
        let mut objects = self.objects.borrow_mut();
        if !seen && objects.len() == r.id as usize + 1 {
            objects.pop();
        }
    }

    /// The page's one `T`, made the first time it is asked for. A binding
    /// keeps its page-wide state here (observers, storage, timing entries)
    /// instead of in a field of its own; `T` holds its own cells.
    pub fn state<T: Default + 'static>(&self) -> Rc<T> {
        let id = TypeId::of::<T>();
        if let Some(s) = self.state.borrow().get(&id) {
            return s
                .clone()
                .downcast::<T>()
                .expect("state is kept by its type");
        }
        let s = Rc::new(T::default());
        self.state.borrow_mut().insert(id, s.clone());
        s
    }

    /// Drop the page's `T`, if any (state that belongs to a document the
    /// page has left).
    pub fn forget_state<T: 'static>(&self) {
        let gone = self.state.borrow_mut().remove(&TypeId::of::<T>());
        drop(gone);
    }

    /// Milliseconds since the page began (`performance.now()`).
    /// The page's clock, in milliseconds, coarsened to 100 µs as High
    /// Resolution Time asks of a page that is not cross-origin isolated
    /// (and as browsers do): script can tell a finer clock apart.
    pub fn now_ms(&self) -> f64 {
        (self.time_origin.elapsed().as_secs_f64() * 10_000.0).floor() / 10.0
    }

    pub fn send(&self, msg: FromEngine) {
        self.outbox.borrow_mut().push(msg);
    }
}
