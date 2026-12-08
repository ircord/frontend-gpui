//! `MediaSource`, the byte-counting one of `crate::media`: present only in
//! `MediaMode::Counting`.

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use super::source_buffer_list::ListData;
use crate::events::{self, Target};
use crate::fetch;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::media::{self, MediaSourceData, SourceBufferData};

fn with<R>(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&mut MediaSourceData) -> R,
) -> Result<R> {
    let host = glue::host(scope);
    let mut m = host
        .object_mut::<MediaSourceData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&mut m))
}

fn invalid(what: &str) -> Error {
    Error::Dom(
        "InvalidStateError",
        format!(
            "Failed to execute '{what}' on 'MediaSource': The MediaSource's readyState is not 'open', or a SourceBuffer is updating."
        ),
    )
}

fn any_updating(scope: &mut Scope<'_, '_>, this: PlatformRef) -> bool {
    let host = glue::host(scope);
    let buffers = host
        .object::<MediaSourceData>(this)
        .map(|m| m.buffers.clone())
        .unwrap_or_default();
    buffers.iter().any(|b| {
        host.object::<SourceBufferData>(*b)
            .is_some_and(|d| d.updating)
    })
}

fn list(scope: &mut Scope<'_, '_>, this: PlatformRef, active: bool) -> Result<PlatformRef> {
    if let Some(l) = with(scope, this, |m| if active { m.active_list } else { m.list })? {
        return Ok(l);
    }
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    let l = host.new_object(
        realm,
        iface::SourceBufferList,
        Box::new(ListData { source: this }),
    );
    with(scope, this, |m| {
        if active {
            m.active_list = Some(l)
        } else {
            m.list = Some(l)
        }
    })?;
    fetch::pin(
        scope,
        this,
        if active {
            "activeSourceBuffers"
        } else {
            "sourceBuffers"
        },
        l,
    )?;
    Ok(l)
}

/// Fire `ty` at both lists, as a task.
fn queue_lists(scope: &mut Scope<'_, '_>, this: PlatformRef, ty: &'static str) {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.queue_task(
        realm,
        Box::new(move |scope| {
            let host = glue::host(scope);
            let lists = host
                .object::<MediaSourceData>(this)
                .map(|m| [m.list, m.active_list])
                .unwrap_or_default();
            for l in lists.into_iter().flatten() {
                events::fire(scope, Target::from_platform(l), ty, false, false);
            }
        }),
    );
}

impl MediaSourceImpl for Impl {
    handlers!(Target::from_platform, PlatformRef;
        get_onsourceopen set_onsourceopen "sourceopen",
        get_onsourceended set_onsourceended "sourceended",
        get_onsourceclose set_onsourceclose "sourceclose",
    );

