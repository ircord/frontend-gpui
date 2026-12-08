//! `SourceBuffer` of the byte-counting media source: an append is read
//! only for the time it covers (`media::mp4`), counted, and dropped.

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use super::time_ranges::new_ranges;
use crate::events::{self, Target};
use crate::fetch;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::media::{self, MediaSourceData, SourceBufferData};

fn with<R>(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&mut SourceBufferData) -> R,
) -> Result<R> {
    let host = glue::host(scope);
    let mut d = host
        .object_mut::<SourceBufferData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&mut d))
}

fn invalid(what: &str, why: &str) -> Error {
    Error::Dom(
        "InvalidStateError",
        format!("Failed to execute '{what}' on 'SourceBuffer': {why}"),
    )
}

/// The checks every change makes: still in its source, not updating.
fn ready_for(scope: &mut Scope<'_, '_>, this: PlatformRef, what: &str) -> Result<PlatformRef> {
    let (removed, updating, source) = with(scope, this, |d| (d.removed, d.updating, d.source))?;
    if removed {
        return Err(invalid(
            what,
            "This SourceBuffer has been removed from the parent media source.",
        ));
    }
    if updating {
        return Err(invalid(
            what,
            "This SourceBuffer is still processing an 'appendBuffer' or 'remove' operation.",
        ));
    }
    Ok(source)
}

/// An append or removal on a media source that had ended opens it again.
fn reopen(scope: &mut Scope<'_, '_>, source: PlatformRef) {
    let host = glue::host(scope);
    let reopened = host
        .object_mut::<MediaSourceData>(source)
        .is_some_and(|mut m| {
            let ended = m.ready == "ended";
            if ended {
                m.ready = "open";
            }
            ended
        });
    if reopened {
        media::queue_events(scope, Target::from_platform(source), &["sourceopen"]);
    }
}

fn fire(scope: &mut Scope<'_, '_>, this: PlatformRef, types: &[&str]) {
    for t in types {
        events::fire(scope, Target::from_platform(this), t, false, false);
    }
}

impl SourceBufferImpl for Impl {
    handlers!(Target::from_platform, PlatformRef;
        get_onupdatestart set_onupdatestart "updatestart",
        get_onupdate set_onupdate "update",
        get_onupdateend set_onupdateend "updateend",
        get_onerror set_onerror "error",
        get_onabort set_onabort "abort",
    );

