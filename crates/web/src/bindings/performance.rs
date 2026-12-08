//! `Performance`: the page's clock (`now`, `timeOrigin`), its marks and
//! measures (User Timing) and the legacy timing objects. The engine keeps
//! no resource or navigation entries: those lists are empty.

use std::cell::{Cell, RefCell};
use std::time::{SystemTime, UNIX_EPOCH};

use super::Impl;
use super::generated::*;
use super::performance_entry::EntryData;
use crate::events::{self, Target};
use crate::host::{Host, RealmId};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

/// The page's marks and measures, in the order they were made. Each
/// keeps its wrapper: an entry stays in the timeline until `clearMarks`
/// or `clearMeasures` removes it, whether script still holds it or not.
#[derive(Default)]
pub(crate) struct Timeline {
    entries: RefCell<Vec<(PlatformRef, v8::Global<v8::Object>)>>,
    origin: Cell<Option<f64>>,
}

/// Drop the marks and measures of the document being left.
pub(crate) fn forget(host: &Host) {
    host.forget_state::<Timeline>();
}

/// `performance.timeOrigin`: when the page's clock started, in
/// milliseconds since the epoch.
pub(crate) fn time_origin(host: &Host) -> f64 {
    let t = host.state::<Timeline>();
    if let Some(o) = t.origin.get() {
        return o;
    }
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.0;
    let o = ((since - host.now_ms()) * 10.0).floor() / 10.0;
    t.origin.set(Some(o));
    o
}

fn realm_of(host: &Host, this: PlatformRef) -> RealmId {
    host.object::<RealmId>(this).map(|r| *r).unwrap_or(RealmId(0))
}

/// The live entries, oldest first, kept by `keep`.
fn entries(host: &Host, keep: impl Fn(&EntryData) -> bool) -> Vec<PlatformRef> {
    let t = host.state::<Timeline>();
    let list = t.entries.borrow();
    let mut out: Vec<(f64, PlatformRef)> = list
        .iter()
        .filter_map(|(r, _)| host.object::<EntryData>(*r).filter(|e| keep(e)).map(|e| (e.start, *r)))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, r)| r).collect()
}

fn clear(host: &Host, ty: &str, name: Option<&str>) {
    let t = host.state::<Timeline>();
    t.entries.borrow_mut().retain(|(r, _)| {
        host.object::<EntryData>(*r)
            .is_some_and(|e| !(e.entry_type == ty && name.is_none_or(|n| n == e.name)))
    });
}

/// The time a mark name or a legacy timing attribute name stands for.
fn mark_time(scope: &mut Scope<'_, '_>, realm: RealmId, name: &str) -> Result<f64> {
    let host = glue::host(scope);
    if super::performance_timing::is_attribute(name) {
        let value = super::performance_timing::value(&host, realm, name);
        if value == 0.0 {
            return Err(Error::Dom("InvalidAccessError", format!("'{name}' is empty: either the event hasn't happened yet, or it would provide cross-origin timing information.")));
        }
        return Ok(value - super::performance_timing::value(&host, realm, "navigationStart"));
    }
    entries(&host, |e| e.entry_type == "mark" && e.name == name)
        .last()
        .and_then(|r| host.object::<EntryData>(*r).map(|e| e.start))
        .ok_or_else(|| Error::Dom("SyntaxError", format!("Failed to execute 'measure' on 'Performance': The mark '{name}' does not exist.")))
}

/// A `(DOMString or DOMHighResTimeStamp)` naming a time.
fn time_of(scope: &mut Scope<'_, '_>, realm: RealmId, v: Value<'_>) -> Result<f64> {
    if v.is_string() {
        let name = glue::to_string(scope, v)?;
        return mark_time(scope, realm, &name);
    }
    let t = glue::to_f64(scope, v)?;
    if t < 0.0 {
        return Err(Error::Type(
            "Failed to execute 'measure' on 'Performance': A negative time stamp is not allowed.".into(),
        ));
    }
    Ok(t)
}