    fn construct(scope: &mut Scope<'_, '_>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(
            realm,
            iface::MediaSource,
            Box::new(MediaSourceData {
                ready: "closed",
                duration: f64::NAN,
                ..Default::default()
            }),
        ))
    }

    fn get_source_buffers(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        list(scope, this, false)
    }

    fn get_active_source_buffers(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
    ) -> Result<PlatformRef> {
        list(scope, this, true)
    }

    fn get_ready_state(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |m| m.ready.to_string())
    }

    fn get_duration(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        with(scope, this, |m| {
            if m.ready == "closed" {
                f64::NAN
            } else {
                m.duration
            }
        })
    }

    fn set_duration(scope: &mut Scope<'_, '_>, this: PlatformRef, value: f64) -> Result<()> {
        if value.is_nan() || value < 0.0 {
            return Err(Error::Type(format!(
                "Failed to set the 'duration' property on 'MediaSource': The value provided ({value}) is negative or NaN."
            )));
        }
        if with(scope, this, |m| m.ready != "open")? || any_updating(scope, this) {
            return Err(invalid("duration"));
        }
        with(scope, this, |m| m.duration = value)?;
        media::source_changed(scope, this);
        Ok(())
    }

    fn get_static_can_construct_in_dedicated_worker(_scope: &mut Scope<'_, '_>) -> Result<bool> {
        // No workers in this engine.
        Ok(false)
    }

    fn add_source_buffer(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        r#type: String,
    ) -> Result<PlatformRef> {
        if r#type.trim().is_empty() {
            return Err(Error::Type(
                "Failed to execute 'addSourceBuffer' on 'MediaSource': The type provided is empty."
                    .into(),
            ));
        }
        if !media::is_type_supported(&r#type) {
            return Err(Error::Dom(
                "NotSupportedError",
                format!(
                    "Failed to execute 'addSourceBuffer' on 'MediaSource': The type provided ('{}') is unsupported.",
                    r#type
                ),
            ));
        }
        if with(scope, this, |m| m.ready != "open")? {
            return Err(invalid("addSourceBuffer"));
        }
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        let b = host.new_object(
            realm,
            iface::SourceBuffer,
            Box::new(SourceBufferData {
                source: this,
                mime: r#type,
                mode: "segments".into(),
                updating: false,
                offset: 0.0,
                window: (0.0, f64::INFINITY),
                ranges: Vec::new(),
                reader: Default::default(),
                removed: false,
                generation: 0,
                group_end: None,
            }),
        );
        with(scope, this, |m| m.buffers.push(b))?;
        // The buffer lives while its media source holds it.
        fetch::pin(scope, this, &format!("buffer{}", b.id), b)?;
        queue_lists(scope, this, "addsourcebuffer");
        Ok(b)
    }

    fn remove_source_buffer(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        source_buffer: PlatformRef,
    ) -> Result<()> {
        let found = with(scope, this, |m| {
            let at = m.buffers.iter().position(|b| *b == source_buffer);
            if let Some(i) = at {
                m.buffers.remove(i);
            }
            at.is_some()
        })?;
        if !found {
            return Err(Error::Dom(
                "NotFoundError",
                "Failed to execute 'removeSourceBuffer' on 'MediaSource': The SourceBuffer provided is not contained in this MediaSource.".into(),
            ));
        }
        let host = glue::host(scope);
        let was_updating = host
            .object_mut::<SourceBufferData>(source_buffer)
            .is_some_and(|mut d| {
                d.removed = true;
                d.generation = d.generation.wrapping_add(1);
                std::mem::replace(&mut d.updating, false)
            });
        if was_updating {
            let t = Target::from_platform(source_buffer);
            events::fire(scope, t, "abort", false, false);
            events::fire(scope, t, "updateend", false, false);
        }
        queue_lists(scope, this, "removesourcebuffer");
        media::source_changed(scope, this);
        Ok(())
    }

    fn end_of_stream(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        error: Option<String>,
    ) -> Result<()> {
        if with(scope, this, |m| m.ready != "open")? || any_updating(scope, this) {
            return Err(invalid("endOfStream"));
        }
        let host = glue::host(scope);
        let buffers = with(scope, this, |m| m.buffers.clone())?;
        let end = buffers
            .iter()
            .filter_map(|b| {
                host.object::<SourceBufferData>(*b)
                    .and_then(|d| d.ranges.last().map(|r| r.1))
            })
            .fold(f64::NAN, f64::max);
        with(scope, this, |m| {
            m.ready = "ended";
            if error.is_none() && end.is_finite() {
                m.duration = end;
            }
        })?;
        let realm = glue::current_realm(scope);
        host.queue_task(
            realm,
            Box::new(move |scope| {
                events::fire(
                    scope,
                    Target::from_platform(this),
                    "sourceended",
                    false,
                    false,
                );
            }),
        );
        media::source_changed(scope, this);
        Ok(())
    }

    fn set_live_seekable_range(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        start: f64,
        end: f64,
    ) -> Result<()> {
        if with(scope, this, |m| m.ready != "open")? {
            return Err(invalid("setLiveSeekableRange"));
        }
        if start < 0.0 || start > end {
            return Err(Error::Type(
                "Failed to execute 'setLiveSeekableRange' on 'MediaSource': invalid range".into(),
            ));
        }
        with(scope, this, |m| m.live = Some((start, end)))
    }

    fn clear_live_seekable_range(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        if with(scope, this, |m| m.ready != "open")? {
            return Err(invalid("clearLiveSeekableRange"));
        }
        with(scope, this, |m| m.live = None)
    }

    fn static_is_type_supported(_scope: &mut Scope<'_, '_>, r#type: String) -> Result<bool> {
        Ok(media::is_type_supported(&r#type))
    }
}
