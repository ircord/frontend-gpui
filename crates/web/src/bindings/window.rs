//! `Window`: the global, its frames, timers and animation frames; its
//! size, screen and media queries (CSSOM View); messages between windows;
//! and the objects it hands out (storage, timing, crypto).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::host::{Host, RealmId, Timer, TimerCallback};
use crate::js::glue::{self, Args, Error, PlatformRef, Result, Scope, ToJs, Value};
use crate::js::values;

fn window(r: RealmId) -> PlatformRef {
    PlatformRef {
        iface: GLOBAL.expect("a global interface"),
        id: r.0,
    }
}

/// HTML clamps nested timers to 4 ms after five levels.
pub(crate) const NESTING_CLAMP: u32 = 5;

fn add_timer<'s>(
    scope: &mut Scope<'s, '_>,
    realm: RealmId,
    handler: Value<'s>,
    timeout: Option<i32>,
    args: Vec<Value<'s>>,
    repeat: bool,
) -> Result<i32> {
    let host = glue::host(scope);
    let callback = match v8::Local::<v8::Function>::try_from(handler) {
        Ok(f) => TimerCallback::Function(v8::Global::new(scope, f)),
        Err(_) => TimerCallback::Source(glue::to_string(scope, handler)?),
    };
    let args = args.into_iter().map(|a| v8::Global::new(scope, a)).collect();
    // One level deeper than the timer whose callback sets it, if any.
    let nesting = host.timer_nesting.get().map_or(0, |n| n.saturating_add(1));
    let mut ms = timeout.unwrap_or(0).max(0) as u64;
    if nesting > NESTING_CLAMP {
        ms = ms.max(4);
    }
    let delay = Duration::from_millis(ms);
    let mut timers = host.timers.borrow_mut();
    timers.next_id += 1;
    let id = timers.next_id;
    timers.timers.insert(
        id,
        Timer {
            realm,
            due: Instant::now() + delay,
            repeat: repeat.then_some(delay.max(Duration::from_millis(1))),
            callback: Rc::new(callback),
            args: Rc::new(args),
            nesting,
        },
    );
    Ok(id)
}

/// The origin of `realm`'s document; an `about:blank` frame has its
/// parent's.
pub(crate) fn origin(host: &Host, realm: RealmId) -> url::Origin {
    let mut at = realm;
    loop {
        let url = {
            let doc = host.document_of(at);
            host.dom.borrow().document_data(doc).and_then(|d| d.url.clone())
        };
        if let Some(u) = &url
            && u.scheme() != "about"
        {
            return u.origin();
        }
        match host.realm(at).parent {
            Some(p) => at = p,
            None => return url::Origin::new_opaque(),
        }
    }
}

/// The viewport in CSS pixels.
pub(crate) fn css_viewport(host: &Host) -> (f64, f64) {
    let v = host.viewport.get();
    let scale = if v.scale > 0.0 { v.scale as f64 } else { 1.0 };
    (v.width as f64 / scale, v.height as f64 / scale)
}

/// The app resized the page: a `resize` event at the top window, media
/// queries that now answer differently, and the observers.
pub(crate) fn resized(host: &Rc<Host>, top: RealmId) {
    super::resize_observer::invalidate(host);
    super::intersection_observer::invalidate(host);
    host.queue_task(
        top,
        Box::new(move |scope| {
            events::fire(scope, Target::Window(top), "resize", false, false);
            super::media_query_list::evaluate_all(scope);
        }),
    );
}

/// `window.name`, by realm.
#[derive(Default)]
struct Names(RefCell<HashMap<RealmId, String>>);

/// The handles of idle callbacks still waiting. They are timers, but the
/// two kinds of handle are separate lists: `clearTimeout` cancels no idle
/// callback and `cancelIdleCallback` no timeout.
#[derive(Default)]
struct Idle(RefCell<std::collections::HashSet<i32>>);

/// The page has left its document: drop what belonged to it. Session
/// storage stays with the page and local storage with the process.
pub(crate) fn navigated(host: &Host) {
    host.forget_state::<Names>();
    host.forget_state::<Idle>();
    super::media_query_list::forget(host);
    super::mutation_observer::forget(host);
    super::intersection_observer::forget(host);
    super::resize_observer::forget(host);
    super::performance::forget(host);
    super::message_port::forget(host);
}

