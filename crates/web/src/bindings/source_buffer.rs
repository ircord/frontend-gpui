//! `SourceBuffer`: the checks, the `updating` flag and the events of Media
//! Source Extensions; the byte stream and the track buffers are
//! `ircord_web_media::mse::SourceBuffer` (`SourceBufferData::buffer`).

use ircord_web_media::mse::{Mime, Mode};

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use super::media_source::queue_list;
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

const REMOVED: &str = "This SourceBuffer has been removed from the parent media source.";
const UPDATING: &str =
    "This SourceBuffer is still processing an 'appendBuffer' or 'remove' operation.";
const PARSING: &str = "A media segment is being parsed; abort() first.";

/// The checks every change makes: still in its source, not updating.
fn ready_for(scope: &mut Scope<'_, '_>, this: PlatformRef, what: &str) -> Result<PlatformRef> {
    let (removed, updating, source) = with(scope, this, |d| (d.removed, d.updating, d.source))?;
    if removed {
        return Err(invalid(what, REMOVED));
    }
    if updating {
        return Err(invalid(what, UPDATING));
    }
    Ok(source)
}

/// A change to a media source that had ended opens it again.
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

fn ended(scope: &mut Scope<'_, '_>, source: PlatformRef) -> bool {
    glue::host(scope)
        .object::<MediaSourceData>(source)
        .is_some_and(|m| m.ready == "ended")
}

