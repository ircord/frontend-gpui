//! `Window`: the global, its frames, timers and animation frames.

use std::rc::Rc;
use std::time::{Duration, Instant};

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::host::{RealmId, Timer, TimerCallback};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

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
        if let Some(id) = id {
            glue::host(scope).timers.borrow_mut().timers.remove(&id);
        }
        Ok(())
    }

    fn clear_interval(scope: &mut Scope<'_, '_>, this: RealmId, id: Option<i32>) -> Result<()> {
        Self::clear_timeout(scope, this, id)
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
}
