//! `HTMLMediaElement`: the shell in `crate::media`, which fetches and keeps
//! time but decodes nothing.

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use super::media_error::MediaErrorData;
use super::time_ranges::new_ranges;
use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::media;

fn flag(scope: &mut Scope<'_, '_>, node: NodeId, name: &str) -> bool {
    glue::host(scope).dom.borrow().has_attribute(node, name)
}

fn set_flag(scope: &mut Scope<'_, '_>, node: NodeId, name: &str, on: bool) {
    let host = glue::host(scope);
    let mut dom = host.dom.borrow_mut();
    if on {
        dom.set_attribute(node, name, "");
    } else {
        dom.remove_attribute(node, name);
    }
}

fn finite(name: &str, v: f64) -> Result<f64> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(Error::Type(format!(
            "Failed to set the '{name}' property on 'HTMLMediaElement': The provided double value is non-finite."
        )))
    }
}

impl HTMLMediaElementImpl for Impl {
    handlers!(Target::Node, NodeId;
        get_oncanplay set_oncanplay "canplay",
        get_oncanplaythrough set_oncanplaythrough "canplaythrough",
        get_ondurationchange set_ondurationchange "durationchange",
        get_onemptied set_onemptied "emptied",
        get_onended set_onended "ended",
        get_onloadeddata set_onloadeddata "loadeddata",
        get_onloadedmetadata set_onloadedmetadata "loadedmetadata",
        get_onloadstart set_onloadstart "loadstart",
        get_onpause set_onpause "pause",
        get_onplay set_onplay "play",
        get_onplaying set_onplaying "playing",
        get_onprogress set_onprogress "progress",
        get_onratechange set_onratechange "ratechange",
        get_onseeked set_onseeked "seeked",
        get_onseeking set_onseeking "seeking",
        get_onstalled set_onstalled "stalled",
        get_onsuspend set_onsuspend "suspend",
        get_ontimeupdate set_ontimeupdate "timeupdate",
        get_onvolumechange set_onvolumechange "volumechange",
        get_onwaiting set_onwaiting "waiting",
    );

    fn get_error(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<PlatformRef>> {
        let Some((code, message)) = media::with(scope, this, |e| e.error.clone()) else {
            return Ok(None);
        };
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(Some(host.new_object(
            realm,
            iface::MediaError,
            Box::new(MediaErrorData { code, message }),
        )))
    }

    fn get_src(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(media::src_url(&glue::host(scope), this).unwrap_or_default())
    }

    fn set_src(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        glue::host(scope)
            .dom
            .borrow_mut()
            .set_attribute(this, "src", &value);
        media::load(scope, this);
        Ok(())
    }

    fn get_src_object<'s>(scope: &mut Scope<'s, '_>, this: NodeId) -> Result<Value<'s>> {
        Ok(match media::with(scope, this, |e| e.src_object.clone()) {
            Some(g) => v8::Local::new(scope, g),
            None => v8::null(scope).into(),
        })
    }

    fn set_src_object<'s>(scope: &mut Scope<'s, '_>, this: NodeId, value: Value<'s>) -> Result<()> {
        let g = (!value.is_null_or_undefined()).then(|| v8::Global::new(scope, value));
        media::with(scope, this, |e| e.src_object = g);
        media::load(scope, this);
        Ok(())
    }

    fn get_current_src(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(media::with(scope, this, |e| e.current_src.clone()))
    }

    fn get_cross_origin(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        Ok(dom.attribute(this, "crossorigin").map(|v| {
            if v.eq_ignore_ascii_case("use-credentials") {
                "use-credentials".into()
            } else {
                "anonymous".into()
            }
        }))
    }

    fn set_cross_origin(
        scope: &mut Scope<'_, '_>,
        this: NodeId,
        value: Option<String>,
    ) -> Result<()> {
        let host = glue::host(scope);
        let mut dom = host.dom.borrow_mut();
        match value {
            Some(v) => dom.set_attribute(this, "crossorigin", &v),
            None => dom.remove_attribute(this, "crossorigin"),
        }
        Ok(())
    }

    fn get_network_state(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(media::with(scope, this, |e| e.network as u32))
    }

    fn get_preload(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        Ok(
            match dom
                .attribute(this, "preload")
                .map(|v| v.to_ascii_lowercase())
            {
                Some(v) if v == "none" || v == "metadata" => v,
                _ => "auto".into(),
            },
        )
    }

    fn set_preload(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        glue::host(scope)
            .dom
            .borrow_mut()
            .set_attribute(this, "preload", &value);
        Ok(())
    }

    fn get_buffered(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        let r = media::buffered(scope, this);
        Ok(new_ranges(scope, r))
    }

    fn load(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        media::load(scope, this);
        Ok(())
    }

