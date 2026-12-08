//! A page: one V8 isolate, its realms, the document, and the event loop
//! that runs them.
//!
//! The loop takes one thing at a time, as HTML's event loop does: a task
//! (network progress, a script that finished loading, an input event), then
//! a microtask checkpoint; else a due timer; else, every 16 ms when
//! something asks for it, a rendering opportunity (animation frame
//! callbacks, then the renderer); else it sleeps until the next timer or
//! until another thread wakes it (`Wake`).
//!
//! Loading reads the whole document, then parses it, stopping at each
//! script:
//! classic scripts run in document order, `defer` ones after parsing,
//! `async` and inserted ones when they arrive. Module scripts are not
//! supported and are listed in the diagnostics.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use url::Url;

use crate::bindings::generated as idl;
use crate::dom::{Dom, NodeId, ReadyState};
use crate::events::{self, Target};
use crate::host::{Diagnostics, Host, Realm, RealmId, Task, TimerCallback, Wake};
use crate::html::{DocumentParser, Step};
use crate::js::{self, glue};
use crate::net::{Net, NetEvent, Referrer, Request, RequestId};
use crate::protocol::{FromEngine, ToEngine};
use crate::render::blitz::BlitzRenderer;
use crate::render::{Picture, Renderer, Resource};
use crate::{ump, video};

const FRAME: Duration = Duration::from_millis(16);

pub struct Config {
    /// Run V8 without its JIT (for platforms that forbid it, and to
    /// measure the cost). Only the first page of a process decides.
    pub jitless: bool,
    /// Which documents the page may show: checked for every load and for
    /// where its redirects end. By default only YouTube's embedded player
    /// ([`crate::child::allowed`]).
    pub allow: Box<dyn Fn(&Url) -> bool>,
    /// Layout and paint: Blitz ([`BlitzRenderer`]).
    pub renderer: Box<dyn Renderer>,
    /// Whether pages get Media Source Extensions (`crate::media`): by
    /// default not, and players use their plain media URL.
    pub media: crate::media::MediaMode,
    /// What media sources decode with, and so which codecs a page is
    /// offered. Without (the default), `ircord_web_media::mse::Measure`,
    /// which decodes nothing: for tests and measurements only.
    pub decoders: Option<Rc<dyn ircord_web_media::mse::Decoders>>,
    /// Where `<video>` and `<audio>` play: with a player ([`video::system`]
    /// in the engine the app starts), on it ([`crate::video`]); without
    /// (the default), in the media shell of [`crate::media`], which fetches
    /// and keeps time but decodes nothing.
    pub video: Option<video::Openers>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            jitless: false,
            allow: Box::new(crate::child::allowed),
            renderer: Box::new(BlitzRenderer::new()),
            media: Default::default(),
            decoders: None,
            video: None,
        }
    }
}

struct Deferred {
    node: NodeId,
    source: Option<Result<String, String>>,
}

/// The document load in progress.
#[derive(Default)]
pub struct Loader {
    /// Which navigation this load belongs to; work started for an earlier
    /// one finds a different number and does nothing.
    generation: u64,
    parser: Option<DocumentParser>,
    /// A script the parser waits for.
    blocking: Option<NodeId>,
    deferred: Vec<Deferred>,
    pending_async: u32,
    parsed: bool,
    content_loaded: bool,
    loaded: bool,
}

pub struct Page {
    // Dropped before the isolate.
    host: Rc<Host>,
    wake: Receiver<Wake>,
    waker: Sender<Wake>,
    top: RealmId,
    scanners: HashMap<RequestId, ump::Scanner>,
    last_frame: Instant,
    /// The page as last painted, which the videos go under.
    picture: Option<Picture>,
    composed: Vec<u8>,
    /// Device pixels per CSS pixel, from the app's viewport.
    scale: f32,
    closed: bool,
    isolate: v8::OwnedIsolate,
}

impl Page {
    pub fn new(config: Config) -> anyhow::Result<Self> {
        js::init(config.jitless);
        let net = Arc::new(Net::new()?);
        let (waker, wake) = channel();
        let dom = Rc::new(RefCell::new(Dom::new()));
        let host = Rc::new(Host {
            dom: dom.clone(),
            net,
            templates: RefCell::new(Vec::new()),
            realms: RefCell::new(Vec::new()),
            objects: RefCell::new(Vec::new()),
            tasks: RefCell::new(Default::default()),
            timers: RefCell::new(Default::default()),
            frame_callbacks: RefCell::new(Vec::new()),
            next_frame_callback: Default::default(),
            requests: RefCell::new(HashMap::new()),
            handling: Cell::new(None),
            listeners: RefCell::new(HashMap::new()),
            handlers: RefCell::new(HashMap::new()),
            diagnostics: RefCell::new(Diagnostics::default()),
            wake: waker.clone(),
            renderer: RefCell::new(config.renderer),
            videos: RefCell::new(video::Videos::new(config.video)),
            outbox: RefCell::new(Vec::new()),
            loader: RefCell::new(Loader::default()),
            time_origin: Instant::now(),
            visible: true.into(),
            cursor: Cell::new(crate::protocol::Cursor::Default),
            focused: false.into(),
            current_script: RefCell::new(Vec::new()),
            active_element: Default::default(),
            hovered: Default::default(),
            pointer_capture: Default::default(),
            pointer: Default::default(),
            same_object: RefCell::new(HashMap::new()),
            allow: config.allow,
            timer_nesting: Default::default(),
            collected: Default::default(),
            security_token: RefCell::new(None),
            viewport: Default::default(),
            state: RefCell::new(HashMap::new()),
        });
        let mut isolate = v8::Isolate::new(v8::CreateParams::default());
        isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
        isolate.set_promise_reject_callback(promise_rejected);
        isolate.add_message_listener(uncaught);
        isolate.set_slot(host.clone());
        isolate.set_slot(config.media);
        *host.state::<crate::media::Decoding>().0.borrow_mut() = config.decoders;
        let top = {
            v8::scope!(let scope, &mut isolate);
            let templates = idl::create_templates(scope);
            *host.templates.borrow_mut() = templates;
            // One token for every realm: all frames here are same-origin
            // with each other (`about:blank` children of the player).
            let token: v8::Local<v8::Value> = glue::string(scope, "ircord-web").into();
            *host.security_token.borrow_mut() = Some(v8::Global::new(scope, token));
            let doc = blank_document(&dom);
            create_realm(scope, &host, doc, None, None)
        };
        Ok(Self {
            host,
            wake,
            waker,
            top,
            scanners: HashMap::new(),
            last_frame: Instant::now(),
            picture: None,
            composed: Vec::new(),
            scale: 1.0,
            closed: false,
            isolate,
        })
    }

