//! `<video>` and `<audio>` on the system's player: the page side of
//! `ircord-web-media`.
//!
//! A page made with `Config::video` set (the engine the app starts, see
//! `child.rs`) plays its media here; without it the media shell of
//! [`crate::media`] keeps time and decodes nothing. On the path without
//! Media Source Extensions the player sets `video.src` to an ordinary
//! progressive file, which the system's own player plays
//! (`ircord_platform::video`: the `ircord-video` GStreamer helper on Linux).
//! The `HTMLMediaElement` binding (`bindings/html_media_element.rs`) gives
//! each element one [`ircord_web_media::MediaElement`], made on first use
//! with [`with`], read with [`read`], and played with [`play`]. The event
//! loop ticks every element ([`tick`], about 30 times a second while any
//! exists): the events it returns fire at the element as plain,
//! non-bubbling events, and the `play()` promises settle. The newest
//! picture of each `<video>` goes under the page picture (`Page::frame`,
//! through [`ircord_web_media::compose::compose`]) where the renderer left
//! the element's cut-out. An element taken out of its document is paused,
//! as HTML says.
//!
//! The requests the system player makes carry what the engine's own would:
//! its User-Agent ([`crate::net::user_agent`]), the document as referrer
//! under its policy, and the jar's cookies for the address
//! ([`crate::net::Net::request_cookie`]), asked again for every redirect.
//! Only the Linux player takes these: on macOS and Windows
//! `ircord_platform::video::open_with` refuses a request with headers, so
//! there every element ends in the card.
//!
//! The card is the answer to anything that cannot play honestly: where
//! this system has no player ([`system`] found none when the engine
//! started), the first element the page sets up asks the app for it
//! (`FromEngine::Fallback`); so does the first `error` of any element,
//! even one a player would recover from by trying another source. A page
//! that is not shown has its media paused: its players ([`pause_all`]) and
//! the elements that play here (`crate::media::pause_all`).

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ircord_web_media::{Frame, Headers, MediaElement, Opener, Requests, System, Task};
use url::Url;

use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::host::{Host, RealmId};
use crate::js::glue;
use crate::net::{Net, referrer_for, user_agent};
use crate::protocol::FromEngine;

/// How often elements are ticked: about every video frame at 30 per second.
pub const TICK: Duration = Duration::from_millis(33);

/// Makes the player for each new element; `Err` says why this system has
/// none, and the page falls back to the card.
pub type Openers = Rc<dyn Fn() -> Result<Box<dyn Opener>, String>>;

