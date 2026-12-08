//! The media element shell and Media Source Extensions.
//!
//! Without a media source the shell decodes nothing. A `<video>` here
//! does what a page can see a media element do: it fetches what it is
//! given, as a browser would (in ranges, a little ahead of the playback
//! position), reads the movie's duration and picture size from the MP4
//! header ([`mp4`]), and keeps time while it plays, with the events and
//! states of HTML's media elements. The bytes are counted
//! (`Diagnostics::media_bytes`) and dropped; where the page has the
//! system's player (`crate::video`), plain URLs play there instead.
//!
//! An element plays only while its page is shown and it is in its
//! document ([`pause_all`], and HTML's internal pause steps in the clock).
//!
//! Media Source Extensions are there only in [`MediaMode::Adaptive`]: the
//! page gets a `MediaSource`, and YouTube's player its adaptive streams.
//! Its source buffers run the specification's algorithms of
//! `ircord_web_media::mse` on fragmented MP4 and WebM, and an element
//! playing a media source plays through a [`Decoder`] ([`Feed`] hands it
//! the frames around the position; its clock is the element's). Which
//! codecs a page is offered is what the page's [`Decoders`] decode
//! (`Config::decoders`); without any, [`Measure`] decodes nothing and only
//! keeps time, for tests and the attestation measurement. Without
//! `Adaptive` (the default) the page sees no `MediaSource`, and YouTube's
//! player uses its progressive stream.
//!
//! The formats the shell says it plays without a media source are ones it
//! can name honestly: the H.264 and AAC MP4 the app's video layer plays.

pub mod mp4;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use ircord_web_media::mse::{self, CodecQuery, Decoders, Feed, Measure, Mime};
use url::Url;

use crate::bindings::generated::iface;
use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::fetch::{self, Answer, Credentials, Outgoing};
use crate::host::{Host, RealmId};
use crate::js::glue::{self, PlatformRef, Scope};
use crate::net::RequestId;

/// Whether pages get a `MediaSource`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaMode {
    /// No Media Source Extensions: players use a plain media URL.
    #[default]
    Plain,
    /// Media Source Extensions, on the page's decoders: players take their
    /// adaptive streams.
    Adaptive,
}

/// The decoders the engine the app starts plays media sources with.
///
/// STUB(C2): stream C2 (software decoding, `yt-engine-c2`) provides them,
/// as an `ircord_web_media::mse::Decoders`; until it lands there are none,
/// and the engine offers no Media Source Extensions (the player keeps its
/// plain media URL), since offering codecs it cannot decode would not be
/// honest. C2 replaces this body.
pub fn system_decoders() -> Option<Rc<dyn Decoders>> {
    None
}

/// What media sources decode with
/// (`Config::decoders`).
#[derive(Default)]
pub struct Decoding(pub RefCell<Option<Rc<dyn Decoders>>>);

/// The page's decoders; without any, [`Measure`], which decodes nothing.
pub fn decoders(host: &Host) -> Rc<dyn Decoders> {
    let d = host.state::<Decoding>().0.borrow().clone();
    d.unwrap_or_else(|| Rc::new(Measure::default()))
}

pub fn mode(scope: &mut Scope<'_, '_>) -> MediaMode {
    scope.get_slot::<MediaMode>().copied().unwrap_or_default()
}

/// A new realm: without [`MediaMode::Adaptive`] its global has no
/// Media Source Extensions.
pub fn realm_created(scope: &mut v8::PinScope<'_, '_>, global: v8::Local<v8::Object>) {
    if mode(scope) == MediaMode::Adaptive {
        return;
    }
    for name in ["MediaSource", "SourceBuffer", "SourceBufferList"] {
        let k = glue::name(scope, name);
        global.delete(scope, k.into());
    }
}

pub const NETWORK_EMPTY: u16 = 0;
pub const NETWORK_IDLE: u16 = 1;
pub const NETWORK_LOADING: u16 = 2;
pub const NETWORK_NO_SOURCE: u16 = 3;

pub const HAVE_NOTHING: u16 = 0;
pub const HAVE_METADATA: u16 = 1;
pub const HAVE_CURRENT_DATA: u16 = 2;
pub const HAVE_FUTURE_DATA: u16 = 3;
pub const HAVE_ENOUGH_DATA: u16 = 4;

/// How far ahead of the position a progressive stream is fetched.
const AHEAD: f64 = 30.0;
/// The size of one range request of a progressive stream.
const CHUNK: u64 = 2 << 20;
/// How much of a progressive stream may go by before its movie header
/// must have come.
const HEADER_LIMIT: u64 = 8 << 20;
/// How often a playing element's clock is looked at.
const TICK: Duration = Duration::from_millis(250);

pub struct Progressive {
    pub url: Url,
    pub total: Option<u64>,
    /// The bytes fetched: `start..end` of the resource.
    pub start: u64,
    pub end: u64,
    pub request: Option<RequestId>,
    pub reader: mp4::Reader,
    pub credentials: Credentials,
    /// Fetched as a CORS request (a `crossorigin` attribute).
    pub cors: bool,
    pub failed: bool,
    /// Bumped when the fetching starts over elsewhere: answers to an older
    /// range find a different number.
    pub epoch: u32,
}

pub enum Source {
    None,
    Progressive(Box<Progressive>),
    /// An attached media source, kept alive while it is.
    MediaSource(PlatformRef, v8::Global<v8::Object>),
}

pub struct Element {
    pub network: u16,
    pub ready: u16,
    pub paused: bool,
    pub seeking: bool,
    pub time: f64,
    pub duration: f64,
    pub ended: bool,
    pub error: Option<(u16, String)>,
    pub rate: f64,
    pub default_rate: f64,
    pub volume: f64,
    pub muted: bool,
    pub preserves_pitch: bool,
    pub current_src: String,
    pub source: Source,
    pub src_object: Option<v8::Global<v8::Value>>,
    /// Bumped at every load: work for an older one finds a different
    /// number.
    pub generation: u32,
    pub play_promises: Vec<v8::Global<v8::PromiseResolver>>,
    pub size: (u32, u32),
    pub played: Vec<(f64, f64)>,
    /// When the clock last moved, in page milliseconds.
    pub last_tick: Option<f64>,
    pub last_progress: f64,
    pub autoplaying: bool,
    /// The decoder an attached media source plays through.
    pub feed: Option<Feed>,
    /// The serial of the last picture taken from it.
    pub picture: u64,
    /// It plays here though the page has the system's player: it was
    /// given a media source (`bindings::html_media_element`).
    pub shell: bool,
}

impl Default for Element {
    fn default() -> Self {
        Self {
            network: NETWORK_EMPTY,
            ready: HAVE_NOTHING,
            paused: true,
            seeking: false,
            time: 0.0,
            duration: f64::NAN,
            ended: false,
            error: None,
            rate: 1.0,
            default_rate: 1.0,
            volume: 1.0,
            muted: false,
            preserves_pitch: true,
            current_src: String::new(),
            source: Source::None,
            src_object: None,
            generation: 0,
            play_promises: Vec::new(),
            size: (0, 0),
            played: Vec::new(),
            last_tick: None,
            last_progress: 0.0,
            autoplaying: false,
            feed: None,
            picture: 0,
            shell: false,
        }
    }
}