    /// A sender other threads wake the loop with.
    pub fn waker(&self) -> Sender<Wake> {
        self.waker.clone()
    }

    pub fn host(&self) -> &Rc<Host> {
        &self.host
    }

    pub fn top_realm(&self) -> RealmId {
        self.top
    }

    pub fn document(&self) -> NodeId {
        self.host.document_of(self.top)
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn diagnostics(&self) -> Diagnostics {
        self.host.diagnostics.borrow().clone()
    }

    pub fn take_outbox(&self) -> Vec<FromEngine> {
        std::mem::take(&mut *self.host.outbox.borrow_mut())
    }

    /// Navigate the top level to `url`: a new document in a new realm.
    /// A URL the page may not show (`Config::allow`), or a load that is
    /// redirected to one, ends in `FromEngine::Fallback`.
    pub fn load(&mut self, url: Url) {
        if !(self.host.allow)(&url) {
            self.host.send(FromEngine::Fallback(format!(
                "not a page this engine loads: {url}"
            )));
            return;
        }
        let realm = self.navigate(url.clone());
        let host = self.host.clone();
        let mut request = Request::get(url, Referrer::Embedder);
        request.headers.push((
            "Accept".into(),
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".into(),
        ));
        let body = Rc::new(RefCell::new(Vec::new()));
        let status = Rc::new(std::cell::Cell::new(0u16));
        let generation = host.loader.borrow().generation;
        let me = host.clone();
        let id = Rc::new(std::cell::Cell::new(None));
        let own_id = id.clone();
        let request_id = host.fetch(
            realm,
            request,
            Box::new(move |scope, event| {
                let host = &me;
                if host.loader.borrow().generation != generation {
                    return;
                }
                match event {
                    NetEvent::Head { status: s, url, .. } => {
                        if !(host.allow)(&url) {
                            if let Some(id) = own_id.get() {
                                host.cancel(id);
                            }
                            host.send(FromEngine::Fallback(format!(
                                "the page was redirected off the embed: {url}"
                            )));
                            return;
                        }
                        status.set(s);
                        let doc = host.document_of(realm);
                        if let Some(d) = host.dom.borrow_mut().document_data_mut(doc) {
                            d.url = Some(url);
                        }
                    }
                    NetEvent::Data { bytes, .. } => body.borrow_mut().extend_from_slice(&bytes),
                    NetEvent::Done { .. } => {
                        if !(200..300).contains(&status.get()) {
                            host.send(FromEngine::Fallback(format!(
                                "the page answered {}",
                                status.get()
                            )));
                            return;
                        }
                        let text = String::from_utf8_lossy(&body.borrow()).into_owned();
                        start_parsing(scope, host, realm, &text);
                    }
                    NetEvent::Failed { error, .. } => {
                        host.send(FromEngine::Fallback(format!(
                            "the page did not load: {error}"
                        )));
                    }
                }
            }),
        );
        id.set(Some(request_id));
    }

    /// Navigate the top level to a document at `url` whose HTML is `html`,
    /// without fetching it; its subresources are fetched as usual. For
    /// tests, and for pages the engine makes itself. `Config::allow`
    /// applies as for [`Page::load`].
    pub fn load_html(&mut self, url: Url, html: &str) {
        if !(self.host.allow)(&url) {
            self.host.send(FromEngine::Fallback(format!(
                "not a page this engine loads: {url}"
            )));
            return;
        }
        let realm = self.navigate(url);
        let host = self.host.clone();
        let html = html.to_string();
        let me = host.clone();
        host.queue_task(
            realm,
            Box::new(move |scope| start_parsing(scope, &me, realm, &html)),
        );
    }

    /// Leave the current document and make the realm of the next one at
    /// `url`. Nothing of the page left behind runs again: its realms are
    /// detached, its requests canceled, its timers, frame callbacks and
    /// tasks dropped.
    fn navigate(&mut self, url: Url) -> RealmId {
        let host = self.host.clone();
        for r in host.realms.borrow_mut().iter_mut() {
            r.detached = true;
        }
        crate::bindings::window::navigated(&host);
        let requests: Vec<RequestId> = host.requests.borrow().keys().copied().collect();
        for id in requests {
            host.cancel(id);
        }
        self.scanners.clear();
        host.videos.borrow_mut().clear();
        self.picture = None;
        host.timers.borrow_mut().timers.clear();
        host.frame_callbacks.borrow_mut().clear();
        host.tasks.borrow_mut().clear();
        let generation = host.loader.borrow().generation + 1;
        *host.loader.borrow_mut() = Loader {
            generation,
            ..Loader::default()
        };
        let realm = {
            v8::scope!(let scope, &mut self.isolate);
            let doc = host.dom.borrow_mut().create_document(Some(url));
            create_realm(scope, &host, doc, None, None)
        };
        self.top = realm;
        realm
    }

    /// Run a full garbage collection now and free what it released (for
    /// tests; V8 collects on its own otherwise).
    pub fn collect_garbage(&mut self) {
        self.isolate.low_memory_notification();
        self.host.sweep();
    }

    /// Run script in the top realm and return its result as a string (or
    /// the exception), then run the microtasks it queued.
    pub fn eval(&mut self, source: &str) -> Result<String, String> {
        let realm = self.top;
        self.enter(realm, |scope| {
            let result = {
                v8::tc_scope!(let tc, scope);
                let src = glue::string(tc, source);
                let out = v8::Script::compile(tc, src, None).and_then(|s| s.run(tc));
                match out {
                    Some(v) => Ok(v
                        .to_string(tc)
                        .map(|s| s.to_rust_string_lossy(tc))
                        .unwrap_or_default()),
                    None => {
                        let e = tc.exception();
                        let m = tc.message();
                        Err(e
                            .map(|e| glue::describe_exception(tc, e, m))
                            .unwrap_or_else(|| "terminated".into()))
                    }
                }
            };
            scope.perform_microtask_checkpoint();
            result
        })
    }

    /// Turn the event loop until `deadline` or until the page is closed.
    pub fn run_until(&mut self, deadline: Instant) {
        while !self.closed && Instant::now() < deadline {
            self.turn(deadline);
        }
    }

    /// Run until nothing is left to do now (no task, no due timer) or
    /// `limit` passes; timers due later are left.
    pub fn run_until_idle(&mut self, limit: Duration) {
        let deadline = Instant::now() + limit;
        while !self.closed && Instant::now() < deadline {
            self.drain_wake();
            if !self.step() {
                let busy = !self.host.requests.borrow().is_empty();
                if !busy {
                    return;
                }
                self.wait(deadline.min(Instant::now() + FRAME));
            }
        }
    }

    /// One turn: one thing done, or a wait for the next.
    pub fn turn(&mut self, deadline: Instant) {
        self.drain_wake();
        if !self.step() {
            self.wait(deadline);
        }
    }

    fn wait(&mut self, deadline: Instant) {
        let mut until = deadline;
        if let Some(t) = self.host.timers.borrow().next_due() {
            until = until.min(t);
        }
        if self.wants_frame() {
            until = until.min(self.last_frame + FRAME);
        }
        if let Some(t) = self.host.videos.borrow().next_tick() {
            until = until.min(t);
        }
        let timeout = until.saturating_duration_since(Instant::now());
        match self.wake.recv_timeout(timeout) {
            Ok(w) => self.handle(w),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => self.closed = true,
        }
    }

    fn drain_wake(&mut self) {
        while let Ok(w) = self.wake.try_recv() {
            self.handle(w);
        }
    }

    /// Do one thing; false when there was nothing to do now.
    fn step(&mut self) -> bool {
        self.host.sweep();
        // At most every `video::TICK`; it queues what the players say as
        // tasks, so a busy task queue does not hold the players back.
        video::tick(&self.host, Instant::now());
        // Tasks and due timers take turns by when each became runnable: a
        // timer that came due before the oldest task was queued goes
        // first, so a stream of network tasks (a large script arriving in
        // pieces) does not hold back a `setTimeout(0)`, as in browsers.
        let now = Instant::now();
        let due = {
            let timers = self.host.timers.borrow();
            timers
                .due(now)
                .and_then(|id| timers.timers.get(&id).map(|t| (id, t.due)))
        };
        let oldest = self.host.tasks.borrow().front().map(|t| t.queued);
        if let Some((id, at)) = due
            && oldest.is_none_or(|q| at <= q)
        {
            self.run_timer(id);
            return true;
        }
        let task = self.host.tasks.borrow_mut().pop_front();
        if let Some(task) = task {
            self.run_task(task);
            return true;
        }
        if self.wants_frame() && self.last_frame.elapsed() >= FRAME {
            self.frame();
            return true;
        }
        false
    }

    fn wants_frame(&self) -> bool {
        !self.host.frame_callbacks.borrow().is_empty()
            || self.host.dom.borrow().has_mutations()
            || crate::bindings::resize_observer::pending(&self.host)
            || crate::bindings::intersection_observer::pending(&self.host)
            || self.host.renderer.borrow().needs_frame()
            || self.host.videos.borrow().has_new_picture()
    }

    fn handle(&mut self, w: Wake) {
        match w {
            Wake::Net(event) => self.net_event(event),
            Wake::Control(msg) => self.control(msg),
            Wake::Closed => self.closed = true,
        }
    }

    fn net_event(&mut self, event: NetEvent) {
        let id = event.id();
        match &event {
            NetEvent::Head {
                status, headers, ..
            } => {
                if let Some(r) = self
                    .host
                    .diagnostics
                    .borrow_mut()
                    .requests
                    .iter_mut()
                    .rev()
                    .find(|r| r.id == id.0)
                {
                    r.status = *status;
                }
                // Only answers to requests still wanted: a canceled one's
                // events may still be on their way.
                if is_ump(headers) && self.host.requests.borrow().contains_key(&id) {
                    self.scanners.insert(id, ump::Scanner::default());
                }
            }
            NetEvent::Data { bytes, .. } => {
                if let Some(s) = self.scanners.get_mut(&id) {
                    s.push(bytes);
                    for status in s.take_statuses() {
                        self.host.diagnostics.borrow_mut().protection.push(status);
                        self.host.send(FromEngine::Protection(status as u32));
                    }
                }
            }
            NetEvent::Done { .. } | NetEvent::Failed { .. } => {
                self.scanners.remove(&id);
            }
        }
        // Canceled requests send nothing more: their scanners go.
        let requests = self.host.requests.borrow();
        self.scanners
            .retain(|r, _| *r == id || requests.contains_key(r));
        drop(requests);
        let realm = match self.host.requests.borrow().get(&id) {
            Some((realm, _)) => *realm,
            None => return,
        };
        let host = self.host.clone();
        let finished = matches!(event, NetEvent::Done { .. } | NetEvent::Failed { .. });
        self.host.queue_task(
            realm,
            Box::new(move |scope| {
                let taken = host.requests.borrow_mut().remove(&id);
                if let Some((realm, mut handler)) = taken {
                    host.handling.set(Some((id, false)));
                    handler(scope, event);
                    // A handler may cancel its own request (`Host::cancel`).
                    let canceled = host.handling.take().is_some_and(|(_, c)| c);
                    if !finished && !canceled {
                        host.requests.borrow_mut().insert(id, (realm, handler));
                    }
                }
            }),
        );
    }

    fn control(&mut self, msg: ToEngine) {
        match msg {
            ToEngine::Load(url) => match Url::parse(&url) {
                Ok(u) => self.load(u),
                Err(_) => self.host.send(FromEngine::Fallback(format!(
                    "not a page this engine loads: {url}"
                ))),
            },
            ToEngine::Viewport {
                width,
                height,
                scale,
            } => {
                self.scale = scale;
                self.host.videos.borrow_mut().set_scale(scale);
                let viewport = crate::render::Viewport {
                    width,
                    height,
                    scale,
                };
                self.host.renderer.borrow_mut().set_viewport(viewport);
                if self.host.viewport.replace(viewport) != viewport {
                    crate::bindings::window::resized(&self.host, self.top);
                }
            }
            ToEngine::Quit => self.closed = true,
            other => crate::input::queue(&self.host, self.top, other),
        }
    }

    /// Enter `realm`'s context and run `f`.
    pub fn enter<R>(
        &mut self,
        realm: RealmId,
        f: impl for<'s, 'i> FnOnce(&mut v8::PinScope<'s, 'i>) -> R,
    ) -> R {
        let host = self.host.clone();
        v8::scope!(let scope, &mut self.isolate);
        let ctx = v8::Local::new(scope, &host.realm(realm).context);
        let scope = &mut v8::ContextScope::new(scope, ctx);
        f(scope)
    }

    fn run_task(&mut self, task: Task) {
        if self.host.realm(task.realm).detached {
            return;
        }
        let host = self.host.clone();
        self.enter(task.realm, move |scope| {
            {
                v8::tc_scope!(let tc, scope);
                (task.run)(tc);
                if let Some(e) = tc.exception() {
                    let m = tc.message();
                    let text = glue::describe_exception(tc, e, m);
                    host.diagnostics.borrow_mut().error(text);
                }
            }
            scope.perform_microtask_checkpoint();
        });
    }

    fn run_timer(&mut self, id: i32) {
        let timer = {
            let mut timers = self.host.timers.borrow_mut();
            let Some(t) = timers.timers.get_mut(&id) else {
                return;
            };
            let fire = (t.realm, t.callback.clone(), t.args.clone(), t.nesting);
            // A repeating timer nests one level deeper at every run.
            t.nesting = t.nesting.saturating_add(1);
            match t.repeat {
                Some(every) => {
                    let every = if t.nesting > crate::bindings::window::NESTING_CLAMP {
                        every.max(Duration::from_millis(4))
                    } else {
                        every
                    };
                    t.due = Instant::now() + every;
                }
                None => {
                    timers.timers.remove(&id);
                }
            }
            fire
        };
        let (realm, callback, args, nesting) = timer;
        if self.host.realm(realm).detached {
            return;
        }
        let host = self.host.clone();
        self.host.timer_nesting.set(Some(nesting));
        self.enter(realm, move |scope| {
            {
                v8::tc_scope!(let tc, scope);
                match &*callback {
                    TimerCallback::Function(f) => {
                        let f = v8::Local::new(tc, f);
                        let args: Vec<_> = args.iter().map(|a| v8::Local::new(tc, a)).collect();
                        let this = tc.get_current_context().global(tc);
                        f.call(tc, this.into(), &args);
                    }
                    TimerCallback::Source(src) => {
                        let src = glue::string(tc, src);
                        if let Some(s) = v8::Script::compile(tc, src, None) {
                            s.run(tc);
                        }
                    }
                }
                if let Some(e) = tc.exception() {
                    let m = tc.message();
                    let text = glue::describe_exception(tc, e, m);
                    host.diagnostics.borrow_mut().error(text);
                }
            }
            scope.perform_microtask_checkpoint();
        });
        self.host.timer_nesting.set(None);
    }

    /// A rendering opportunity: animation frame callbacks, then a picture.
    fn frame(&mut self) {
        self.last_frame = Instant::now();
        let callbacks = std::mem::take(&mut *self.host.frame_callbacks.borrow_mut());
        let now = self.host.now_ms();
        for (_, realm, f) in callbacks {
            if self.host.realm(realm).detached {
                continue;
            }
            let host = self.host.clone();
            self.enter(realm, move |scope| {
                {
                    v8::tc_scope!(let tc, scope);
                    let f = v8::Local::new(tc, &f);
                    let t = v8::Number::new(tc, now);
                    let this = tc.get_current_context().global(tc);
                    f.call(tc, this.into(), &[t.into()]);
                    if let Some(e) = tc.exception() {
                        let m = tc.message();
                        let text = glue::describe_exception(tc, e, m);
                        host.diagnostics.borrow_mut().error(text);
                    }
                }
                scope.perform_microtask_checkpoint();
            });
        }
        let doc = self.document();
        let mutations = self.host.dom.borrow_mut().take_mutations();
        let (painted, layers, resources) = {
            let dom = self.host.dom.borrow();
            let mut renderer = self.host.renderer.borrow_mut();
            renderer.update(&dom, doc, &mutations);
            // The style under a still pointer may have changed (`:hover`
            // applied, script): the cursor follows.
            let at = self.host.pointer.borrow().last;
            if let Some((x, y)) = at {
                crate::input::show_cursor(&self.host, renderer.cursor_at(x, y));
            }
            let resources = renderer.take_resource_requests();
            (renderer.paint(&dom), renderer.media_layers(), resources)
        };
        for r in resources {
            self.fetch_resource(r);
        }
        self.present(painted, layers);
        // Then the observers, which read the layout just made; what their
        // callbacks change is drawn at the next frame.
        let top = self.top;
        self.enter(top, |scope| {
            crate::bindings::resize_observer::update(scope);
            crate::bindings::intersection_observer::update(scope);
            scope.perform_microtask_checkpoint();
        });
    }

    /// Send the app the page's picture, with each video's newest picture
    /// under it: when the page was painted again, or a shown video has a
    /// new picture.
    fn present(&mut self, painted: Option<Picture>, layers: Vec<crate::render::MediaLayer>) {
        // Taken whether or not a video is shown, so a hidden one does not
        // keep asking for frames.
        let new_picture = self.host.videos.borrow_mut().take_new_picture();
        let changed = painted.is_some() || (new_picture && !layers.is_empty());
        if let Some(p) = painted {
            self.picture = Some(p);
        }
        if !changed {
            return;
        }
        let Some(page) = &self.picture else {
            return;
        };
        if layers.is_empty() {
            self.host.send(FromEngine::Picture {
                width: page.width,
                height: page.height,
                bgra: page.bgra.clone(),
            });
            return;
        }
        // The videos under the page, through the cut-outs it left.
        let scale = f64::from(self.scale);
        let css = |r: crate::render::Rect| {
            ircord_web_media::Rect::from_css(
                f64::from(r.x),
                f64::from(r.y),
                f64::from(r.width),
                f64::from(r.height),
                scale,
            )
        };
        let mut videos = self.host.videos.borrow_mut();
        for l in &layers {
            let r = css(l.rect);
            videos.set_picture_box(l.node, r.width, r.height);
        }
        let stack: Vec<ircord_web_media::Layer> = layers
            .iter()
            .map(|l| ircord_web_media::Layer {
                frame: videos.picture(l.node),
                rect: css(l.rect),
                visible: css(l.visible),
                background: l.background,
                fit: l.fit,
            })
            .collect();
        ircord_web_media::compose(
            &page.bgra,
            page.width,
            page.height,
            &stack,
            &mut self.composed,
        );
        drop(stack);
        drop(videos);
        self.host.send(FromEngine::Picture {
            width: page.width,
            height: page.height,
            bgra: std::mem::take(&mut self.composed),
        });
    }

    /// Fetch a stylesheet, font or picture the renderer asked for, as the
    /// document would: its own cookies, honest User-Agent, the document as
    /// referrer.
    fn fetch_resource(&mut self, r: crate::render::ResourceRequest) {
        let host = self.host.clone();
        let realm = self.top;
        let referrer = {
            let dom = host.dom.borrow();
            dom.document_data(self.document())
                .and_then(|d| d.url.clone())
                .map_or(Referrer::None, Referrer::Document)
        };
        let mut request = Request::get(r.url, referrer);
        request.headers.push(("Accept".into(), "*/*".into()));
        let id = r.id;
        let mut answer: Option<Resource> = None;
        let mut status = 0u16;
        let me = host.clone();
        host.fetch(
            realm,
            request,
            Box::new(move |_scope, event| {
                let result = match event {
                    NetEvent::Head {
                        status: s,
                        url,
                        headers,
                        ..
                    } => {
                        status = s;
                        let content_type = headers
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                            .map(|(_, v)| v.clone());
                        answer = Some(Resource {
                            url,
                            content_type,
                            body: Vec::new(),
                        });
                        return;
                    }
                    NetEvent::Data { bytes, .. } => {
                        if let Some(a) = &mut answer {
                            a.body.extend_from_slice(&bytes);
                        }
                        return;
                    }
                    NetEvent::Done { .. } if (200..300).contains(&status) => {
                        answer.take().ok_or_else(|| "no answer".to_string())
                    }
                    NetEvent::Done { .. } => Err(format!("answered {status}")),
                    NetEvent::Failed { error, .. } => Err(error),
                };
                me.renderer.borrow_mut().finish_resource(id, result);
            }),
        );
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        // Globals must go before the isolate does.
        self.host.realms.borrow_mut().clear();
        self.host.templates.borrow_mut().clear();
        self.host.listeners.borrow_mut().clear();
        self.host.handlers.borrow_mut().clear();
        self.host.timers.borrow_mut().timers.clear();
        self.host.frame_callbacks.borrow_mut().clear();
        self.host.tasks.borrow_mut().clear();
        self.host.requests.borrow_mut().clear();
        self.host.videos.borrow_mut().clear();
        self.host.objects.borrow_mut().clear();
        *self.host.security_token.borrow_mut() = None;
        let state = std::mem::take(&mut *self.host.state.borrow_mut());
        drop(state);
        self.isolate.remove_slot::<Rc<Host>>();
    }
}

/// Whether an answer is in YouTube's UMP framing, whose parts carry the
/// stream-protection status. Its media URLs also serve plain MP4 (the
/// progressive stream), so the type decides, not the URL.
fn is_ump(headers: &[(String, String)]) -> bool {
    headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("content-type")
            && v.split(';')
                .next()
                .is_some_and(|t| t.trim().eq_ignore_ascii_case("application/vnd.yt-ump"))
    })
}