impl WindowImpl for Impl {
    handlers!(Target::Window, RealmId;
        get_onabort set_onabort "abort",
        get_onblur set_onblur "blur",
        get_onclick set_onclick "click",
        get_onerror set_onerror "error",
        get_onfocus set_onfocus "focus",
        get_onkeydown set_onkeydown "keydown",
        get_onkeyup set_onkeyup "keyup",
        get_onload set_onload "load",
        get_onmousedown set_onmousedown "mousedown",
        get_onmousemove set_onmousemove "mousemove",
        get_onmouseup set_onmouseup "mouseup",
        get_onresize set_onresize "resize",
        get_onscroll set_onscroll "scroll",
        get_onmessage set_onmessage "message",
        get_onmessageerror set_onmessageerror "messageerror",
    );

    fn get_window(_scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        Ok(window(this))
    }

    fn get_self(_scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        Ok(window(this))
    }

    fn get_frames(_scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        Ok(window(this))
    }

    fn get_navigator(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        Ok(super::navigator::navigator(scope, this))
    }

    fn get_location(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        Ok(super::location::location(scope, this))
    }

    fn get_history(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        Ok(super::history::history(scope, this))
    }

    fn get_document(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<NodeId> {
        Ok(glue::host(scope).document_of(this))
    }

    fn get_closed(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<bool> {
        Ok(glue::host(scope).realm(this).detached)
    }

    fn get_length(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<u32> {
        let host = glue::host(scope);
        let realms = host.realms.borrow();
        Ok(realms
            .iter()
            .filter(|r| r.parent == Some(this) && !r.detached)
            .count() as u32)
    }

    fn get_top(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<Option<PlatformRef>> {
        let host = glue::host(scope);
        let mut at = this;
        while let Some(p) = host.realm(at).parent {
            at = p;
        }
        Ok(Some(window(at)))
    }

    fn get_parent(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<Option<PlatformRef>> {
        let host = glue::host(scope);
        let parent = host.realm(this).parent;
        Ok(Some(window(parent.unwrap_or(this))))
    }

    fn get_frame_element(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<Option<NodeId>> {
        Ok(glue::host(scope).realm(this).frame)
    }

    fn set_timeout<'s>(
        scope: &mut Scope<'s, '_>,
        this: RealmId,
        handler: Value<'s>,
        timeout: Option<i32>,
        arguments: Vec<Value<'s>>,
    ) -> Result<i32> {
        add_timer(scope, this, handler, timeout, arguments, false)
    }

    fn set_interval<'s>(
        scope: &mut Scope<'s, '_>,
        this: RealmId,
        handler: Value<'s>,
        timeout: Option<i32>,
        arguments: Vec<Value<'s>>,
    ) -> Result<i32> {
        add_timer(scope, this, handler, timeout, arguments, true)
    }

    fn clear_timeout(scope: &mut Scope<'_, '_>, _this: RealmId, id: Option<i32>) -> Result<()> {
        let host = glue::host(scope);
        if let Some(id) = id
            && !host.state::<Idle>().0.borrow().contains(&id)
        {
            host.timers.borrow_mut().timers.remove(&id);
        }
        Ok(())
    }

    fn clear_interval(scope: &mut Scope<'_, '_>, this: RealmId, id: Option<i32>) -> Result<()> {
        <Impl as WindowImpl>::clear_timeout(scope, this, id)
    }

    fn queue_microtask<'s>(scope: &mut Scope<'s, '_>, _this: RealmId, callback: Value<'s>) -> Result<()> {
        let f = v8::Local::<v8::Function>::try_from(callback).map_err(|_| {
            Error::Type("Failed to execute 'queueMicrotask' on 'Window': parameter 1 is not of type 'Function'.".into())
        })?;
        scope.enqueue_microtask(f);
        Ok(())
    }

    fn request_animation_frame<'s>(scope: &mut Scope<'s, '_>, this: RealmId, callback: Value<'s>) -> Result<u32> {
        let f = v8::Local::<v8::Function>::try_from(callback).map_err(|_| {
            Error::Type("Failed to execute 'requestAnimationFrame' on 'Window': parameter 1 is not of type 'Function'.".into())
        })?;
        let host = glue::host(scope);
        let id = host.next_frame_callback.get() + 1;
        host.next_frame_callback.set(id);
        host.frame_callbacks
            .borrow_mut()
            .push((id, this, v8::Global::new(scope, f)));
        Ok(id)
    }

    fn cancel_animation_frame(scope: &mut Scope<'_, '_>, _this: RealmId, handle: u32) -> Result<()> {
        glue::host(scope)
            .frame_callbacks
            .borrow_mut()
            .retain(|(id, _, _)| *id != handle);
        Ok(())
    }

    fn focus(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<()> {
        events::fire_synthetic(scope, Target::Window(this), "focus", false, false);
        Ok(())
    }

    fn blur(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<()> {
        Ok(())
    }

    fn fetch<'s>(
        scope: &mut Scope<'s, '_>,
        this: RealmId,
        input: Value<'s>,
        init: Value<'s>,
    ) -> Result<Value<'s>> {
        super::request::fetch(scope, this, input, init)
    }

    fn get_name(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<String> {
        let host = glue::host(scope);
        let names = host.state::<Names>();
        let name = names.0.borrow().get(&this).cloned().unwrap_or_default();
        Ok(name)
    }

    fn set_name(scope: &mut Scope<'_, '_>, this: RealmId, value: String) -> Result<()> {
        glue::host(scope).state::<Names>().0.borrow_mut().insert(this, value);
        Ok(())
    }

    fn stop(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<()> {
        Ok(())
    }

    fn close(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<()> {
        // The app decides when the page goes.
        Ok(())
    }

    fn alert(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<()> {
        Ok(())
    }

    fn confirm(_scope: &mut Scope<'_, '_>, _this: RealmId, _message: Option<String>) -> Result<bool> {
        // Nobody is asked, so nobody agrees.
        Ok(false)
    }

    fn get_opener<'s>(scope: &mut Scope<'s, '_>, _this: RealmId) -> Result<Value<'s>> {
        Ok(v8::null(scope).into())
    }

    fn set_opener<'s>(_scope: &mut Scope<'s, '_>, _this: RealmId, _value: Value<'s>) -> Result<()> {
        Ok(())
    }

    /// Links leave the engine: an `http` or `https` address goes to the app,
    /// which opens it in the system browser. No window is made here.
    fn open(
        scope: &mut Scope<'_, '_>,
        this: RealmId,
        url: Option<String>,
        _target: Option<String>,
        _features: Option<String>,
    ) -> Result<Option<PlatformRef>> {
        let host = glue::host(scope);
        let base = {
            let doc = host.document_of(this);
            host.dom.borrow().document_data(doc).and_then(|d| d.url.clone())
        };
        let url = url.unwrap_or_default();
        if url.is_empty() {
            return Ok(None);
        }
        let parsed = match &base {
            Some(b) => b.join(&url),
            None => url::Url::parse(&url),
        }
        .map_err(|_| Error::Dom("SyntaxError", format!("Failed to execute 'open' on 'Window': Unable to open a window with invalid URL '{url}'.")))?;
        if matches!(parsed.scheme(), "http" | "https") {
            host.send(crate::protocol::FromEngine::Open(parsed.to_string()));
        }
        Ok(None)
    }

    // CSSOM View.

    fn match_media(scope: &mut Scope<'_, '_>, this: RealmId, query: String) -> Result<PlatformRef> {
        super::media_query_list::new(scope, this, &query)
    }

    fn get_screen(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let doc = host.document_of(this);
        Ok(host.same_object(doc, iface::Screen, || Box::new(())))
    }

    fn get_inner_width(scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<i32> {
        Ok(css_viewport(&glue::host(scope)).0.round() as i32)
    }

    fn get_inner_height(scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<i32> {
        Ok(css_viewport(&glue::host(scope)).1.round() as i32)
    }

    fn get_outer_width(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<i32> {
        <Impl as WindowImpl>::get_inner_width(scope, this)
    }

    fn get_outer_height(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<i32> {
        <Impl as WindowImpl>::get_inner_height(scope, this)
    }

    fn get_device_pixel_ratio(scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<f64> {
        let scale = glue::host(scope).viewport.get().scale as f64;
        Ok(if scale > 0.0 { scale } else { 1.0 })
    }

    // The page is drawn into the app's own element: it has no place on
    // the screen of its own, and the viewport does not scroll.

    fn get_scroll_x(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<f64> {
        Ok(0.0)
    }

    fn get_page_x_offset(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<f64> {
        Ok(0.0)
    }

    fn get_scroll_y(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<f64> {
        Ok(0.0)
    }

    fn get_page_y_offset(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<f64> {
        Ok(0.0)
    }

    fn scroll<'s>(scope: &mut Scope<'s, '_>, _this: RealmId, _args: &Args<'s>) -> Result<Value<'s>> {
        Ok(v8::undefined(scope).into())
    }

    fn scroll_to<'s>(scope: &mut Scope<'s, '_>, _this: RealmId, _args: &Args<'s>) -> Result<Value<'s>> {
        Ok(v8::undefined(scope).into())
    }

    fn scroll_by<'s>(scope: &mut Scope<'s, '_>, _this: RealmId, _args: &Args<'s>) -> Result<Value<'s>> {
        Ok(v8::undefined(scope).into())
    }

    fn get_screen_x(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<i32> {
        Ok(0)
    }

    fn get_screen_left(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<i32> {
        Ok(0)
    }

    fn get_screen_y(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<i32> {
        Ok(0)
    }

    fn get_screen_top(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<i32> {
        Ok(0)
    }

    // Timing.

    fn get_performance(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let doc = host.document_of(this);
        Ok(host.same_object(doc, iface::Performance, || Box::new(this)))
    }

    /// Idle callbacks run as soon as nothing else is due, with 50 ms to
    /// spend, the most HTML allows.
    fn request_idle_callback<'s>(scope: &mut Scope<'s, '_>, this: RealmId, callback: Value<'s>, _options: Value<'s>) -> Result<u32> {
        let f = v8::Local::<v8::Function>::try_from(callback).map_err(|_| {
            Error::Type("Failed to execute 'requestIdleCallback' on 'Window': parameter 1 is not of type 'Function'.".into())
        })?;
        let host = glue::host(scope);
        let due = Instant::now() + Duration::from_millis(1);
        let deadline = host.now_ms() + 1.0 + 50.0;
        let idle = host.new_object(this, iface::IdleDeadline, Box::new(super::idle_deadline::Deadline { at: deadline }));
        let idle = glue::wrap_platform(scope, idle)?;
        let args: Vec<v8::Global<v8::Value>> = vec![v8::Global::new(scope, v8::Local::<v8::Value>::from(idle))];
        let idle_handles = host.state::<Idle>();
        let mut timers = host.timers.borrow_mut();
        timers.next_id += 1;
        let id = timers.next_id;
        {
            let mut handles = idle_handles.0.borrow_mut();
            handles.retain(|h| timers.timers.contains_key(h));
            handles.insert(id);
        }
        timers.timers.insert(
            id,
            Timer {
                realm: this,
                due,
                repeat: None,
                callback: Rc::new(TimerCallback::Function(v8::Global::new(scope, f))),
                args: Rc::new(args),
                nesting: 0,
            },
        );
        Ok(id as u32)
    }

    fn cancel_idle_callback(scope: &mut Scope<'_, '_>, _this: RealmId, handle: u32) -> Result<()> {
        let host = glue::host(scope);
        let handle = handle as i32;
        if host.state::<Idle>().0.borrow_mut().remove(&handle) {
            host.timers.borrow_mut().timers.remove(&handle);
        }
        Ok(())
    }

    // Storage.

    fn get_local_storage(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        super::storage::storage(scope, this, true)
    }

    fn get_session_storage(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        super::storage::storage(scope, this, false)
    }

    // Messages.

    fn get_origin(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<String> {
        Ok(origin(&glue::host(scope), this).ascii_serialization())
    }

    fn get_is_secure_context(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<bool> {
        let host = glue::host(scope);
        Ok(match origin(&host, this) {
            url::Origin::Tuple(scheme, host, _) => {
                scheme == "https"
                    || scheme == "wss"
                    || matches!(&host, url::Host::Domain(d) if d == "localhost" || d.ends_with(".localhost"))
                    || matches!(&host, url::Host::Ipv4(a) if a.is_loopback())
                    || matches!(&host, url::Host::Ipv6(a) if a.is_loopback())
            }
            url::Origin::Opaque(_) => false,
        })
    }

    fn get_cross_origin_isolated(_scope: &mut Scope<'_, '_>, _this: RealmId) -> Result<bool> {
        Ok(false)
    }

    fn structured_clone<'s>(scope: &mut Scope<'s, '_>, _this: RealmId, value: Value<'s>, options: Value<'s>) -> Result<Value<'s>> {
        crate::clone::structured_clone(scope, value, options)
    }

    /// `postMessage(message, targetOrigin, transfer)` or
    /// `postMessage(message, options)`: a `message` event at this window,
    /// in a task, if its origin is the one asked for.
    fn post_message<'s>(scope: &mut Scope<'s, '_>, this: RealmId, args: &Args<'s>) -> Result<Value<'s>> {
        glue::require_args(args, 1, "Window.postMessage")?;
        let message = args.get(0);
        let second = args.get(1);
        let (target_origin, transfer) = if second.is_null_or_undefined() || second.is_object() {
            let t = values::string_member(scope, second, "targetOrigin")?.unwrap_or_else(|| "/".into());
            (t, crate::clone::transfer_option(scope, second)?)
        } else {
            (glue::to_string(scope, second)?, args.get(2))
        };
        let host = glue::host(scope);
        // The window whose script called: the entered realm.
        let caller = {
            let ctx = scope.get_entered_or_microtask_context();
            ctx.get_slot::<RealmId>().map(|r| *r).unwrap_or(this)
        };
        let caller_origin = origin(&host, caller);
        let wanted = match target_origin.as_str() {
            "*" => None,
            "/" => Some(caller_origin.clone()),
            other => Some(
                url::Url::parse(other)
                    .map_err(|_| {
                        Error::Dom(
                            "SyntaxError",
                            format!("Failed to execute 'postMessage' on 'Window': Invalid target origin '{other}' in a call to 'postMessage'."),
                        )
                    })?
                    .origin(),
            ),
        };
        let s = crate::clone::serialize(scope, message, transfer, this)?;
        if wanted.is_some_and(|w| w != origin(&host, this)) {
            return Ok(v8::undefined(scope).into());
        }
        let from = caller_origin.ascii_serialization();
        host.queue_task(
            this,
            Box::new(move |scope| {
                let host = glue::host(scope);
                let data = {
                    v8::tc_scope!(let tc, scope);
                    let data = crate::clone::deserialize(tc, &s).ok();
                    if tc.has_caught() {
                        tc.reset();
                    }
                    data.map(|d| v8::Global::new(tc, d))
                };
                let source = caller.to_js(scope).ok();
                let (ty, data) = match data {
                    Some(d) => ("message", v8::Local::new(scope, &d)),
                    None => ("messageerror", v8::undefined(scope).into()),
                };
                let ports = if ty == "message" { s.ports.clone() } else { Vec::new() };
                let _ = host;
                super::message_event::fire(scope, Target::Window(this), ty, data, &from, source, ports);
            }),
        );
        Ok(v8::undefined(scope).into())
    }

    // Crypto and text.

    fn get_crypto(scope: &mut Scope<'_, '_>, this: RealmId) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let doc = host.document_of(this);
        Ok(host.same_object(doc, iface::Crypto, || Box::new(())))
    }

    fn btoa(_scope: &mut Scope<'_, '_>, _this: RealmId, data: String) -> Result<String> {
        crate::base64::btoa(&data)
    }

    fn atob(_scope: &mut Scope<'_, '_>, _this: RealmId, data: String) -> Result<String> {
        crate::base64::atob(&data)
    }
}