/// The media source and source buffer state, which the bindings and the
/// elements share.
#[derive(Default)]
pub struct MediaSourceData {
    pub ready: &'static str,
    pub duration: f64,
    pub buffers: Vec<PlatformRef>,
    pub list: Option<PlatformRef>,
    pub active_list: Option<PlatformRef>,
    pub element: Option<NodeId>,
    pub live: Option<(f64, f64)>,
}

pub struct SourceBufferData {
    pub source: PlatformRef,
    /// The track buffers and what the specification keeps beside them.
    pub buffer: mse::SourceBuffer,
    pub updating: bool,
    /// Updating for a `remove()`, which `abort()` may not cut short.
    pub removing: bool,
    pub removed: bool,
    /// In `activeSourceBuffers`: its first initialization segment came.
    pub active: bool,
    /// Bumped by `abort()` and removal: an append or removal queued
    /// before finds a different number.
    pub generation: u32,
}

#[derive(Default)]
pub struct MediaState {
    pub elements: HashMap<NodeId, Element>,
    clock: Option<i32>,
}

pub fn state(scope: &mut Scope<'_, '_>) -> Rc<RefCell<MediaState>> {
    glue::host(scope).state::<RefCell<MediaState>>()
}

/// Run `f` on the element's state, made on first use.
pub fn with<R>(scope: &mut Scope<'_, '_>, node: NodeId, f: impl FnOnce(&mut Element) -> R) -> R {
    let s = state(scope);
    let mut s = s.borrow_mut();
    f(s.elements.entry(node).or_default())
}

fn realm_of(host: &Host, node: NodeId) -> Option<RealmId> {
    let owner = host.dom.borrow().node(node).owner;
    host.realm_of_document(owner)
}

fn fire(scope: &mut Scope<'_, '_>, node: NodeId, ty: &str) {
    events::fire(scope, Target::Node(node), ty, false, false);
}