fn blank_document(dom: &Rc<RefCell<Dom>>) -> NodeId {
    let doc = dom
        .borrow_mut()
        .create_document(Url::parse("about:blank").ok());
    crate::html::parse_inert(dom, doc, "<html><head></head><body></body></html>");
    if let Some(d) = dom.borrow_mut().document_data_mut(doc) {
        d.ready_state = ReadyState::Complete;
    }
    doc
}

/// A new realm whose global is a `Window` showing `document`.
pub fn create_realm(
    scope: &mut v8::PinScope<'_, '_, ()>,
    host: &Rc<Host>,
    document: NodeId,
    parent: Option<RealmId>,
    frame: Option<NodeId>,
) -> RealmId {
    let window = idl::GLOBAL.expect("the WebIDL declares a [Global] interface");
    let template = {
        let templates = host.templates.borrow();
        v8::Local::new(scope, &templates[window as usize])
    };
    let global_template = template.instance_template(scope);
    let ctx = v8::Context::new(
        scope,
        v8::ContextOptions {
            global_template: Some(global_template),
            ..Default::default()
        },
    );
    let id = RealmId(host.realms.borrow().len() as u32);
    ctx.set_slot(Rc::new(id));
    if let Some(token) = host.security_token.borrow().as_ref() {
        let token = v8::Local::new(scope, token);
        ctx.set_security_token(token);
    }
    let scope = &mut v8::ContextScope::new(scope, ctx);
    let global = ctx.global(scope);
    glue::set_fields(scope, global, window, id.0);
    if let Some(inner) = global
        .get_prototype(scope)
        .and_then(|p| v8::Local::<v8::Object>::try_from(p).ok())
        && inner.internal_field_count() >= glue::INTERNAL_FIELDS
    {
        glue::set_fields(scope, inner, window, id.0);
    }
    {
        let templates = host.templates.borrow();
        idl::install(scope, global, &templates);
    }
    crate::media::realm_created(scope, global);
    let realm = Realm {
        context: v8::Global::new(scope, ctx),
        window: v8::Global::new(scope, global),
        document,
        frame,
        parent,
        detached: false,
        wrappers: HashMap::new(),
    };
    host.realms.borrow_mut().push(realm);
    id
}