/// The system's player, if `ircord_platform::video::probe` says it plays.
/// Probes now, once (on Linux it runs the helper, which can take seconds):
/// call it before the page's event loop runs, as `child.rs` does.
pub fn system() -> Openers {
    let probe = match ircord_platform::video::probe() {
        ircord_platform::video::Probe::Ready => Ok(()),
        ircord_platform::video::Probe::Off => Err("this system plays no video here".to_string()),
        ircord_platform::video::Probe::Missing(parts) => Err(format!(
            "the system's video player lacks {}",
            parts
                .iter()
                .map(|p| format!("{p:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    };
    Rc::new(move || probe.clone().map(|()| Box::new(System) as Box<dyn Opener>))
}

/// An element that plays a media source (`crate::media`): its decoder's
/// newest picture.
#[derive(Default)]
struct Decoded {
    frame: Option<Frame>,
}

struct Entry {
    realm: RealmId,
    element: MediaElement,
    /// The newest picture, and whether it is newer than the last composed.
    frame: Option<Frame>,
    /// The natural size the renderer was told.
    sized: (u32, u32),
}

/// The page's media elements that have a player.
pub struct Videos {
    /// `None`: the page plays nothing here (the media shell instead).
    openers: Option<Openers>,
    /// Device pixels per CSS pixel, for the first picture box.
    scale: f32,
    elements: BTreeMap<NodeId, Entry>,
    decoded: BTreeMap<NodeId, Decoded>,
    promises: HashMap<u64, v8::Global<v8::PromiseResolver>>,
    next_promise: u64,
    last_tick: Option<Instant>,
    /// A picture arrived since the last frame.
    new_picture: bool,
    /// The page already asked for the card.
    gave_up: bool,
}

impl Videos {
    pub fn new(openers: Option<Openers>) -> Self {
        Self {
            openers,
            scale: 1.0,
            elements: BTreeMap::new(),
            decoded: BTreeMap::new(),
            promises: HashMap::new(),
            next_promise: 0,
            last_tick: None,
            new_picture: false,
            gave_up: false,
        }
    }

    /// Whether the page's media play here rather than in the shell.
    pub fn plays(&self) -> bool {
        self.openers.is_some()
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
    }

    /// When the next tick is due, while there are elements to tick.
    pub fn next_tick(&self) -> Option<Instant> {
        if self.elements.is_empty() && self.decoded.is_empty() {
            return None;
        }
        Some(self.last_tick.map_or_else(Instant::now, |t| t + TICK))
    }

    /// A picture arrived since the last [`Videos::take_new_picture`].
    pub fn has_new_picture(&self) -> bool {
        self.new_picture
    }

    /// Whether a picture arrived since the last call; a frame takes it
    /// whether or not the element is shown.
    pub fn take_new_picture(&mut self) -> bool {
        std::mem::take(&mut self.new_picture)
    }

    /// The newest picture of `node`, for composing.
    pub fn picture(&self, node: NodeId) -> Option<&Frame> {
        match self.elements.get(&node) {
            Some(e) => e.frame.as_ref(),
            None => self.decoded.get(&node)?.frame.as_ref(),
        }
    }

    /// `node` plays a media source: its decoder's pictures are taken at
    /// each tick.
    pub fn expect_pictures(&mut self, node: NodeId) {
        self.decoded.insert(node, Decoded::default());
    }

    /// `node` no longer plays a media source.
    pub fn forget_picture(&mut self, node: NodeId) {
        self.decoded.remove(&node);
    }

    /// Ask each element's player for pictures at most this big, in device
    /// pixels: the element's box.
    pub fn set_picture_box(&mut self, node: NodeId, width: u32, height: u32) {
        if let Some(e) = self.elements.get_mut(&node) {
            e.element.set_picture_box(width.max(1), height.max(1));
        }
    }

    /// Stop every player and forget the elements (a new document, or the
    /// page closing). Pending `play()` promises are dropped with the
    /// document.
    pub fn clear(&mut self) {
        self.elements.clear();
        self.decoded.clear();
        self.promises.clear();
        self.new_picture = false;
    }
}

/// What a request for a video carries: the engine's identity, the document
/// as referrer, and the jar's cookies for the address.
struct PageRequests {
    net: Arc<Net>,
    document: Option<Url>,
}

impl Requests for PageRequests {
    fn media_headers(&self, url: &Url) -> Headers {
        Headers {
            user_agent: Some(user_agent()),
            referer: self.document.as_ref().and_then(|d| referrer_for(d, url)),
            cookie: self.net.request_cookie(url),
        }
    }
}

/// Ask the app for the card, once: this page cannot play its media.
pub fn give_up(host: &Host, reason: String) {
    let mut videos = host.videos.borrow_mut();
    if !std::mem::replace(&mut videos.gave_up, true) {
        drop(videos);
        host.send(FromEngine::Fallback(reason));
    }
}

/// Run `f` on `node`'s media element, made on first use. `None` when the
/// page plays nothing here, or this system cannot play: the app has then
/// been asked for the card.
pub fn with<R>(host: &Host, node: NodeId, f: impl FnOnce(&mut MediaElement) -> R) -> Option<R> {
    let mut videos = host.videos.borrow_mut();
    if !videos.elements.contains_key(&node) {
        let openers = videos.openers.clone()?;
        if videos.gave_up {
            return None;
        }
        let opener = match openers() {
            Ok(o) => o,
            Err(reason) => {
                drop(videos);
                give_up(host, reason);
                return None;
            }
        };
        let (realm, document) = {
            let dom = host.dom.borrow();
            let owner = dom.node(node).owner;
            (
                host.realm_of_document(owner)?,
                dom.document_data(owner).and_then(|d| d.url.clone()),
            )
        };
        let requests = PageRequests {
            net: host.net.clone(),
            document,
        };
        // Pictures at most as big as the element is drawn, in device
        // pixels; the frame keeps that up to date for later loads.
        let scale = videos.scale;
        let picture_box = host
            .renderer
            .borrow()
            .border_box(&host.dom.borrow(), node)
            .map(|r| {
                (
                    (r.width * scale).ceil() as u32,
                    (r.height * scale).ceil() as u32,
                )
            })
            .filter(|(w, h)| *w > 1 && *h > 1)
            .unwrap_or((640, 360));
        let element = MediaElement::new(opener, Box::new(requests), picture_box);
        videos.elements.insert(
            node,
            Entry {
                realm,
                element,
                frame: None,
                sized: (0, 0),
            },
        );
    }
    let entry = videos.elements.get_mut(&node)?;
    Some(f(&mut entry.element))
}

/// Stop `node`'s player and forget it: the element plays a media source
/// now, in `crate::media`.
pub fn forget(host: &Host, node: NodeId) {
    host.videos.borrow_mut().elements.remove(&node);
}

/// Read `node`'s media element, if it has one yet.
pub fn read<R>(host: &Host, node: NodeId, f: impl FnOnce(&MediaElement) -> R) -> Option<R> {
    host.videos
        .borrow()
        .elements
        .get(&node)
        .map(|e| f(&e.element))
}

/// `play()`: the promise it returns settles as the element's player gets
/// going or fails. `None` when the element has no player (see [`with`]).
pub fn play<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    host: &Host,
    node: NodeId,
) -> Option<v8::Local<'s, v8::Promise>> {
    let resolver = v8::PromiseResolver::new(scope)?;
    let promise = resolver.get_promise(scope);
    let number = {
        let mut videos = host.videos.borrow_mut();
        videos.next_promise += 1;
        let n = videos.next_promise;
        videos.promises.insert(n, v8::Global::new(scope, resolver));
        n
    };
    match with(host, node, |e| e.play(number)) {
        Some(()) => Some(promise),
        None => {
            host.videos.borrow_mut().promises.remove(&number);
            None
        }
    }
}

/// Pause every video, as when the page is not shown.
pub fn pause_all(host: &Host) {
    for e in host.videos.borrow_mut().elements.values_mut() {
        if !e.element.paused() {
            e.element.pause();
        }
    }
}

/// Poll every player, if a tick is due: queue the events and promise
/// settlements it returns as tasks, keep the newest pictures and tell the
/// renderer each video's natural size.
pub fn tick(host: &Rc<Host>, now: Instant) {
    let mut work = Vec::new();
    let mut sizes = Vec::new();
    let mut failed = None;
    {
        let mut videos = host.videos.borrow_mut();
        let idle = videos.elements.is_empty() && videos.decoded.is_empty();
        if idle || videos.last_tick.is_some_and(|t| now < t + TICK) {
            return;
        }
        videos.last_tick = Some(now);
        if !videos.decoded.is_empty() {
            drop(videos);
            let pictures = crate::media::pictures(host);
            videos = host.videos.borrow_mut();
            for (node, frame) in pictures {
                if let Some(d) = videos.decoded.get_mut(&node) {
                    d.frame = Some(frame);
                    videos.new_picture = true;
                }
            }
        }
        let mut new_picture = false;
        let dom = host.dom.borrow();
        for (node, e) in videos.elements.iter_mut() {
            // Taken out of its document: HTML's internal pause steps.
            if !e.element.paused() && !dom.is_connected(*node) {
                e.element.pause();
            }
            for task in e.element.tick(now) {
                if task == Task::Fire(ircord_web_media::Event::Error) && failed.is_none() {
                    failed = Some(
                        e.element
                            .error()
                            .map(|m| m.message.clone())
                            .unwrap_or_else(|| "the video did not play".into()),
                    );
                }
                work.push((e.realm, *node, task));
            }
            let after = e.frame.as_ref().map_or(0, |f| f.serial);
            if let Some(f) = e.element.picture(after) {
                e.frame = Some(f);
                new_picture = true;
            }
            let natural = (e.element.video_width(), e.element.video_height());
            if natural.0 > 0 && natural.1 > 0 && natural != e.sized {
                e.sized = natural;
                sizes.push((*node, natural));
            }
        }
        videos.new_picture |= new_picture;
    }
    for (node, (w, h)) in sizes {
        host.renderer.borrow_mut().set_media_size(node, w, h);
    }
    for (realm, node, task) in work {
        let me = host.clone();
        host.queue_task(realm, Box::new(move |scope| settle(scope, &me, node, task)));
    }
    if let Some(reason) = failed {
        // A player that shows an error instead of the video is no player:
        // the app shows the card.
        give_up(host, format!("the video did not play: {reason}"));
    }
}

fn settle(scope: &mut v8::PinScope<'_, '_>, host: &Host, node: NodeId, task: Task) {
    match task {
        Task::Fire(event) => {
            events::fire(scope, Target::Node(node), event.name(), false, false);
        }
        Task::Resolve(n) => {
            let resolver = host.videos.borrow_mut().promises.remove(&n);
            if let Some(r) = resolver {
                let r = v8::Local::new(scope, &r);
                let undefined = v8::undefined(scope);
                r.resolve(scope, undefined.into());
            }
        }
        Task::Reject(n, why) => {
            let resolver = host.videos.borrow_mut().promises.remove(&n);
            if let Some(r) = resolver {
                let r = v8::Local::new(scope, &r);
                let error = dom_exception(scope, why.name());
                r.reject(scope, error);
            }
        }
    }
}

/// `new DOMException(message, name)` in the current realm.
fn dom_exception<'s>(scope: &mut v8::PinScope<'s, '_>, name: &str) -> v8::Local<'s, v8::Value> {
    let message = glue::string(scope, &format!("The media element says {name}"));
    let name_value = glue::string(scope, name);
    let global = scope.get_current_context().global(scope);
    let key = glue::string(scope, "DOMException");
    global
        .get(scope, key.into())
        .and_then(|c| v8::Local::<v8::Function>::try_from(c).ok())
        .and_then(|c| c.new_instance(scope, &[message.into(), name_value.into()]))
        .map(Into::into)
        .unwrap_or_else(|| message.into())
}
