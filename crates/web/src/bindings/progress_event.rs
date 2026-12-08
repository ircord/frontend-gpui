//! `ProgressEvent`, which `XMLHttpRequest` fires.

use super::Impl;
use super::generated::*;
use crate::events::{self, EventData, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

/// A progress event's own state, in its `EventData::extra`.
#[derive(Clone, Copy, Default)]
pub(crate) struct ProgressData {
    pub length_computable: bool,
    pub loaded: f64,
    pub total: f64,
}

/// Fire a trusted `ProgressEvent` of type `ty` at `target`.
pub(crate) fn fire(
    scope: &mut Scope<'_, '_>,
    target: Target,
    ty: &str,
    loaded: u64,
    total: Option<u64>,
) {
    let host = glue::host(scope);
    let mut data = EventData::new(ty, false, false, host.now_ms());
    data.trusted = true;
    data.extra = Some(Box::new(ProgressData {
        length_computable: total.is_some(),
        loaded: loaded as f64,
        total: total.unwrap_or(0) as f64,
    }));
    let event = events::new_event(scope, iface::ProgressEvent, data);
    let _ = events::dispatch(scope, event, target);
    host.free_unseen(event);
}

fn progress(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<ProgressData> {
    let host = glue::host(scope);
    let e = host
        .object::<EventData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(e.extra
        .as_ref()
        .and_then(|x| x.downcast_ref::<ProgressData>())
        .copied()
        .unwrap_or_default())
}

impl ProgressEventImpl for Impl {
    fn construct<'s>(
        scope: &mut Scope<'s, '_>,
        r#type: String,
        init: Value<'s>,
    ) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let mut flags = [false; 3];
        let mut p = ProgressData::default();
        if let Ok(obj) = v8::Local::<v8::Object>::try_from(init) {
            for (i, key) in ["bubbles", "cancelable", "composed"].iter().enumerate() {
                let k = glue::name(scope, key);
                flags[i] = obj
                    .get(scope, k.into())
                    .ok_or(Error::Thrown)?
                    .boolean_value(scope);
            }
            let k = glue::name(scope, "lengthComputable");
            p.length_computable = obj
                .get(scope, k.into())
                .ok_or(Error::Thrown)?
                .boolean_value(scope);
            for (key, slot) in [("loaded", &mut p.loaded), ("total", &mut p.total)] {
                let k = glue::name(scope, key);
                let v = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
                if !v.is_undefined() {
                    *slot = glue::to_f64(scope, v)?;
                }
            }
        }
        let mut data = EventData::new(&r#type, flags[0], flags[1], host.now_ms());
        data.composed = flags[2];
        data.extra = Some(Box::new(p));
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::ProgressEvent, Box::new(data)))
    }

    fn get_length_computable(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        Ok(progress(scope, this)?.length_computable)
    }

    fn get_loaded(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(progress(scope, this)?.loaded)
    }

    fn get_total(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(progress(scope, this)?.total)
    }
}