/// Run `f` in `realm`'s context, entering it when it is not current.
pub fn in_realm<R>(
    scope: &mut v8::PinScope<'_, '_>,
    host: &Host,
    realm: RealmId,
    f: impl for<'s, 'i> FnOnce(&mut v8::PinScope<'s, 'i>) -> R,
) -> R {
    if glue::current_realm(scope) == realm {
        return f(scope);
    }
    let ctx = v8::Local::new(scope, &host.realm(realm).context);
    let scope = &mut v8::ContextScope::new(scope, ctx);
    f(scope)
}

// Parsing and scripts.

/// Parse until a script stops the parser, the input ends or the document
/// is done.
/// Parse `text` as the document of `realm`, running its scripts as they
/// come.
fn start_parsing(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>, realm: RealmId, text: &str) {
    let doc = host.document_of(realm);
    let mut parser = DocumentParser::new(host.dom.clone(), doc);
    parser.push(text);
    parser.end_input();
    host.loader.borrow_mut().parser = Some(parser);
    continue_parsing(scope, host);
}

fn continue_parsing(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>) {
    loop {
        if host.loader.borrow().blocking.is_some() {
            return;
        }
        let Some(mut parser) = host.loader.borrow_mut().parser.take() else {
            return;
        };
        let step = parser.run();
        host.loader.borrow_mut().parser = Some(parser);
        match step {
            Step::Script(node) => {
                connect_frames(scope, host);
                prepare_script(scope, host, node);
                // The parser waits for no one now: run the microtasks this
                // script queued before the next one, as a browser does.
                if host.loader.borrow().blocking.is_none() {
                    scope.perform_microtask_checkpoint();
                }
            }
            Step::NeedInput => return,
            Step::Done => {
                host.loader.borrow_mut().parser = None;
                connect_frames(scope, host);
                finish_parsing(scope, host);
                return;
            }
        }
    }
}

