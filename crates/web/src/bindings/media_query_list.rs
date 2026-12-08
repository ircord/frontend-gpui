//! `MediaQueryList` (`matchMedia`): answered by [`crate::media_query`]
//! against the viewport; a `change` event when the app resizes the page
//! and the answer changes. Every list stays alive with its page, so its
//! listeners do.

use std::cell::{Cell, RefCell};

use super::Impl;
use super::generated::*;
use crate::events::{self, EventData, Target};
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::media_query::{self, Env};

pub struct ListData {
    media: String,
    matches: Cell<bool>,
}

/// Every list made, with its wrapper.
#[derive(Default)]
struct Lists(RefCell<Vec<(PlatformRef, v8::Global<v8::Object>)>>);

pub(crate) fn env(host: &Host) -> Env {
    let (width, height) = super::window::css_viewport(host);
    let scale = host.viewport.get().scale as f64;
    Env {
        width,
        height,
        scale: if scale > 0.0 { scale } else { 1.0 },
    }
}

/// The query as `media` gives it back: lower case, single spaces.
fn serialize(query: &str) -> String {
    let words: Vec<&str> = query.split_whitespace().collect();
    words.join(" ").to_ascii_lowercase()
}

pub(crate) fn new(scope: &mut Scope<'_, '_>, realm: RealmId, query: &str) -> Result<PlatformRef> {
    let host = glue::host(scope);
    let matches = media_query::matches(query, &env(&host));
    let r = host.new_object(
        realm,
        iface::MediaQueryList,
        Box::new(ListData {
            media: serialize(query),
            matches: Cell::new(matches),
        }),
    );
    let obj = glue::wrap_platform(scope, r)?;
    let g = v8::Global::new(scope, obj);
    host.state::<Lists>().0.borrow_mut().push((r, g));
    Ok(r)
}

/// Answer every list again, and fire `change` at those whose answer
/// changed.
pub(crate) fn evaluate_all(scope: &mut Scope<'_, '_>) {
    let host = glue::host(scope);
    let env = env(&host);
    let lists: Vec<PlatformRef> = host.state::<Lists>().0.borrow().iter().map(|(r, _)| *r).collect();
    for r in lists {
        let changed = host.object::<ListData>(r).and_then(|l| {
            let now = media_query::matches(&l.media, &env);
            (l.matches.replace(now) != now).then(|| (l.media.clone(), now))
        });
        if let Some((media, matches)) = changed {
            let mut e = EventData::new("change", false, false, host.now_ms());
            e.trusted = true;
            e.extra = Some(Box::new(super::media_query_list_event::ChangeData { media, matches }));
            let event = events::new_event(scope, iface::MediaQueryListEvent, e);
            let _ = events::dispatch(scope, event, Target::Object(r.id));
            host.free_unseen(event);
        }
    }
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&ListData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let l = host
        .object::<ListData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&l))
}

impl MediaQueryListImpl for Impl {
    fn get_media(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |l| l.media.clone())
    }

    fn get_matches(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |l| l.matches.get())
    }

    fn add_listener<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, callback: Value<'s>) -> Result<()> {
        if !callback.is_null_or_undefined() {
            events::add_listener(scope, Target::Object(this.id), "change", callback, false, false, false);
        }
        Ok(())
    }

    fn remove_listener<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, callback: Value<'s>) -> Result<()> {
        if !callback.is_null_or_undefined() {
            events::remove_listener(scope, Target::Object(this.id), "change", callback, false);
        }
        Ok(())
    }

    fn get_onchange<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        Ok(events::get_handler(scope, Target::Object(this.id), "change"))
    }

    fn set_onchange<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, value: Value<'s>) -> Result<()> {
        events::set_handler(scope, Target::Object(this.id), "change", Some(value));
        Ok(())
    }
}