/// Put an entry on the timeline, holding its wrapper.
fn new_entry(scope: &mut Scope<'_, '_>, realm: RealmId, iface: u16, data: EntryData) -> Result<PlatformRef> {
    let host = glue::host(scope);
    let r = host.new_object(realm, iface, Box::new(data));
    let wrapper = glue::wrap_platform(scope, r)?;
    let wrapper = v8::Global::new(scope, wrapper);
    host.state::<Timeline>().entries.borrow_mut().push((r, wrapper));
    Ok(r)
}

/// A mark, for `mark()` and `new PerformanceMark()`.
pub(crate) fn make_mark<'s>(scope: &mut Scope<'s, '_>, realm: RealmId, name: String, options: Value<'s>) -> Result<EntryData> {
    if super::performance_timing::is_attribute(&name) {
        return Err(Error::Dom(
            "SyntaxError",
            format!("Failed to execute 'mark' on 'Performance': '{name}' is part of the PerformanceTiming interface, and cannot be used as a mark name."),
        ));
    }
    let host = glue::host(scope);
    let start = match values::f64_member(scope, options, "startTime")? {
        Some(t) if t < 0.0 => {
            return Err(Error::Type(
                "Failed to execute 'mark' on 'Performance': 'startTime' cannot be negative.".into(),
            ));
        }
        Some(t) => t,
        None => host.now_ms(),
    };
    let detail = match values::member(scope, options, "detail")? {
        Some(d) => {
            let none = v8::undefined(scope).into();
                let cloned = crate::clone::structured_clone(scope, d, none)?;
                Some(v8::Global::new(scope, cloned))
        }
        None => None,
    };
    let _ = realm;
    Ok(EntryData {
        name,
        entry_type: "mark",
        start,
        duration: 0.0,
        detail,
    })
}