fn top_document(host: &Host) -> Option<(RealmId, NodeId)> {
    // The top realm is the last one without a parent.
    host.realms
        .borrow()
        .iter()
        .enumerate()
        .rev()
        .find(|(_, r)| r.parent.is_none())
        .map(|(i, r)| (RealmId(i as u32), r.document))
}

fn finish_parsing(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>) {
    let Some((_, doc)) = top_document(host) else {
        return;
    };
    host.loader.borrow_mut().parsed = true;
    if let Some(d) = host.dom.borrow_mut().document_data_mut(doc) {
        d.ready_state = ReadyState::Interactive;
    }
    run_deferred(scope, host);
}

/// Run the deferred scripts in order as far as they have arrived; when all
/// have run, `DOMContentLoaded`.
fn run_deferred(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>) {
    if !host.loader.borrow().parsed {
        return;
    }
    loop {
        let next = {
            let mut l = host.loader.borrow_mut();
            match l.deferred.first() {
                Some(d) if d.source.is_some() => Some(l.deferred.remove(0)),
                Some(_) => return,
                None => None,
            }
        };
        match next {
            Some(Deferred { node, source }) => {
                finish_script(scope, host, node, source.unwrap());
                scope.perform_microtask_checkpoint();
            }
            None => break,
        }
    }
    let first = {
        let mut l = host.loader.borrow_mut();
        !std::mem::replace(&mut l.content_loaded, true)
    };
    if first && let Some((_, doc)) = top_document(host) {
        events::fire(scope, Target::Node(doc), "DOMContentLoaded", true, false);
    }
    maybe_loaded(scope, host);
}