    fn can_play_type(_scope: &mut Scope<'_, '_>, _this: NodeId, r#type: String) -> Result<String> {
        Ok(media::can_play_type(&r#type).into())
    }

    fn get_ready_state(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(media::with(scope, this, |e| e.ready as u32))
    }

    fn get_seeking(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(media::with(scope, this, |e| e.seeking))
    }

    fn get_current_time(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<f64> {
        Ok(media::with(scope, this, |e| e.time))
    }

    fn set_current_time(scope: &mut Scope<'_, '_>, this: NodeId, value: f64) -> Result<()> {
        media::seek(scope, this, finite("currentTime", value)?);
        Ok(())
    }

    fn fast_seek(scope: &mut Scope<'_, '_>, this: NodeId, time: f64) -> Result<()> {
        media::seek(scope, this, finite("currentTime", time)?);
        Ok(())
    }

    fn get_duration(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<f64> {
        Ok(media::with(scope, this, |e| e.duration))
    }

    fn get_paused(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(media::with(scope, this, |e| e.paused))
    }

    fn get_default_playback_rate(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<f64> {
        Ok(media::with(scope, this, |e| e.default_rate))
    }

    fn set_default_playback_rate(
        scope: &mut Scope<'_, '_>,
        this: NodeId,
        value: f64,
    ) -> Result<()> {
        let v = finite("defaultPlaybackRate", value)?;
        let changed = media::with(scope, this, |e| {
            std::mem::replace(&mut e.default_rate, v) != v
        });
        if changed {
            events::fire(
                scope,
                crate::events::Target::Node(this),
                "ratechange",
                false,
                false,
            );
        }
        Ok(())
    }

    fn get_playback_rate(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<f64> {
        Ok(media::with(scope, this, |e| e.rate))
    }

    fn set_playback_rate(scope: &mut Scope<'_, '_>, this: NodeId, value: f64) -> Result<()> {
        let v = finite("playbackRate", value)?;
        if !(v == 0.0 || (0.0625..=16.0).contains(&v.abs())) {
            return Err(Error::Dom(
                "NotSupportedError",
                format!(
                    "Failed to set the 'playbackRate' property on 'HTMLMediaElement': The provided playback rate ({v}) is not in the supported playback range."
                ),
            ));
        }
        let changed = media::with(scope, this, |e| std::mem::replace(&mut e.rate, v) != v);
        if changed {
            events::fire(
                scope,
                crate::events::Target::Node(this),
                "ratechange",
                false,
                false,
            );
        }
        Ok(())
    }

    fn get_preserves_pitch(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(media::with(scope, this, |e| e.preserves_pitch))
    }

    fn set_preserves_pitch(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        media::with(scope, this, |e| e.preserves_pitch = value);
        Ok(())
    }

    fn get_played(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        let r = media::with(scope, this, |e| e.played.clone());
        Ok(new_ranges(scope, r))
    }

    fn get_seekable(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        // What can be fetched: all of it, once the duration is known.
        let d = media::with(
            scope,
            this,
            |e| if e.ready > 0 { e.duration } else { f64::NAN },
        );
        let r = if d.is_finite() && d > 0.0 {
            vec![(0.0, d)]
        } else {
            Vec::new()
        };
        Ok(new_ranges(scope, r))
    }

    fn get_ended(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(media::with(scope, this, |e| e.ended))
    }

    fn get_autoplay(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(flag(scope, this, "autoplay"))
    }

    fn set_autoplay(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_flag(scope, this, "autoplay", value);
        Ok(())
    }

    fn get_loop(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(flag(scope, this, "loop"))
    }

    fn set_loop(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_flag(scope, this, "loop", value);
        Ok(())
    }

    fn play<'s>(scope: &mut Scope<'s, '_>, this: NodeId) -> Result<Value<'s>> {
        media::play(scope, this)
    }

    fn pause(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        media::pause(scope, this);
        Ok(())
    }

    fn get_controls(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(flag(scope, this, "controls"))
    }

    fn set_controls(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_flag(scope, this, "controls", value);
        Ok(())
    }

    fn get_volume(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<f64> {
        Ok(media::with(scope, this, |e| e.volume))
    }

    fn set_volume(scope: &mut Scope<'_, '_>, this: NodeId, value: f64) -> Result<()> {
        if !(0.0..=1.0).contains(&value) {
            return Err(Error::Dom(
                "IndexSizeError",
                format!(
                    "Failed to set the 'volume' property on 'HTMLMediaElement': The volume provided ({value}) is outside the range [0, 1]."
                ),
            ));
        }
        let changed = media::with(scope, this, |e| {
            std::mem::replace(&mut e.volume, value) != value
        });
        if changed {
            events::fire(
                scope,
                crate::events::Target::Node(this),
                "volumechange",
                false,
                false,
            );
        }
        Ok(())
    }

    fn get_muted(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(media::with(scope, this, |e| e.muted))
    }

    fn set_muted(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        let changed = media::with(scope, this, |e| {
            std::mem::replace(&mut e.muted, value) != value
        });
        if changed {
            events::fire(
                scope,
                crate::events::Target::Node(this),
                "volumechange",
                false,
                false,
            );
        }
        Ok(())
    }

    fn get_default_muted(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(flag(scope, this, "muted"))
    }

    fn set_default_muted(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_flag(scope, this, "muted", value);
        Ok(())
    }
}