impl PerformanceImpl for Impl {
    fn now(scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<f64> {
        Ok(glue::host(scope).now_ms())
    }

    fn get_time_origin(scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<f64> {
        Ok(time_origin(&glue::host(scope)))
    }

    fn to_json<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let origin = time_origin(&glue::host(scope));
        let origin = values::number(scope, origin);
        let timing = <Impl as PerformanceImpl>::get_timing(scope, this)?;
        let timing = <Impl as PerformanceTimingImpl>::to_json(scope, timing)?;
        let navigation = <Impl as PerformanceImpl>::get_navigation(scope, this)?;
        let navigation = <Impl as PerformanceNavigationImpl>::to_json(scope, navigation)?;
        Ok(values::object(scope, &[("timeOrigin", origin), ("timing", timing), ("navigation", navigation)]).into())
    }

    fn get_entries(scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<Vec<PlatformRef>> {
        Ok(entries(&glue::host(scope), |_| true))
    }

    fn get_entries_by_type(scope: &mut Scope<'_, '_>, _this: PlatformRef, r#type: String) -> Result<Vec<PlatformRef>> {
        Ok(entries(&glue::host(scope), |e| e.entry_type == r#type))
    }

    fn get_entries_by_name(scope: &mut Scope<'_, '_>, _this: PlatformRef, name: String, r#type: Option<String>) -> Result<Vec<PlatformRef>> {
        Ok(entries(&glue::host(scope), |e| {
            e.name == name && r#type.as_deref().is_none_or(|t| t == e.entry_type)
        }))
    }

    fn mark<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, mark_name: String, mark_options: Value<'s>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = realm_of(&host, this);
        let data = make_mark(scope, realm, mark_name, mark_options)?;
        new_entry(scope, realm, iface::PerformanceMark, data)
    }

    fn clear_marks(scope: &mut Scope<'_, '_>, _this: PlatformRef, mark_name: Option<String>) -> Result<()> {
        clear(&glue::host(scope), "mark", mark_name.as_deref());
        Ok(())
    }

    fn measure<'s>(
        scope: &mut Scope<'s, '_>,
        this: PlatformRef,
        measure_name: String,
        start_or_options: Value<'s>,
        end_mark: Option<String>,
    ) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = realm_of(&host, this);
        let fail = |m: &str| Error::Type(format!("Failed to execute 'measure' on 'Performance': {m}"));
        // A non-empty options dictionary, or a start mark.
        let options = if start_or_options.is_object() {
            let start = values::member(scope, start_or_options, "start")?;
            let end = values::member(scope, start_or_options, "end")?;
            let duration = values::member(scope, start_or_options, "duration")?;
            let detail = values::member(scope, start_or_options, "detail")?;
            if start.is_none() && end.is_none() && duration.is_none() && detail.is_none() {
                None
            } else {
                Some((start, end, duration, detail))
            }
        } else {
            None
        };
        if let Some((start, end, duration, _)) = &options {
            if end_mark.is_some() {
                return Err(fail("If a non-empty PerformanceMeasureOptions object was passed, |end_mark| must not be passed."));
            }
            if start.is_none() && end.is_none() {
                return Err(fail("If a non-empty PerformanceMeasureOptions object was passed, at least one of its 'start' or 'end' properties must be present."));
            }
            if start.is_some() && end.is_some() && duration.is_some() {
                return Err(fail("If a non-empty PerformanceMeasureOptions object was passed, it must not have all of its 'start', 'duration', and 'end' properties defined"));
            }
        }
        let end = match (&end_mark, &options) {
            (Some(m), _) => mark_time(scope, realm, m)?,
            (None, Some((start, end, duration, _))) => match (end, start, duration) {
                (Some(e), _, _) => time_of(scope, realm, *e)?,
                (None, Some(s), Some(d)) => {
                    let s = time_of(scope, realm, *s)?;
                    s + glue::to_f64(scope, *d)?
                }
                _ => host.now_ms(),
            },
            (None, None) => host.now_ms(),
        };
        let start = match &options {
            Some((Some(s), _, _, _)) => time_of(scope, realm, *s)?,
            Some((None, Some(_), Some(d), _)) => end - glue::to_f64(scope, *d)?,
            Some(_) => 0.0,
            // `(DOMString or PerformanceMeasureOptions)`: anything but a
            // dictionary is converted to a mark name, a number too.
            None if !start_or_options.is_object() && !start_or_options.is_null_or_undefined() => {
                let name = glue::to_string(scope, start_or_options)?;
                mark_time(scope, realm, &name)?
            }
            None => 0.0,
        };
        let detail = match options.and_then(|o| o.3) {
            Some(d) => {
                let none = v8::undefined(scope).into();
                let cloned = crate::clone::structured_clone(scope, d, none)?;
                Some(v8::Global::new(scope, cloned))
            }
            None => None,
        };
        new_entry(
            scope,
            realm,
            iface::PerformanceMeasure,
            EntryData {
                name: measure_name,
                entry_type: "measure",
                start,
                duration: end - start,
                detail,
            },
        )
    }

    fn clear_measures(scope: &mut Scope<'_, '_>, _this: PlatformRef, measure_name: Option<String>) -> Result<()> {
        clear(&glue::host(scope), "measure", measure_name.as_deref());
        Ok(())
    }

    fn clear_resource_timings(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<()> {
        Ok(())
    }

    fn set_resource_timing_buffer_size(_scope: &mut Scope<'_, '_>, _this: PlatformRef, _max_size: u32) -> Result<()> {
        Ok(())
    }

    fn get_onresourcetimingbufferfull<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        Ok(events::get_handler(scope, Target::Object(this.id), "resourcetimingbufferfull"))
    }

    fn set_onresourcetimingbufferfull<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, value: Value<'s>) -> Result<()> {
        events::set_handler(scope, Target::Object(this.id), "resourcetimingbufferfull", Some(value));
        Ok(())
    }

    fn get_timing(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = realm_of(&host, this);
        let doc = host.document_of(realm);
        Ok(host.same_object(doc, iface::PerformanceTiming, || Box::new(realm)))
    }

    fn get_navigation(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = realm_of(&host, this);
        let doc = host.document_of(realm);
        Ok(host.same_object(doc, iface::PerformanceNavigation, || Box::new(())))
    }
}