fn maybe_loaded(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>) {
    {
        let l = host.loader.borrow();
        if !l.content_loaded || l.pending_async > 0 || l.loaded {
            return;
        }
    }
    host.loader.borrow_mut().loaded = true;
    let Some((realm, doc)) = top_document(host) else {
        return;
    };
    if let Some(d) = host.dom.borrow_mut().document_data_mut(doc) {
        d.ready_state = ReadyState::Complete;
    }
    in_realm(scope, host, realm, |scope| {
        events::fire(scope, Target::Window(realm), "load", false, false);
    });
}

fn is_classic(ty: Option<&str>, language: Option<&str>) -> Option<bool> {
    // `Some(true)` classic, `Some(false)` module, `None` not a script.
    let ty = match ty {
        None => match language {
            None | Some("") => return Some(true),
            Some(l) => format!("text/{}", l.to_ascii_lowercase()),
        },
        Some(t) if t.trim().is_empty() => return Some(true),
        Some(t) => t.trim().to_ascii_lowercase(),
    };
    if ty == "module" {
        return Some(false);
    }
    const JS: &[&str] = &[
        "application/ecmascript",
        "application/javascript",
        "application/x-ecmascript",
        "application/x-javascript",
        "text/ecmascript",
        "text/javascript",
        "text/javascript1.0",
        "text/javascript1.1",
        "text/javascript1.2",
        "text/javascript1.3",
        "text/javascript1.4",
        "text/javascript1.5",
        "text/jscript",
        "text/livescript",
        "text/x-ecmascript",
        "text/x-javascript",
    ];
    JS.contains(&ty.as_str()).then_some(true)
}