    fn get_mode(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| d.mode.clone())
    }

    fn set_mode(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        if value != "segments" && value != "sequence" {
            return Ok(());
        }
        let source = ready_for(scope, this, "mode")?;
        reopen(scope, source);
        with(scope, this, |d| {
            if value == "sequence" {
                d.group_end = d.ranges.last().map(|r| r.1);
            }
            d.mode = value;
        })
    }

    fn get_updating(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |d| d.updating)
    }

    fn get_buffered(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let (removed, ranges) = with(scope, this, |d| (d.removed, d.ranges.clone()))?;
        if removed {
            return Err(invalid(
                "buffered",
                "This SourceBuffer has been removed from the parent media source.",
            ));
        }
        Ok(new_ranges(scope, ranges))
    }

    fn get_timestamp_offset(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |d| d.offset)
    }

    fn set_timestamp_offset(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        value: f64,
    ) -> Result<()> {
        let source = ready_for(scope, this, "timestampOffset")?;
        reopen(scope, source);
        with(scope, this, |d| {
            d.offset = value;
            if d.mode == "sequence" {
                d.group_end = Some(value);
            }
        })
    }

    fn get_append_window_start(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |d| d.window.0)
    }

    fn set_append_window_start(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        value: f64,
    ) -> Result<()> {
        ready_for(scope, this, "appendWindowStart")?;
        with(scope, this, |d| {
            if value < 0.0 || value >= d.window.1 {
                return Err(Error::Type("Failed to set the 'appendWindowStart' property on 'SourceBuffer': out of range".into()));
            }
            d.window.0 = value;
            Ok(())
        })?
    }

    fn get_append_window_end(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |d| d.window.1)
    }

    fn set_append_window_end(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        value: f64,
    ) -> Result<()> {
        ready_for(scope, this, "appendWindowEnd")?;
        with(scope, this, |d| {
            if value.is_nan() || value <= d.window.0 {
                return Err(Error::Type(
                    "Failed to set the 'appendWindowEnd' property on 'SourceBuffer': out of range"
                        .into(),
                ));
            }
            d.window.1 = value;
            Ok(())
        })?
    }

    fn append_buffer<'s>(
        scope: &mut Scope<'s, '_>,
        this: PlatformRef,
        data: Value<'s>,
    ) -> Result<()> {
        let bytes = fetch::buffer_bytes(data).ok_or_else(|| {
            Error::Type("Failed to execute 'appendBuffer' on 'SourceBuffer': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.".into())
        })?;
        let source = ready_for(scope, this, "appendBuffer")?;
        reopen(scope, source);
        let generation = with(scope, this, |d| {
            d.updating = true;
            d.generation
        })?;
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        host.queue_task(
            realm,
            Box::new(move |scope| {
                let current = with(scope, this, |d| d.generation == generation && d.updating)
                    .unwrap_or(false);
                if !current {
                    return;
                }
                fire(scope, this, &["updatestart"]);
                let host = glue::host(scope);
                host.diagnostics.borrow_mut().media_bytes += bytes.len() as u64;
                let outcome = with(scope, this, |d| {
                    let had_moov = d.reader.has_moov;
                    let ranges = d.reader.push(&bytes);
                    if d.reader.broken && !had_moov && !d.reader.has_moov {
                        // The buffer stays usable: a later initialization
                        // segment is read afresh.
                        d.reader = Default::default();
                        return Err(());
                    }
                    for (s, e) in ranges {
                        let (s, e) = match (d.mode.as_str(), d.group_end) {
                            // In sequence mode, media follows on from the
                            // last, whatever its own times say.
                            ("sequence", Some(at)) => (at, at + (e - s)),
                            ("sequence", None) => {
                                d.offset = -s;
                                (0.0, e - s)
                            }
                            _ => (s + d.offset, e + d.offset),
                        };
                        if d.mode == "sequence" {
                            d.group_end = Some(e);
                        }
                        let s = s.max(d.window.0);
                        let e = e.min(d.window.1);
                        media::add_range(&mut d.ranges, (s, e));
                    }
                    Ok(d.reader.duration.filter(|_| d.reader.has_moov))
                })
                .unwrap_or(Err(()));
                let still = with(scope, this, |d| d.generation == generation).unwrap_or(false);
                if !still {
                    return;
                }
                with(scope, this, |d| d.updating = false).ok();
                match outcome {
                    Ok(init_duration) => {
                        // A first initialization segment gives the source its
                        // duration, when the page has not.
                        if let Some(mut m) = host.object_mut::<MediaSourceData>(source)
                            && m.duration.is_nan()
                        {
                            m.duration = init_duration.unwrap_or(f64::INFINITY);
                        }
                        fire(scope, this, &["update", "updateend"]);
                        media::source_changed(scope, source);
                    }
                    Err(()) => {
                        log::debug!("SourceBuffer: an append this engine cannot read");
                        fire(scope, this, &["error", "updateend"]);
                    }
                }
            }),
        );
        Ok(())
    }

    fn abort(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        let (removed, source) = with(scope, this, |d| (d.removed, d.source))?;
        let open = glue::host(scope)
            .object::<MediaSourceData>(source)
            .is_some_and(|m| m.ready == "open");
        if removed || !open {
            return Err(invalid(
                "abort",
                "The parent media source's readyState is not 'open'.",
            ));
        }
        let was = with(scope, this, |d| {
            d.generation = d.generation.wrapping_add(1);
            d.window = (0.0, f64::INFINITY);
            std::mem::replace(&mut d.updating, false)
        })?;
        if was {
            media::queue_events(scope, Target::from_platform(this), &["abort", "updateend"]);
        }
        Ok(())
    }

    fn change_type(scope: &mut Scope<'_, '_>, this: PlatformRef, r#type: String) -> Result<()> {
        if r#type.trim().is_empty() {
            return Err(Error::Type(
                "Failed to execute 'changeType' on 'SourceBuffer': The type provided is empty."
                    .into(),
            ));
        }
        let source = ready_for(scope, this, "changeType")?;
        if !media::is_type_supported(&r#type) {
            return Err(Error::Dom(
                "NotSupportedError",
                format!(
                    "Failed to execute 'changeType' on 'SourceBuffer': The type provided ('{}') is not supported.",
                    r#type
                ),
            ));
        }
        reopen(scope, source);
        with(scope, this, |d| d.mime = r#type)
    }

    fn remove(scope: &mut Scope<'_, '_>, this: PlatformRef, start: f64, end: f64) -> Result<()> {
        let source = ready_for(scope, this, "remove")?;
        let duration = glue::host(scope)
            .object::<MediaSourceData>(source)
            .map_or(f64::NAN, |m| m.duration);
        if duration.is_nan() || start < 0.0 || start > duration || end.is_nan() || end <= start {
            return Err(Error::Type("Failed to execute 'remove' on 'SourceBuffer': The start and end provided are out of range.".into()));
        }
        reopen(scope, source);
        let generation = with(scope, this, |d| {
            d.updating = true;
            d.generation
        })?;
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        host.queue_task(
            realm,
            Box::new(move |scope| {
                let current = with(scope, this, |d| d.generation == generation && d.updating)
                    .unwrap_or(false);
                if !current {
                    return;
                }
                fire(scope, this, &["updatestart"]);
                with(scope, this, |d| {
                    media::remove_range(&mut d.ranges, start, end);
                    d.updating = false;
                })
                .ok();
                fire(scope, this, &["update", "updateend"]);
                media::source_changed(scope, source);
            }),
        );
        Ok(())
    }
}