/// Fire `types` at the element as a task, if it is still on the same load.
fn queue(scope: &mut Scope<'_, '_>, node: NodeId, types: &[&'static str]) {
    let host = glue::host(scope);
    let Some(realm) = realm_of(&host, node) else {
        return;
    };
    let generation = with(scope, node, |e| e.generation);
    let types = types.to_vec();
    host.queue_task(
        realm,
        Box::new(move |scope| {
            if with(scope, node, |e| e.generation) != generation {
                return;
            }
            for t in types {
                fire(scope, node, t);
            }
        }),
    );
}

/// Fire `types` at `target` as one task, as the specifications queue
/// them.
pub fn queue_events(scope: &mut Scope<'_, '_>, target: Target, types: &[&'static str]) {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    let types = types.to_vec();
    host.queue_task(
        realm,
        Box::new(move |scope| {
            for t in types {
                events::fire(scope, target, t, false, false);
            }
        }),
    );
}

// Time ranges.

/// Add `r` to sorted, disjoint ranges, joining what touches.
pub fn add_range(ranges: &mut Vec<(f64, f64)>, r: (f64, f64)) {
    if r.1.is_nan() || r.0.is_nan() || r.1 <= r.0 {
        return;
    }
    ranges.push(r);
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(ranges.len());
    for &(s, e) in ranges.iter() {
        match out.last_mut() {
            // Gaps under a frame's length are not gaps.
            Some(last) if s <= last.1 + 0.05 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    *ranges = out;
}

pub fn remove_range(ranges: &mut Vec<(f64, f64)>, from: f64, to: f64) {
    let mut out = Vec::new();
    for &(s, e) in ranges.iter() {
        if e <= from || s >= to {
            out.push((s, e));
            continue;
        }
        if s < from {
            out.push((s, from));
        }
        if e > to {
            out.push((to, e));
        }
    }
    *ranges = out;
}

pub fn intersect(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for &(s1, e1) in a {
        for &(s2, e2) in b {
            let s = s1.max(s2);
            let e = e1.min(e2);
            if e > s {
                out.push((s, e));
            }
        }
    }
    out
}

/// The end of the range holding `t`, if one does.
fn end_at(ranges: &[(f64, f64)], t: f64) -> Option<f64> {
    ranges
        .iter()
        .find(|(s, e)| *s <= t + 1e-6 && t <= *e)
        .map(|r| r.1)
}

// Types.

/// A MIME type with its `codecs` and the other parameters.
fn parse_type(t: &str) -> (String, Vec<String>, Vec<(String, String)>) {
    let mut parts = t.split(';');
    let essence = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let mut codecs = Vec::new();
    let mut params = Vec::new();
    for p in parts {
        let Some((k, v)) = p.split_once('=') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim().trim_matches('"').to_string();
        if k == "codecs" {
            codecs = v
                .split(',')
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();
        } else {
            params.push((k, v));
        }
    }
    (essence, codecs, params)
}

fn video_codec(c: &str) -> bool {
    let l = c.to_ascii_lowercase();
    (l.starts_with("avc1.") || l.starts_with("avc3."))
        && l.len() == 11
        && l[5..].chars().all(|c| c.is_ascii_hexdigit())
}

fn audio_codec(c: &str) -> bool {
    matches!(
        c.to_ascii_lowercase().as_str(),
        "mp4a.40.2" | "mp4a.40.5" | "mp4a.40.29" | "mp4a.40.02" | "mp4a.40.05"
    )
}

/// `canPlayType`: what the app's video layer plays (H.264 and AAC in MP4).
pub fn can_play_type(t: &str) -> &'static str {
    let (essence, codecs, _) = parse_type(t);
    let video = essence == "video/mp4";
    let audio = essence == "audio/mp4" || essence == "audio/x-m4a";
    if !video && !audio {
        return "";
    }
    if codecs.is_empty() {
        return "maybe";
    }
    let ok = codecs
        .iter()
        .all(|c| audio_codec(c) || (video && video_codec(c)));
    if ok { "probably" } else { "" }
}

/// `MediaSource.isTypeSupported`, `addSourceBuffer` and `changeType`:
/// a container this engine parses (fragmented MP4, WebM) whose codecs the
/// page's decoders decode, for the picture or sound the type asks about
/// (`width`, `height`, `framerate`, `bitrate`, `channels`); other
/// parameters are ignored, as browsers do. A type that names no codec is
/// taken when the decoders decode something in its container.
pub fn is_type_supported(host: &Host, t: &str) -> bool {
    let Some(m) = Mime::parse(t) else {
        return false;
    };
    if !m.codecs_fit() {
        return false;
    }
    let decoders = decoders(host);
    let query = |codec: mse::Codec, string: &str| {
        let mut q = CodecQuery::new(codec, string);
        q.width = m.number("width");
        q.height = m.number("height");
        q.framerate = m.number("framerate");
        q.bitrate = m.number("bitrate");
        q.channels = m.number("channels");
        q
    };
    if m.codecs.is_empty() {
        use mse::Codec::*;
        let video = [H264, Vp9, Av1, Vp8];
        let audio = [Aac, Opus, Vorbis];
        let candidates = if m.audio_only { &audio[..] } else { &video[..] };
        return candidates
            .iter()
            .chain(audio.iter())
            .filter(|c| c.in_container(m.container))
            .any(|c| decoders.supports(&query(c.clone(), "")));
    }
    m.codecs.iter().all(|(string, codec)| {
        codec
            .clone()
            .is_some_and(|c| decoders.supports(&query(c, string)))
    })
}

// Loading.

/// What the element's `src` attribute names, resolved.
pub fn src_url(host: &Host, node: NodeId) -> Option<String> {
    let dom = host.dom.borrow();
    let src = dom.attribute(node, "src")?.to_string();
    let base = dom
        .document_data(dom.node(node).owner)
        .and_then(|d| d.url.clone());
    Some(match base {
        Some(b) => b.join(&src).map(|u| u.to_string()).unwrap_or(src),
        None => src,
    })
}

fn reject_play(scope: &mut Scope<'_, '_>, node: NodeId, name: &str, message: &str) {
    let promises = with(scope, node, |e| std::mem::take(&mut e.play_promises));
    for p in promises {
        let p = v8::Local::new(scope, &p);
        let e = dom_exception(scope, name, message);
        p.reject(scope, e);
    }
}

pub fn dom_exception<'s>(
    scope: &mut Scope<'s, '_>,
    name: &str,
    message: &str,
) -> v8::Local<'s, v8::Value> {
    let global = scope.get_current_context().global(scope);
    let k = glue::name(scope, "DOMException");
    if let Some(ctor) = global.get(scope, k.into())
        && let Ok(ctor) = v8::Local::<v8::Function>::try_from(ctor)
    {
        let m = glue::string(scope, message);
        let n = glue::string(scope, name);
        if let Some(e) = ctor.new_instance(scope, &[m.into(), n.into()]) {
            return e.into();
        }
    }
    let m = glue::string(scope, message);
    v8::Exception::error(scope, m)
}

fn resolve_play(scope: &mut Scope<'_, '_>, node: NodeId) {
    let promises = with(scope, node, |e| std::mem::take(&mut e.play_promises));
    for p in promises {
        let p = v8::Local::new(scope, &p);
        let u = v8::undefined(scope);
        p.resolve(scope, u.into());
    }
}

/// Let go of the element's source: stop its fetch, detach its media
/// source.
fn drop_source(scope: &mut Scope<'_, '_>, node: NodeId) {
    let host = glue::host(scope);
    let old = with(scope, node, |e| {
        std::mem::replace(&mut e.source, Source::None)
    });
    match old {
        Source::Progressive(p) => {
            if let Some(r) = p.request {
                host.cancel(r);
            }
        }
        Source::MediaSource(ms, _) => {
            with(scope, node, |e| e.feed = None);
            host.videos.borrow_mut().forget_picture(node);
            detach(scope, ms);
        }
        Source::None => {}
    }
}

/// Whether the element plays a media source.
pub fn attached(scope: &mut Scope<'_, '_>, node: NodeId) -> bool {
    let s = state(scope);
    let s = s.borrow();
    s.elements
        .get(&node)
        .is_some_and(|e| matches!(e.source, Source::MediaSource(..)))
}

/// Whether the element plays here though the page has the system's
/// player ([`Element::shell`]).
pub fn in_shell(scope: &mut Scope<'_, '_>, node: NodeId) -> bool {
    let s = state(scope);
    let s = s.borrow();
    s.elements.get(&node).is_some_and(|e| e.shell)
}

/// Let go of what the element plays here, without the events of a load:
/// it moves (back) to the system's player.
pub fn unload(scope: &mut Scope<'_, '_>, node: NodeId) {
    reject_play(
        scope,
        node,
        "AbortError",
        "The play() request was interrupted by a new load request.",
    );
    let network = with(scope, node, |e| e.network);
    drop_source(scope, node);
    // Nothing of the old load plays on here: the element starts empty,
    // keeping only what outlives a load.
    with(scope, node, |e| {
        let old = std::mem::take(e);
        *e = Element {
            generation: old.generation.wrapping_add(1),
            src_object: old.src_object,
            volume: old.volume,
            muted: old.muted,
            default_rate: old.default_rate,
            rate: old.default_rate,
            preserves_pitch: old.preserves_pitch,
            ..Element::default()
        };
    });
    if network == NETWORK_LOADING || network == NETWORK_IDLE {
        queue(scope, node, &["abort"]);
    }
    if network != NETWORK_EMPTY {
        queue(scope, node, &["emptied"]);
    }
}

/// HTML's media element load algorithm.
pub fn load(scope: &mut Scope<'_, '_>, node: NodeId) {
    let (network, had_duration) = with(scope, node, |e| {
        e.generation = e.generation.wrapping_add(1);
        (e.network, !e.duration.is_nan())
    });
    reject_play(
        scope,
        node,
        "AbortError",
        "The play() request was interrupted by a new load request.",
    );
    if network == NETWORK_LOADING || network == NETWORK_IDLE {
        queue(scope, node, &["abort"]);
    }
    if network != NETWORK_EMPTY {
        queue(scope, node, &["emptied"]);
        drop_source(scope, node);
        with(scope, node, |e| {
            e.ready = HAVE_NOTHING;
            e.paused = true;
            e.seeking = false;
            e.time = 0.0;
            e.ended = false;
            e.duration = f64::NAN;
            e.size = (0, 0);
            e.played.clear();
        });
        if had_duration {
            queue(scope, node, &["durationchange"]);
        }
    }
    with(scope, node, |e| {
        e.error = None;
        e.rate = e.default_rate;
        e.autoplaying = true;
        e.network = NETWORK_EMPTY;
        e.current_src.clear();
    });
    select_resource(scope, node);
}

fn select_resource(scope: &mut Scope<'_, '_>, node: NodeId) {
    let host = glue::host(scope);
    let object = with(scope, node, |e| e.src_object.clone());
    let src = src_url(&host, node);
    if object.is_none() && src.is_none() {
        return;
    }
    with(scope, node, |e| e.network = NETWORK_NO_SOURCE);
    queue(scope, node, &["loadstart"]);
    with(scope, node, |e| e.network = NETWORK_LOADING);
    if let Some(obj) = object {
        let v = v8::Local::new(scope, &obj);
        if let Ok(ms) = glue::to_platform(scope, v, iface::MediaSource, "srcObject") {
            attach(scope, node, ms, v);
            return;
        }
        // A blob plays from an object URL of its own, which lives as long
        // as the page: every range is fetched from it again.
        if fetch::blob_of(scope, v).is_some() {
            let url = fetch::create_object_url(scope, v).ok();
            if let Some(u) = url.and_then(|u| Url::parse(&u).ok()) {
                start_progressive(scope, node, u);
                return;
            }
        }
        failed(
            scope,
            node,
            4,
            "srcObject is not a media provider this engine takes",
        );
        return;
    }
    let src = src.unwrap_or_default();
    with(scope, node, |e| e.current_src = src.clone());
    if src.is_empty() {
        failed(scope, node, 4, "Empty src attribute");
        return;
    }
    if let Some(ms) = fetch::media_source_for_url(scope, &src) {
        let obj = glue::wrap_platform(scope, ms).ok();
        match obj {
            Some(o) => attach(scope, node, ms, o.into()),
            None => failed(scope, node, 4, "The media source is gone"),
        }
        return;
    }
    match Url::parse(&src) {
        Ok(u) if matches!(u.scheme(), "http" | "https" | "blob") => {
            start_progressive(scope, node, u)
        }
        _ => failed(scope, node, 4, "Format error"),
    }
}

/// The resource cannot be used: `code` is a `MediaError` code.
fn failed(scope: &mut Scope<'_, '_>, node: NodeId, code: u16, message: &str) {
    let host = glue::host(scope);
    // A media source stays attached (it detaches at the next load); its
    // decoder stops.
    if attached(scope, node) {
        with(scope, node, |e| e.feed = None);
        host.videos.borrow_mut().forget_picture(node);
    } else {
        drop_source(scope, node);
    }
    let before_metadata = with(scope, node, |e| {
        e.error = Some((code, message.to_string()));
        let before = e.ready == HAVE_NOTHING;
        e.network = if before {
            NETWORK_NO_SOURCE
        } else {
            NETWORK_IDLE
        };
        before
    });
    log::debug!("media element: {message}");
    // Where the page plays its media (the engine the app starts), an
    // element that fails is no player: the app shows the card.
    if host.videos.borrow().plays() {
        crate::video::give_up(&host, format!("the video did not play: {message}"));
    }
    queue(scope, node, &["error"]);
    if before_metadata {
        reject_play(
            scope,
            node,
            "NotSupportedError",
            "The element has no supported sources.",
        );
    }
}

fn start_progressive(scope: &mut Scope<'_, '_>, node: NodeId, url: Url) {
    let host = glue::host(scope);
    let cross_origin = host
        .dom
        .borrow()
        .attribute(node, "crossorigin")
        .map(str::to_string);
    let credentials = match cross_origin.as_deref() {
        // No CORS request: cookies go along, as for an image.
        None => Credentials::Include,
        Some("use-credentials") => Credentials::Include,
        Some(_) => Credentials::SameOrigin,
    };
    with(scope, node, |e| {
        e.source = Source::Progressive(Box::new(Progressive {
            url,
            total: None,
            start: 0,
            end: 0,
            request: None,
            reader: mp4::Reader::default(),
            credentials,
            cors: cross_origin.is_some(),
            failed: false,
            epoch: 0,
        }))
    });
    fetch_more(scope, node);
}

/// Fetch the next range of a progressive stream, if it is wanted now.
fn fetch_more(scope: &mut Scope<'_, '_>, node: NodeId) {
    let host = glue::host(scope);
    let Some(realm) = realm_of(&host, node) else {
        return;
    };
    let preload = host
        .dom
        .borrow()
        .attribute(node, "preload")
        .map(|p| p.to_ascii_lowercase());
    let want = with(scope, node, |e| {
        // A pending seek needs data there, whatever `preload` says.
        let paused = e.paused && !e.seeking;
        let time = e.time;
        let duration = e.duration;
        let Source::Progressive(p) = &mut e.source else {
            return None;
        };
        if p.request.is_some() || p.failed || p.total.is_some_and(|t| p.end >= t) {
            return None;
        }
        let have_header = p.reader.has_moov;
        if have_header {
            let ahead = match (p.total, duration.is_finite()) {
                (Some(t), true) if t > 0 => p.end as f64 / t as f64 * duration - time,
                _ => 0.0,
            };
            let eager = !paused
                || preload
                    .as_deref()
                    .is_none_or(|p| p == "auto" || p.is_empty());
            if !eager || ahead >= AHEAD {
                return None;
            }
        }
        let from = p.end;
        let to = p.total.map_or(from + CHUNK, |t| (from + CHUNK).min(t)) - 1;
        Some((p.url.clone(), p.credentials, p.cors, from, to, p.epoch))
    });
    let Some((url, credentials, cors, from, to, epoch)) = want else {
        return;
    };
    let generation = with(scope, node, |e| e.generation);
    let out = Outgoing {
        method: "GET".into(),
        url,
        headers: vec![
            ("Accept".into(), "*/*".into()),
            ("Range".into(), format!("bytes={from}-{to}")),
        ],
        body: None,
        credentials,
        no_referrer: false,
        cors,
    };
    let id = fetch::start(
        scope,
        realm,
        out,
        Box::new(move |scope, answer| {
            // Answers for a source let go of, or a range given up, are
            // dropped.
            let current = with(scope, node, |e| {
                e.generation == generation
                    && matches!(&e.source, Source::Progressive(p) if p.epoch == epoch)
            });
            if current {
                progressive_answer(scope, node, from, answer);
            }
        }),
    );
    with(scope, node, |e| {
        if let Source::Progressive(p) = &mut e.source {
            p.request = id;
        }
    });
    ensure_clock(scope, realm);
}

fn progressive_answer(scope: &mut Scope<'_, '_>, node: NodeId, from: u64, answer: Answer) {
    let host = glue::host(scope);
    match answer {
        Answer::Head {
            status, headers, ..
        } => {
            let ty = fetch::essence(&headers);
            let media = ty.is_empty()
                || ty.starts_with("video/")
                || ty.starts_with("audio/")
                || ty == "application/octet-stream";
            if !(200..300).contains(&status) || !media {
                let code = if with(scope, node, |e| e.ready) == HAVE_NOTHING {
                    4
                } else {
                    2
                };
                failed(
                    scope,
                    node,
                    code,
                    &format!("The media answered {status} {ty}"),
                );
                return;
            }
            // `Content-Range: bytes a-b/total`, or the whole length of a
            // plain answer.
            let total = fetch::header_get(&headers, "content-range")
                .and_then(|r| {
                    r.rsplit('/')
                        .next()
                        .and_then(|t| t.trim().parse::<u64>().ok())
                })
                .or_else(|| {
                    (status == 200)
                        .then(|| fetch::header_get(&headers, "content-length"))
                        .flatten()
                        .and_then(|l| l.trim().parse().ok())
                });
            with(scope, node, |e| {
                if let Source::Progressive(p) = &mut e.source {
                    if total.is_some() {
                        p.total = total;
                    }
                    // A server that ignores the range starts again at 0.
                    if status == 200 && from > 0 {
                        p.start = 0;
                        p.end = 0;
                    }
                }
            });
        }
        Answer::Data(bytes) => {
            host.diagnostics.borrow_mut().media_bytes += bytes.len() as u64;
            let n = bytes.len() as u64;
            let (no_header, size_changed) = with(scope, node, |e| {
                let before = e.size;
                // Before the metadata, `loadedmetadata` brings the first
                // `resize`.
                let had_metadata = e.ready >= HAVE_METADATA;
                let Source::Progressive(p) = &mut e.source else {
                    return (false, false);
                };
                // Only the header is read; the samples are dropped.
                if !p.reader.has_moov {
                    p.reader.push(&bytes);
                }
                p.end += n;
                if p.reader.has_moov {
                    if let Some(d) = p.reader.duration {
                        e.duration = d;
                    }
                    if let Some(s) = p.reader.size {
                        e.size = s;
                    }
                }
                let no_header =
                    !p.reader.has_moov && (p.end - p.start >= HEADER_LIMIT || p.reader.broken);
                (no_header, had_metadata && before != e.size)
            });
            if no_header {
                failed(
                    scope,
                    node,
                    4,
                    "No movie header at the start of the media (not fast-start MP4)",
                );
                return;
            }
            if size_changed {
                fire(scope, node, "resize");
            }
            let now = host.now_ms();
            let due = with(scope, node, |e| {
                let due = now - e.last_progress >= 350.0;
                if due {
                    e.last_progress = now;
                }
                due
            });
            if due {
                fire(scope, node, "progress");
            }
            update_ready(scope, node);
        }
        Answer::Done => {
            let (whole, no_header) = with(scope, node, |e| match &mut e.source {
                Source::Progressive(p) => {
                    p.request = None;
                    if p.total.is_none() {
                        p.total = Some(p.end);
                    }
                    (p.total.is_some_and(|t| p.end >= t), !p.reader.has_moov)
                }
                _ => (false, false),
            });
            if no_header && whole {
                failed(scope, node, 4, "No movie header in the media");
                return;
            }
            fire(scope, node, "progress");
            if whole {
                with(scope, node, |e| e.network = NETWORK_IDLE);
                fire(scope, node, "suspend");
            }
            update_ready(scope, node);
            fetch_more(scope, node);
        }
        Answer::Failed(err) => {
            with(scope, node, |e| {
                if let Source::Progressive(p) = &mut e.source {
                    p.request = None;
                    p.failed = true;
                }
            });
            let code = if with(scope, node, |e| e.ready) == HAVE_NOTHING {
                4
            } else {
                2
            };
            failed(scope, node, code, &format!("The media did not load: {err}"));
        }
    }
}

/// What of the media is there, in seconds.
pub fn buffered(scope: &mut Scope<'_, '_>, node: NodeId) -> Vec<(f64, f64)> {
    let host = glue::host(scope);
    enum What {
        Ranges(Vec<(f64, f64)>),
        Source(PlatformRef),
    }
    let what = with(scope, node, |e| match &e.source {
        Source::Progressive(p) => {
            let mut out = Vec::new();
            if let (Some(t), true) = (p.total, e.duration.is_finite())
                && t > 0
                && p.reader.has_moov
            {
                let at = |b: u64| (b as f64 / t as f64 * e.duration).min(e.duration);
                // The whole file there means the whole duration.
                let end = if p.end >= t { e.duration } else { at(p.end) };
                add_range(&mut out, (at(p.start), end));
            }
            What::Ranges(out)
        }
        Source::MediaSource(ms, _) => What::Source(*ms),
        Source::None => What::Ranges(Vec::new()),
    });
    match what {
        What::Ranges(r) => r,
        What::Source(ms) => source_buffered(&host, ms),
    }
}

/// A media source's buffered ranges, as `HTMLMediaElement.buffered` has
/// them: where all its active buffers have data; when it has ended, each
/// buffer's last range reaches the highest end of all.
pub fn source_buffered(host: &Host, ms: PlatformRef) -> Vec<(f64, f64)> {
    let (buffers, ended) = match host.object::<MediaSourceData>(ms) {
        Some(m) => (m.buffers.clone(), m.ready == "ended"),
        None => return Vec::new(),
    };
    let lists: Vec<Vec<(f64, f64)>> = buffers
        .iter()
        .filter_map(|b| {
            host.object::<SourceBufferData>(*b)
                .filter(|d| d.active)
                .map(|d| d.buffer.buffered(ended))
        })
        .collect();
    mse::intersect_all(&lists, ended)
}

/// Whether the element knows its media's duration and shape.
fn has_metadata(host: &Host, e: &Element) -> bool {
    match &e.source {
        Source::Progressive(p) => p.reader.has_moov,
        Source::MediaSource(ms, _) => host.object::<MediaSourceData>(*ms).is_some_and(|m| {
            !m.buffers.is_empty()
                && m.buffers.iter().all(|b| {
                    host.object::<SourceBufferData>(*b)
                        .is_some_and(|d| d.buffer.has_init())
                })
        }),
        Source::None => false,
    }
}

/// Bring the element's ready state up to date with what is buffered, and
/// fire what changing it fires.
pub fn update_ready(scope: &mut Scope<'_, '_>, node: NodeId) {
    let host = glue::host(scope);
    let ranges = buffered(scope, node);
    let ms_duration = with(scope, node, |e| match &e.source {
        Source::MediaSource(ms, _) => host.object::<MediaSourceData>(*ms).map(|m| m.duration),
        _ => None,
    });
    let (old, new, duration_changed, seeked, autoplay) = {
        let s = state(scope);
        let mut s = s.borrow_mut();
        let e = s.elements.entry(node).or_default();
        let mut duration_changed = false;
        if let Some(d) = ms_duration
            && !(d.is_nan() && e.duration.is_nan())
            && d != e.duration
        {
            e.duration = d;
            duration_changed = true;
        }
        let old = e.ready;
        let new = if !has_metadata(&host, e) {
            HAVE_NOTHING
        } else {
            match end_at(&ranges, e.time) {
                None => HAVE_METADATA,
                Some(end) => {
                    let at_end = e.duration.is_finite() && end >= e.duration - 0.05;
                    let ahead = end - e.time;
                    if at_end || ahead >= 3.0 {
                        HAVE_ENOUGH_DATA
                    } else if ahead >= 0.1 {
                        HAVE_FUTURE_DATA
                    } else {
                        HAVE_CURRENT_DATA
                    }
                }
            }
        };
        e.ready = new;
        let seeked = e.seeking && new >= HAVE_CURRENT_DATA;
        if seeked {
            e.seeking = false;
        }
        let autoplay =
            e.autoplaying && e.paused && new >= HAVE_ENOUGH_DATA && old < HAVE_ENOUGH_DATA;
        (old, new, duration_changed, seeked, autoplay)
    };
    if old == HAVE_NOTHING && new >= HAVE_METADATA {
        fire(scope, node, "durationchange");
        if is_video(&host, node) {
            fire(scope, node, "resize");
        }
        fire(scope, node, "loadedmetadata");
    } else if duration_changed {
        fire(scope, node, "durationchange");
    }
    if seeked {
        fire(scope, node, "timeupdate");
        fire(scope, node, "seeked");
    }
    if old < HAVE_CURRENT_DATA && new >= HAVE_CURRENT_DATA && old <= HAVE_METADATA {
        fire(scope, node, "loadeddata");
    }
    let paused = with(scope, node, |e| e.paused);
    if old < HAVE_FUTURE_DATA && new >= HAVE_FUTURE_DATA {
        fire(scope, node, "canplay");
        if !paused {
            fire(scope, node, "playing");
            resolve_play(scope, node);
        }
    }
    if old < HAVE_ENOUGH_DATA && new >= HAVE_ENOUGH_DATA {
        fire(scope, node, "canplaythrough");
    }
    if old >= HAVE_FUTURE_DATA && new < HAVE_FUTURE_DATA && !paused {
        fire(scope, node, "timeupdate");
        fire(scope, node, "waiting");
    }
    if old != new {
        sync_decoder(scope, node);
    }
    let autoplay_attr = host.dom.borrow().has_attribute(node, "autoplay");
    if autoplay && autoplay_attr {
        with(scope, node, |e| {
            e.paused = false;
            e.autoplaying = false;
        });
        fire(scope, node, "play");
        fire(scope, node, "playing");
        sync_decoder(scope, node);
        drive(scope, node);
        if let Some(realm) = realm_of(&host, node) {
            ensure_clock(scope, realm);
        }
    }
}

fn is_video(host: &Host, node: NodeId) -> bool {
    host.dom.borrow().node(node).html_name() == Some("video")
}

// Playing.

/// `play()`: a promise for when it plays.
pub fn play<'s>(scope: &mut Scope<'s, '_>, node: NodeId) -> glue::Result<glue::Value<'s>> {
    let host = glue::host(scope);
    let resolver = v8::PromiseResolver::new(scope).ok_or(glue::Error::Thrown)?;
    let promise = resolver.get_promise(scope);
    let error = with(scope, node, |e| e.error.as_ref().map(|x| x.0));
    if error == Some(4) {
        let e = dom_exception(
            scope,
            "NotSupportedError",
            "The element has no supported sources.",
        );
        resolver.reject(scope, e);
        return Ok(promise.into());
    }
    if with(scope, node, |e| e.network) == NETWORK_EMPTY {
        load(scope, node);
    }
    let restart = with(scope, node, |e| {
        e.ended
            || (e.duration.is_finite()
                && e.time >= e.duration
                && !host.dom.borrow().has_attribute(node, "loop"))
    });
    if restart {
        seek(scope, node, 0.0);
    }
    let g = v8::Global::new(scope, resolver);
    let (was_paused, ready) = with(scope, node, |e| {
        e.play_promises.push(g);
        let was = e.paused;
        e.paused = false;
        e.autoplaying = false;
        e.ended = false;
        e.last_tick = None;
        (was, e.ready)
    });
    if was_paused {
        if ready >= HAVE_FUTURE_DATA {
            queue(scope, node, &["play", "playing"]);
            queue_resolve(scope, node);
        } else {
            queue(scope, node, &["play", "waiting"]);
        }
    } else if ready >= HAVE_FUTURE_DATA {
        queue_resolve(scope, node);
    }
    if let Some(realm) = realm_of(&host, node) {
        ensure_clock(scope, realm);
    }
    fetch_more(scope, node);
    sync_decoder(scope, node);
    drive(scope, node);
    Ok(promise.into())
}

fn queue_resolve(scope: &mut Scope<'_, '_>, node: NodeId) {
    let host = glue::host(scope);
    if let Some(realm) = realm_of(&host, node) {
        host.queue_task(realm, Box::new(move |scope| resolve_play(scope, node)));
    }
}

pub fn pause(scope: &mut Scope<'_, '_>, node: NodeId) {
    if with(scope, node, |e| e.network) == NETWORK_EMPTY {
        load(scope, node);
    }
    let was = with(scope, node, |e| {
        e.autoplaying = false;
        std::mem::replace(&mut e.paused, true)
    });
    sync_decoder(scope, node);
    if !was {
        queue(scope, node, &["timeupdate", "pause"]);
        reject_play(
            scope,
            node,
            "AbortError",
            "The play() request was interrupted by a call to pause().",
        );
    }
}

/// Pause every element playing here, as when the page is not shown.
pub fn pause_all(scope: &mut Scope<'_, '_>) {
    let playing: Vec<NodeId> = state(scope)
        .borrow()
        .elements
        .iter()
        .filter(|(_, e)| !e.paused)
        .map(|(n, _)| *n)
        .collect();
    for node in playing {
        pause(scope, node);
    }
}

/// Seek to `t`: the position moves now; `seeked` comes when there is data
/// there.
pub fn seek(scope: &mut Scope<'_, '_>, node: NodeId, t: f64) {
    let host = glue::host(scope);
    let ready = with(scope, node, |e| e.ready);
    if ready == HAVE_NOTHING {
        // The decoder's clock is the element's: it starts there too.
        with(scope, node, |e| {
            e.time = t.max(0.0);
            let t = e.time;
            if let Some(f) = e.feed.as_mut() {
                f.seek(t);
            }
        });
        return;
    }
    let restart = with(scope, node, |e| {
        let t = if e.duration.is_finite() {
            t.min(e.duration)
        } else {
            t
        }
        .max(0.0);
        e.time = t;
        e.seeking = true;
        e.ended = false;
        e.last_tick = None;
        // A progressive stream not fetched that far starts over there.
        let duration = e.duration;
        match &mut e.source {
            Source::Progressive(p) => {
                let (Some(total), true) = (p.total, duration.is_finite() && duration > 0.0) else {
                    return None;
                };
                let have = |b: u64| b as f64 / total as f64 * duration;
                if t >= have(p.start) && t <= have(p.end) {
                    return None;
                }
                let at = ((t / duration * total as f64) as u64).min(total.saturating_sub(1));
                let old = p.request.take();
                p.start = at;
                p.end = at;
                p.epoch = p.epoch.wrapping_add(1);
                Some(old)
            }
            _ => None,
        }
    });
    if let Some(old) = restart {
        if let Some(r) = old {
            host.cancel(r);
        }
        fetch_more(scope, node);
    }
    with(scope, node, |e| {
        let t = e.time;
        if let Some(f) = e.feed.as_mut() {
            f.seek(t);
        }
    });
    fire(scope, node, "seeking");
    update_ready(scope, node);
    drive(scope, node);
}

fn ensure_clock(scope: &mut Scope<'_, '_>, realm: RealmId) {
    let host = glue::host(scope);
    let s = state(scope);
    let running = s
        .borrow()
        .clock
        .is_some_and(|id| fetch::timer_alive(&host, id));
    if running {
        return;
    }
    if let Ok(id) = fetch::set_native_timer(scope, realm, TICK, true, tick, 0) {
        s.borrow_mut().clock = Some(id);
    }
}

/// The clock: every playing element moves on by the time passed, as far as
/// it has data; progressive streams fetch what they will need.
fn tick(scope: &mut v8::PinScope<'_, '_>, _: u32) {
    let host = glue::host(scope);
    let now = host.now_ms();
    let nodes: Vec<NodeId> = state(scope).borrow().elements.keys().copied().collect();
    let mut busy = false;
    for node in nodes {
        // Elements of documents no longer shown are left alone.
        let shown = realm_of(&host, node).is_some_and(|r| !host.realm(r).detached);
        if !shown {
            continue;
        }
        // Taken out of its document: HTML's internal pause steps.
        let connected = host.dom.borrow().is_connected(node);
        if !connected && !with(scope, node, |e| e.paused) {
            pause(scope, node);
        }
        let position = drive(scope, node);
        let ranges = buffered(scope, node);
        let looping = host.dom.borrow().has_attribute(node, "loop");
        let ms_ended = with(scope, node, |e| match &e.source {
            Source::MediaSource(ms, _) => host
                .object::<MediaSourceData>(*ms)
                .is_none_or(|m| m.ready == "ended"),
            _ => true,
        });
        enum Step {
            Idle,
            Moved,
            Ended,
            Looped,
        }
        let step = with(scope, node, |e| {
            let loading = matches!(&e.source, Source::Progressive(p) if p.request.is_some());
            if loading {
                busy = true;
            }
            if !plays(e) {
                e.last_tick = None;
                return Step::Idle;
            }
            busy = true;
            let last = e.last_tick.replace(now).unwrap_or(now);
            let moved = (now - last) / 1000.0 * e.rate;
            let from = e.time;
            // A media source's decoder keeps the time; otherwise the
            // clock, as far as there is data.
            let mut to = match position {
                Some(p) => p.max(from),
                None => from + moved,
            };
            if let Some(end) = end_at(&ranges, from) {
                to = to.min(end);
            }
            if e.duration.is_finite() {
                to = to.min(e.duration);
            }
            e.time = to;
            add_range(&mut e.played, (from, to));
            if e.duration.is_finite() && to >= e.duration - 1e-3 && ms_ended {
                if looping {
                    return Step::Looped;
                }
                e.ended = true;
                e.paused = true;
                e.last_tick = None;
                return Step::Ended;
            }
            Step::Moved
        });
        match step {
            Step::Idle => {}
            Step::Moved => {
                fire(scope, node, "timeupdate");
                update_ready(scope, node);
            }
            Step::Looped => seek(scope, node, 0.0),
            Step::Ended => {
                sync_decoder(scope, node);
                fire(scope, node, "timeupdate");
                fire(scope, node, "pause");
                fire(scope, node, "ended");
            }
        }
        fetch_more(scope, node);
    }
    if !busy {
        let s = state(scope);
        if let Some(id) = s.borrow_mut().clock.take() {
            fetch::clear_timer(&host, id);
        }
    }
}

// Media sources.

/// Attach a media source to an element (`src` set to its object URL).
fn attach(scope: &mut Scope<'_, '_>, node: NodeId, ms: PlatformRef, obj: glue::Value<'_>) {
    let host = glue::host(scope);
    let usable = host
        .object::<MediaSourceData>(ms)
        .is_some_and(|m| m.ready == "closed" && m.element.is_none());
    let Ok(obj) = v8::Local::<v8::Object>::try_from(obj) else {
        return;
    };
    if !usable {
        failed(scope, node, 4, "The media source is in use");
        return;
    }
    let feed = match decoders(&host).open() {
        Ok(d) => {
            let mut f = Feed::new(d);
            // A seek made before (the element's time) is where it starts.
            let at = with(scope, node, |e| e.time);
            if at > 0.0 {
                f.seek(at);
            }
            f
        }
        Err(why) => {
            failed(scope, node, 4, &format!("No decoder: {why}"));
            return;
        }
    };
    let g = v8::Global::new(scope, obj);
    with(scope, node, |e| {
        e.source = Source::MediaSource(ms, g);
        e.feed = Some(feed);
        e.picture = 0;
    });
    host.videos.borrow_mut().expect_pictures(node);
    if let Some(mut m) = host.object_mut::<MediaSourceData>(ms) {
        m.ready = "open";
        m.element = Some(node);
    }
    if let Some(realm) = realm_of(&host, node) {
        host.queue_task(
            realm,
            Box::new(move |scope| {
                events::fire(scope, Target::from_platform(ms), "sourceopen", false, false);
            }),
        );
    }
}

/// A media source leaves its element.
fn detach(scope: &mut Scope<'_, '_>, ms: PlatformRef) {
    let host = glue::host(scope);
    let buffers = match host.object_mut::<MediaSourceData>(ms) {
        Some(mut m) => {
            m.ready = "closed";
            m.element = None;
            m.duration = f64::NAN;
            std::mem::take(&mut m.buffers)
        }
        None => return,
    };
    let mut active = 0;
    for b in &buffers {
        if let Some(mut d) = host.object_mut::<SourceBufferData>(*b) {
            d.removed = true;
            d.updating = false;
            d.removing = false;
            active += usize::from(std::mem::replace(&mut d.active, false));
            d.generation = d.generation.wrapping_add(1);
        }
    }
    let (list, active_list) = host
        .object::<MediaSourceData>(ms)
        .map(|m| (m.list, m.active_list))
        .unwrap_or_default();
    // Each list hears of the buffers it held.
    for (list, n) in [(list, buffers.len()), (active_list, active)] {
        if let Some(list) = list {
            queue_events(
                scope,
                Target::from_platform(list),
                &vec!["removesourcebuffer"; n],
            );
        }
    }
    queue_events(scope, Target::from_platform(ms), &["sourceclose"]);
}

/// The element a media source plays in, if it is attached.
pub fn element_of(host: &Host, ms: PlatformRef) -> Option<NodeId> {
    host.object::<MediaSourceData>(ms).and_then(|m| m.element)
}

/// A source buffer took in more, or less: the element's picture size and
/// ready state follow, and it may be able to play further.
pub fn source_changed(scope: &mut Scope<'_, '_>, ms: PlatformRef) {
    let host = glue::host(scope);
    let Some(node) = element_of(&host, ms) else {
        return;
    };
    // The picture size the active video track states.
    let size = host.object::<MediaSourceData>(ms).and_then(|m| {
        m.buffers.iter().find_map(|b| {
            let d = host.object::<SourceBufferData>(*b)?;
            let t = d
                .buffer
                .tracks
                .iter()
                .find(|t| t.info.kind == mse::Kind::Video)?;
            Some((t.info.width, t.info.height))
        })
    });
    if let Some(size) = size {
        let resized = with(scope, node, |e| {
            let changed = e.size != size;
            e.size = size;
            changed && e.ready >= HAVE_METADATA
        });
        if resized {
            fire(scope, node, "resize");
        }
        if is_video(&host, node) && size.0 > 0 && size.1 > 0 {
            host.renderer
                .borrow_mut()
                .set_media_size(node, size.0, size.1);
        }
    }
    update_ready(scope, node);
    sync_decoder(scope, node);
    drive(scope, node);
    if let Some(realm) = realm_of(&host, node) {
        ensure_clock(scope, realm);
    }
}

/// Whether the element's clock runs: it plays, has data ahead and no
/// error.
fn plays(e: &Element) -> bool {
    !e.paused && !e.ended && !e.seeking && e.error.is_none() && e.ready >= HAVE_FUTURE_DATA
}

/// Tell an element's decoder whether it plays, how fast and how loud.
pub fn sync_decoder(scope: &mut Scope<'_, '_>, node: NodeId) {
    with(scope, node, |e| {
        let playing = plays(e);
        let (rate, volume, muted) = (e.rate, e.volume, e.muted);
        if let Some(f) = e.feed.as_mut() {
            let d = f.decoder();
            d.set_rate(rate);
            d.set_volume(volume, muted);
            d.set_playing(playing);
        }
    });
}

/// One round of an element's decoder: the frames around its position
/// handed over from the active buffers. Its position, or `None` for an
/// element that plays no media source (or whose decoding just failed).
fn drive(scope: &mut Scope<'_, '_>, node: NodeId) -> Option<f64> {
    let host = glue::host(scope);
    let (ms, mut feed) = with(scope, node, |e| match &e.source {
        Source::MediaSource(ms, _) => e.feed.take().map(|f| (*ms, f)),
        _ => None,
    })?;
    let (buffers, ended) = host
        .object::<MediaSourceData>(ms)
        .map(|m| (m.buffers.clone(), m.ready == "ended"))
        .unwrap_or_default();
    feed.begin();
    for b in &buffers {
        if let Some(mut d) = host.object_mut::<SourceBufferData>(*b)
            && d.active
        {
            feed.check(u64::from(b.id), &mut d.buffer.tracks);
        }
    }
    let mut result = Ok(());
    for b in &buffers {
        if let Some(d) = host.object::<SourceBufferData>(*b)
            && d.active
            && result.is_ok()
        {
            result = feed.push(u64::from(b.id), &d.buffer.tracks);
        }
    }
    if result.is_ok() {
        feed.finish(ended);
    }
    let position = feed.decoder().position();
    let error = feed.decoder().error().or(result.err());
    with(scope, node, |e| e.feed = Some(feed));
    sync_decoder(scope, node);
    if let Some(why) = error {
        let code = if with(scope, node, |e| e.ready) == HAVE_NOTHING {
            4
        } else {
            3
        };
        failed(
            scope,
            node,
            code,
            &format!("The media could not be decoded: {why}"),
        );
        return None;
    }
    Some(position)
}

/// The new pictures of the elements that play a media source, since each
/// was last asked: for the page's frame (`crate::video`).
pub fn pictures(host: &Host) -> Vec<(NodeId, ircord_web_media::Frame)> {
    let s = host.state::<RefCell<MediaState>>();
    let mut s = s.borrow_mut();
    let mut out = Vec::new();
    for (node, e) in s.elements.iter_mut() {
        let after = e.picture;
        let Some(f) = e.feed.as_mut() else {
            continue;
        };
        if let Some(p) = f.decoder().picture(after) {
            e.picture = p.serial;
            out.push((*node, p));
        }
    }
    out
}

/// The largest end of any track's ranges of the media source's buffers.
pub fn highest_end(host: &Host, ms: PlatformRef) -> f64 {
    let buffers = host
        .object::<MediaSourceData>(ms)
        .map(|m| m.buffers.clone())
        .unwrap_or_default();
    buffers
        .iter()
        .filter_map(|b| {
            host.object::<SourceBufferData>(*b)
                .map(|d| d.buffer.highest_end())
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// The duration change algorithm. `false`: `new` lies before media
/// already buffered, and nothing changed (an `InvalidStateError` for the
/// `duration` setter).
pub fn duration_change(scope: &mut Scope<'_, '_>, ms: PlatformRef, new: f64) -> bool {
    let host = glue::host(scope);
    let (current, buffers) = match host.object::<MediaSourceData>(ms) {
        Some(m) => (m.duration, m.buffers.clone()),
        None => return true,
    };
    if current == new {
        return true;
    }
    let highest_pts = buffers
        .iter()
        .filter_map(|b| {
            host.object::<SourceBufferData>(*b)
                .map(|d| d.buffer.highest_pts())
        })
        .fold(f64::NEG_INFINITY, f64::max);
    if new < highest_pts {
        return false;
    }
    let end = highest_end(&host, ms);
    let new = if new < end { end } else { new };
    if let Some(mut m) = host.object_mut::<MediaSourceData>(ms) {
        m.duration = new;
    }
    source_changed(scope, ms);
    true
}

/// The end of stream algorithm: the media source has `ended`; without an
/// error its duration becomes what is buffered, with one the element
/// fails as the error says (`network` or `decode`).
pub fn end_of_stream(scope: &mut Scope<'_, '_>, ms: PlatformRef, error: Option<&str>) {
    let host = glue::host(scope);
    if let Some(mut m) = host.object_mut::<MediaSourceData>(ms) {
        m.ready = "ended";
    }
    queue_events(scope, Target::from_platform(ms), &["sourceended"]);
    let Some(kind) = error else {
        let end = highest_end(&host, ms);
        if end.is_finite() {
            let _ = duration_change(scope, ms, end);
        }
        source_changed(scope, ms);
        return;
    };
    let Some(node) = element_of(&host, ms) else {
        return;
    };
    let nothing = with(scope, node, |e| e.ready == HAVE_NOTHING);
    let (code, message) = match (kind, nothing) {
        ("network", true) => (4, "The media could not be fetched"),
        ("network", false) => (2, "The media stopped coming"),
        (_, true) => (4, "The media is in a form this engine does not take"),
        (_, false) => (3, "The media could not be decoded"),
    };
    failed(scope, node, code, message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_join_and_split() {
        let mut r = Vec::new();
        add_range(&mut r, (5.0, 10.0));
        add_range(&mut r, (0.0, 4.0));
        add_range(&mut r, (10.01, 12.0));
        assert_eq!(r, [(0.0, 4.0), (5.0, 12.0)]);
        remove_range(&mut r, 6.0, 7.0);
        assert_eq!(r, [(0.0, 4.0), (5.0, 6.0), (7.0, 12.0)]);
        assert_eq!(
            intersect(&r, &[(3.0, 8.0)]),
            [(3.0, 4.0), (5.0, 6.0), (7.0, 8.0)]
        );
        assert_eq!(end_at(&r, 7.5), Some(12.0));
        assert_eq!(end_at(&r, 4.5), None);
    }

    #[test]
    fn types_are_answered_for_what_the_app_plays() {
        assert_eq!(
            can_play_type("video/mp4; codecs=\"avc1.42001E, mp4a.40.2\""),
            "probably"
        );
        assert_eq!(can_play_type("video/mp4"), "maybe");
        assert_eq!(can_play_type("video/webm; codecs=\"vp9\""), "");
        assert_eq!(can_play_type("video/mp4; codecs=\"av01.0.05M.08\""), "");
    }
}