/// The buffer append algorithm, run as a task after `appendBuffer()`.
fn append_task(scope: &mut Scope<'_, '_>, this: PlatformRef, generation: u32, bytes: Vec<u8>) {
    let current = with(scope, this, |d| d.generation == generation && d.updating).unwrap_or(false);
    if !current {
        return;
    }
    fire(scope, this, &["updatestart"]);
    // A handler may have aborted or removed it.
    let still = |scope: &mut Scope<'_, '_>| {
        with(scope, this, |d| d.generation == generation && d.updating).unwrap_or(false)
    };
    if !still(scope) {
        return;
    }
    let host = glue::host(scope);
    host.diagnostics.borrow_mut().media_bytes += bytes.len() as u64;
    let decoders = media::decoders(&host);
    let Ok((source, outcome)) = with(scope, this, |d| (d.source, d.buffer.append(&bytes, decoders.as_ref()))) else {
        return;
    };
    match outcome {
        Ok(out) => {
            for d in out.init_durations {
                let nan = host
                    .object::<MediaSourceData>(source)
                    .is_some_and(|m| m.duration.is_nan());
                if nan {
                    let _ = media::duration_change(scope, source, d.unwrap_or(f64::INFINITY));
                }
            }
            if out.first_init {
                let newly = with(scope, this, |d| !std::mem::replace(&mut d.active, true)).unwrap_or(false);
                if newly {
                    queue_list(scope, source, true, "addsourcebuffer");
                }
            }
            if let Some(end) = out.group_end {
                let duration = host
                    .object::<MediaSourceData>(source)
                    .map_or(f64::NAN, |m| m.duration);
                if end > duration || duration.is_nan() {
                    let _ = media::duration_change(scope, source, duration.max(end));
                }
            }
            with(scope, this, |d| d.updating = false).ok();
            media::queue_events(scope, Target::from_platform(this), &["update", "updateend"]);
            media::source_changed(scope, source);
        }
        Err(why) => {
            // The append error algorithm.
            log::debug!("SourceBuffer: append error: {why}");
            with(scope, this, |d| {
                d.buffer.reset_parser_state();
                d.updating = false;
            })
            .ok();
            media::queue_events(scope, Target::from_platform(this), &["error", "updateend"]);
            let open = host
                .object::<MediaSourceData>(source)
                .is_some_and(|m| m.ready == "open");
            if open {
                media::end_of_stream(scope, source, Some("decode"));
            }
        }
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
        with(scope, this, |d| match d.buffer.mode {
            Mode::Segments => "segments".to_string(),
            Mode::Sequence => "sequence".to_string(),
        })
    }

    fn set_mode(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        let mode = match value.as_str() {
            "segments" => Mode::Segments,
            "sequence" => Mode::Sequence,
            _ => return Ok(()),
        };
        let source = ready_for(scope, this, "mode")?;
        reopen(scope, source);
        with(scope, this, |d| d.buffer.set_mode(mode))?.map_err(|_| invalid("mode", PARSING))
    }

    fn get_updating(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |d| d.updating)
    }

    fn get_buffered(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let (removed, source) = with(scope, this, |d| (d.removed, d.source))?;
        if removed {
            return Err(invalid("buffered", REMOVED));
        }
        let ended = ended(scope, source);
        let ranges = with(scope, this, |d| d.buffer.buffered(ended))?;
        Ok(new_ranges(scope, ranges))
    }

    fn get_timestamp_offset(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |d| d.buffer.timestamp_offset())
    }

    fn set_timestamp_offset(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        value: f64,
    ) -> Result<()> {
        let source = ready_for(scope, this, "timestampOffset")?;
        reopen(scope, source);
        with(scope, this, |d| d.buffer.set_timestamp_offset(value))?
            .map_err(|_| invalid("timestampOffset", PARSING))
    }

    fn get_append_window_start(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |d| d.buffer.append_window.0)
    }

    fn set_append_window_start(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        value: f64,
    ) -> Result<()> {
        ready_for(scope, this, "appendWindowStart")?;
        with(scope, this, |d| {
            if value < 0.0 || value >= d.buffer.append_window.1 {
                return Err(Error::Type(format!(
                    "Failed to set the 'appendWindowStart' property on 'SourceBuffer': The value provided ({value}) is negative or not less than appendWindowEnd."
                )));
            }
            d.buffer.append_window.0 = value;
            Ok(())
        })?
    }

    fn get_append_window_end(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |d| d.buffer.append_window.1)
    }

    fn set_append_window_end(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        value: f64,
    ) -> Result<()> {
        ready_for(scope, this, "appendWindowEnd")?;
        with(scope, this, |d| {
            if value.is_nan() || value <= d.buffer.append_window.0 {
                return Err(Error::Type(format!(
                    "Failed to set the 'appendWindowEnd' property on 'SourceBuffer': The value provided ({value}) is NaN or not greater than appendWindowStart."
                )));
            }
            d.buffer.append_window.1 = value;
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
        // The prepare append algorithm.
        let source = ready_for(scope, this, "appendBuffer")?;
        let host = glue::host(scope);
        let node = media::element_of(&host, source);
        if let Some(node) = node
            && media::with(scope, node, |e| e.error.is_some())
        {
            return Err(invalid(
                "appendBuffer",
                "The HTMLMediaElement.error attribute is not null.",
            ));
        }
        reopen(scope, source);
        let position = node.map_or(0.0, |n| media::with(scope, n, |e| e.time));
        let room = with(scope, this, |d| d.buffer.evict(bytes.len(), position))?;
        // What eviction took may change what plays.
        media::source_changed(scope, source);
        if !room {
            return Err(Error::Dom(
                "QuotaExceededError",
                "Failed to execute 'appendBuffer' on 'SourceBuffer': The SourceBuffer is full, and cannot free space to append additional buffers.".into(),
            ));
        }
        let generation = with(scope, this, |d| {
            d.updating = true;
            d.generation
        })?;
        let realm = glue::current_realm(scope);
        host.queue_task(
            realm,
            Box::new(move |scope| append_task(scope, this, generation, bytes)),
        );
        Ok(())
    }

    fn abort(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        let (removed, source, removing) = with(scope, this, |d| (d.removed, d.source, d.removing))?;
        let open = glue::host(scope)
            .object::<MediaSourceData>(source)
            .is_some_and(|m| m.ready == "open");
        if removed || !open {
            return Err(invalid(
                "abort",
                "The parent media source's readyState is not 'open'.",
            ));
        }
        if removing {
            return Err(invalid("abort", "A remove() is in progress."));
        }
        let was = with(scope, this, |d| {
            d.generation = d.generation.wrapping_add(1);
            std::mem::replace(&mut d.updating, false)
        })?;
        if was {
            media::queue_events(scope, Target::from_platform(this), &["abort", "updateend"]);
        }
        with(scope, this, |d| d.buffer.abort())?;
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
        let host = glue::host(scope);
        let mime = Mime::parse(&r#type).filter(|_| media::is_type_supported(&host, &r#type));
        let Some(mime) = mime else {
            return Err(Error::Dom(
                "NotSupportedError",
                format!(
                    "Failed to execute 'changeType' on 'SourceBuffer': The type provided ('{}') is not supported.",
                    r#type
                ),
            ));
        };
        reopen(scope, source);
        with(scope, this, |d| d.buffer.change_type(mime))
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
            d.removing = true;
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
                    d.buffer.remove_range(start, end);
                    d.updating = false;
                    d.removing = false;
                })
                .ok();
                fire(scope, this, &["update", "updateend"]);
                media::source_changed(scope, source);
            }),
        );
        Ok(())
    }
}