/// HTML's "prepare the script element", for classic scripts.
pub fn prepare_script(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>, node: NodeId) {
    let (parser_inserted, ty, language, src, is_async, defer, owner) = {
        let dom = host.dom.borrow();
        let n = dom.node(node);
        let Some(e) = n.element() else { return };
        if e.script_started || !dom.is_connected(node) {
            return;
        }
        (
            e.parser_inserted,
            dom.attribute(node, "type").map(str::to_string),
            dom.attribute(node, "language").map(str::to_string),
            dom.attribute(node, "src").map(str::to_string),
            dom.has_attribute(node, "async"),
            dom.has_attribute(node, "defer"),
            n.owner,
        )
    };
    match is_classic(ty.as_deref(), language.as_deref()) {
        None => return,
        Some(false) => {
            host.diagnostics
                .borrow_mut()
                .skipped(format!("module script {}", src.unwrap_or_default()));
            return;
        }
        Some(true) => {}
    }
    if let Some(e) = host.dom.borrow_mut().element_mut(node) {
        e.script_started = true;
    }
    let Some(realm) = host.realm_of_document(owner) else {
        return;
    };
    let base = host
        .dom
        .borrow()
        .document_data(owner)
        .and_then(|d| d.url.clone());
    let Some(src) = src else {
        let text = host.dom.borrow().child_text(node);
        in_realm(scope, host, realm, |scope| {
            execute(
                scope,
                &glue::host(scope),
                node,
                &text,
                base.as_ref().map(Url::as_str).unwrap_or(""),
            );
        });
        return;
    };
    let url = match base
        .as_ref()
        .map_or_else(|| Url::parse(&src), |b| b.join(&src))
    {
        Ok(u) if !src.trim().is_empty() => u,
        _ => {
            let host = host.clone();
            host.clone().queue_task(
                realm,
                Box::new(move |scope| {
                    events::fire(scope, Target::Node(node), "error", false, false);
                    let _ = host;
                }),
            );
            return;
        }
    };
    enum Kind {
        Blocking,
        Deferred,
        Async,
    }
    let kind = if parser_inserted && !is_async {
        if defer {
            Kind::Deferred
        } else {
            Kind::Blocking
        }
    } else {
        Kind::Async
    };
    match kind {
        Kind::Blocking => host.loader.borrow_mut().blocking = Some(node),
        Kind::Deferred => host
            .loader
            .borrow_mut()
            .deferred
            .push(Deferred { node, source: None }),
        Kind::Async => host.loader.borrow_mut().pending_async += 1,
    }
    let mut request = Request::get(
        url.clone(),
        base.clone().map_or(Referrer::None, Referrer::Document),
    );
    request.headers.push(("Accept".into(), "*/*".into()));
    let body = Rc::new(RefCell::new(Vec::new()));
    let status = Rc::new(std::cell::Cell::new(0u16));
    let me = host.clone();
    let generation = host.loader.borrow().generation;
    host.fetch(
        realm,
        request,
        Box::new(move |scope, event| {
            if me.loader.borrow().generation != generation {
                return;
            }
            let source = match event {
                NetEvent::Head { status: s, .. } => {
                    status.set(s);
                    return;
                }
                NetEvent::Data { bytes, .. } => {
                    body.borrow_mut().extend_from_slice(&bytes);
                    return;
                }
                NetEvent::Done { .. } if (200..300).contains(&status.get()) => {
                    Ok(String::from_utf8_lossy(&body.borrow()).into_owned())
                }
                NetEvent::Done { .. } => Err(format!("{url} answered {}", status.get())),
                NetEvent::Failed { error, .. } => Err(format!("{url}: {error}")),
            };
            let host = &me;
            match kind {
                Kind::Blocking => {
                    finish_script(scope, host, node, source);
                    host.loader.borrow_mut().blocking = None;
                    scope.perform_microtask_checkpoint();
                    continue_parsing(scope, host);
                }
                Kind::Deferred => {
                    if let Some(d) = host
                        .loader
                        .borrow_mut()
                        .deferred
                        .iter_mut()
                        .find(|d| d.node == node)
                    {
                        d.source = Some(source);
                    }
                    run_deferred(scope, host);
                }
                Kind::Async => {
                    finish_script(scope, host, node, source);
                    {
                        let mut l = host.loader.borrow_mut();
                        l.pending_async = l.pending_async.saturating_sub(1);
                    }
                    maybe_loaded(scope, host);
                }
            }
        }),
    );
}

