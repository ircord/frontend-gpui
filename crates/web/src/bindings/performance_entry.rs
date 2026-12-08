//! `PerformanceEntry`: what marks and measures share.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

pub struct EntryData {
    pub name: String,
    pub entry_type: &'static str,
    pub start: f64,
    pub duration: f64,
    pub detail: Option<v8::Global<v8::Value>>,
}

pub(crate) fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&EntryData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let e = host
        .object::<EntryData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&e))
}

/// The entry's `detail`, `null` when it has none.
pub(crate) fn detail<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
    match with(scope, this, |e| e.detail.clone())? {
        Some(g) => Ok(v8::Local::new(scope, &g)),
        None => Ok(v8::null(scope).into()),
    }
}

impl PerformanceEntryImpl for Impl {
    fn get_name(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |e| e.name.clone())
    }

    fn get_entry_type(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |e| e.entry_type.to_string())
    }

    fn get_start_time(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |e| e.start)
    }

    fn get_duration(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |e| e.duration)
    }

    fn to_json<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        let (name, ty, start, duration) = with(scope, this, |e| (e.name.clone(), e.entry_type, e.start, e.duration))?;
        let name = glue::string(scope, &name).into();
        let ty = glue::string(scope, ty).into();
        let start = values::number(scope, start);
        let duration = values::number(scope, duration);
        let mut fields = vec![("name", name), ("entryType", ty), ("startTime", start), ("duration", duration)];
        if this.iface != iface::PerformanceEntry {
            let d = detail(scope, this)?;
            fields.push(("detail", d));
        }
        Ok(values::object(scope, &fields).into())
    }
}