/// Run a fetched script and fire `load` at its element, or `error` when it
/// did not arrive.
fn finish_script(
    scope: &mut v8::PinScope<'_, '_>,
    host: &Rc<Host>,
    node: NodeId,
    source: Result<String, String>,
) {
    match source {
        Ok(text) => {
            let url = host
                .dom
                .borrow()
                .attribute(node, "src")
                .unwrap_or("")
                .to_string();
            let base = {
                let dom = host.dom.borrow();
                dom.document_data(dom.node(node).owner)
                    .and_then(|d| d.url.clone())
            };
            let url = base
                .and_then(|b| b.join(&url).ok())
                .map(|u| u.to_string())
                .unwrap_or(url);
            execute(scope, host, node, &text, &url);
            events::fire(scope, Target::Node(node), "load", false, false);
        }
        Err(e) => {
            host.diagnostics.borrow_mut().scripts_failed += 1;
            host.diagnostics
                .borrow_mut()
                .error(format!("script did not load: {e}"));
            events::fire(scope, Target::Node(node), "error", false, false);
        }
    }
}

/// Compile and run a classic script with `document.currentScript` set.
fn execute(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>, node: NodeId, text: &str, url: &str) {
    host.current_script.borrow_mut().push(node);
    {
        v8::tc_scope!(let tc, scope);
        let src = glue::string(tc, text);
        let name = glue::string(tc, url);
        let origin = v8::ScriptOrigin::new(
            tc,
            name.into(),
            0,
            0,
            false,
            0,
            None,
            false,
            false,
            false,
            None,
        );
        let ran = v8::Script::compile(tc, src, Some(&origin)).and_then(|s| s.run(tc));
        let mut d = host.diagnostics.borrow_mut();
        if ran.is_some() {
            d.scripts_run += 1;
        } else {
            d.scripts_failed += 1;
            drop(d);
            if let Some(e) = tc.exception() {
                let m = tc.message();
                let text = glue::describe_exception(tc, e, m);
                host.diagnostics.borrow_mut().error(text);
            }
        }
    }
    host.current_script.borrow_mut().pop();
}

/// After nodes were inserted by script: run the scripts among them and give
/// new frames their realms.
pub fn inserted(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>, nodes: &[NodeId]) {
    let scripts: Vec<NodeId> = {
        let dom = host.dom.borrow();
        nodes
            .iter()
            .filter(|n| dom.is_connected(**n))
            .flat_map(|n| dom.descendants(*n).collect::<Vec<_>>())
            .filter(|n| dom.node(*n).html_name() == Some("script"))
            .collect()
    };
    connect_frames(scope, host);
    for s in scripts {
        prepare_script(scope, host, s);
    }
}

/// After nodes were removed: frames that left the document lose their
/// realms.
pub fn removed(host: &Host) {
    let dom = host.dom.borrow();
    // HTML's focus fixup: a focused element taken out of the document
    // leaves the focus with the document, without any events.
    if host
        .active_element
        .get()
        .is_some_and(|a| !dom.is_connected(a))
    {
        host.active_element.set(None);
    }
    for r in host.realms.borrow_mut().iter_mut() {
        if let Some(f) = r.frame
            && !r.detached
            && !dom.is_connected(f)
        {
            r.detached = true;
        }
    }
}

/// Give each `<iframe>` in a document a realm showing `about:blank`. Other
/// frame URLs are not loaded; they are listed in the diagnostics.
fn connect_frames(scope: &mut v8::PinScope<'_, '_>, host: &Rc<Host>) {
    let frames: Vec<(NodeId, NodeId, Option<String>)> = {
        let dom = host.dom.borrow();
        let realms = host.realms.borrow();
        realms
            .iter()
            .filter(|r| !r.detached)
            .flat_map(|r| {
                dom.descendants(r.document)
                    .filter(|n| dom.node(*n).html_name() == Some("iframe"))
                    .map(|n| {
                        (
                            n,
                            dom.node(n).owner,
                            dom.attribute(n, "src").map(str::to_string),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    for (frame, owner, src) in frames {
        if host.realm_of_frame(frame).is_some() {
            continue;
        }
        let parent = host.realm_of_document(owner);
        if let Some(src) = src.filter(|s| !s.is_empty() && s != "about:blank") {
            host.diagnostics
                .borrow_mut()
                .skipped(format!("frame not loaded: {src}"));
        }
        let doc = blank_document(&host.dom);
        create_realm(scope, host, doc, parent, Some(frame));
        if let Some(parent) = parent {
            host.queue_task(
                parent,
                Box::new(move |scope| {
                    events::fire(scope, Target::Node(frame), "load", false, false);
                }),
            );
        }
    }
}

extern "C" fn promise_rejected(msg: v8::PromiseRejectMessage) {
    if msg.get_event() != v8::PromiseRejectEvent::PromiseRejectWithNoHandler {
        return;
    }
    v8::callback_scope!(unsafe scope, &msg);
    let text = msg
        .get_value()
        .and_then(|v| v.to_string(scope))
        .map(|s| s.to_rust_string_lossy(scope))
        .unwrap_or_else(|| "(no value)".into());
    let host = glue::host(scope);
    let mut d = host.diagnostics.borrow_mut();
    if d.rejections.len() < 500 {
        d.rejections.push(text);
    }
}

extern "C" fn uncaught(message: v8::Local<v8::Message>, exception: v8::Local<v8::Value>) {
    v8::callback_scope!(unsafe scope, message);
    let text = glue::describe_exception(scope, exception, Some(message));
    glue::host(scope).diagnostics.borrow_mut().error(text);
}
