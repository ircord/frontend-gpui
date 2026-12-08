//! `HTMLMediaElement`: on the system's player (`crate::video`) where the
//! page has one (`Config::video`, set in the engine the app starts), and
//! otherwise the shell in `crate::media`, which fetches and keeps time but
//! decodes nothing. An element given a `MediaSource` always plays in the
//! shell, through the page's decoders (`crate::media`), whatever the
//! system's player.

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use super::media_error::MediaErrorData;
use super::time_ranges::new_ranges;
use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::media;
use crate::video;
use ircord_web_media::{MediaElement, Rejection};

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

/// A player that exists follows `loop` and `autoplay` as they change.
fn follow_attributes(scope: &mut Scope<'_, '_>, node: NodeId) {
    if on_system(scope, node) && read(scope, node, |_| ()).is_some() {
        sys(scope, node, |_| ());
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

/// Whether the element plays on the system's player: the page has one,
/// and the element plays no media source.
fn on_system(scope: &mut Scope<'_, '_>, node: NodeId) -> bool {
    glue::host(scope).videos.borrow().plays() && !media::in_shell(scope, node)
}

/// Whether `src` names a media source of the page: the element then
/// plays it in the shell, not on the system's player.
fn names_media_source(scope: &mut Scope<'_, '_>, node: NodeId) -> bool {
    let host = glue::host(scope);
    media::src_url(&host, node).is_some_and(|u| crate::fetch::media_source_for_url(scope, &u).is_some())
}

/// Load the element in the shell, letting go of a system player it had.
fn load_in_shell(scope: &mut Scope<'_, '_>, node: NodeId) {
    let host = glue::host(scope);
    if host.videos.borrow().plays() {
        video::forget(&host, node);
        media::with(scope, node, |e| e.shell = true);
    }
    media::load(scope, node);
}

/// The element's player state, if it has a player yet.
fn read<R>(scope: &mut Scope<'_, '_>, node: NodeId, f: impl FnOnce(&MediaElement) -> R) -> Option<R> {
    video::read(&glue::host(scope), node, f)
}

/// Run `f` on the element's player, made on first use, after bringing it
/// up to date with the content attributes it follows: `loop`, `autoplay`,
/// and `src` (a changed `src` runs the load algorithm, as setting the
/// attribute does; `f` is told whether it did). `None` without a player:
/// the app has been asked for the card.
fn sys_loaded<R>(
    scope: &mut Scope<'_, '_>,
    node: NodeId,
    f: impl FnOnce(&mut MediaElement, bool) -> R,
) -> Option<R> {
    let host = glue::host(scope);
    let (looping, autoplay) = {
        let dom = host.dom.borrow();
        (dom.has_attribute(node, "loop"), dom.has_attribute(node, "autoplay"))
    };
    let src = media::src_url(&host, node);
    video::with(&host, node, |e| {
        e.set_loop(looping);
        e.set_autoplay(autoplay);
        let loaded = match src.as_deref() {
            Some(u) if e.src() != Some(u) => {
                e.set_src(Some(u));
                true
            }
            None if e.src().is_some() => {
                e.set_src(None);
                false
            }
            _ => false,
        };
        f(e, loaded)
    })
}

fn sys<R>(scope: &mut Scope<'_, '_>, node: NodeId, f: impl FnOnce(&mut MediaElement) -> R) -> Option<R> {
    sys_loaded(scope, node, |e, _| f(e))
}

/// A setter the player refused.
fn refused(r: Rejection, what: &str) -> Error {
    Error::Dom(
        r.name(),
        format!("Failed to set the '{what}' property on 'HTMLMediaElement'."),
    )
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
        let error = if on_system(scope, this) {
            read(scope, this, |e| {
                e.error().map(|m| (m.code as u16, m.message.clone()))
            })
            .flatten()
        } else {
            media::with(scope, this, |e| e.error.clone())
        };
        let Some((code, message)) = error else {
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
        let plays = glue::host(scope).videos.borrow().plays();
        if plays && !names_media_source(scope, this) {
            if media::in_shell(scope, this) {
                media::unload(scope, this);
            }
            sys(scope, this, |_| ());
        } else {
            load_in_shell(scope, this);
        }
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
        let given = g.is_some();
        let media_source = g.as_ref().is_some_and(|g| {
            let v = v8::Local::new(scope, g);
            glue::to_platform(scope, v, iface::MediaSource, "srcObject").is_ok()
        });
        media::with(scope, this, |e| e.src_object = g);
        let plays = glue::host(scope).videos.borrow().plays();
        if plays && !media_source {
            // The load algorithm: a media source it played here detaches,
            // and what `src` names plays on the system's player.
            if media::in_shell(scope, this) {
                media::unload(scope, this);
                if !given && media::src_url(&glue::host(scope), this).is_some() {
                    sys(scope, this, |_| ());
                }
            }
            if given {
                video::give_up(
                    &glue::host(scope),
                    "a media object (srcObject) does not play on the system's player".into(),
                );
            }
            return Ok(());
        }
        load_in_shell(scope, this);
        Ok(())
    }

    fn get_current_src(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        if on_system(scope, this) {
            return Ok(read(scope, this, |e| e.current_src().to_string()).unwrap_or_default());
        }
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
        if on_system(scope, this) {
            return Ok(read(scope, this, |e| e.network_state() as u32).unwrap_or(0));
        }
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
        let r = if on_system(scope, this) {
            read(scope, this, MediaElement::buffered).unwrap_or_default()
        } else {
            media::buffered(scope, this)
        };
        Ok(new_ranges(scope, r))
    }

    fn load(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        let plays = glue::host(scope).videos.borrow().plays();
        if plays && !names_media_source(scope, this) {
            if media::in_shell(scope, this) {
                media::unload(scope, this);
            }
            sys_loaded(scope, this, |e, loaded| {
                if !loaded {
                    e.load()
                }
            });
            return Ok(());
        }
        load_in_shell(scope, this);
        Ok(())
    }

    fn can_play_type(_scope: &mut Scope<'_, '_>, _this: NodeId, r#type: String) -> Result<String> {
        Ok(media::can_play_type(&r#type).into())
    }

    fn get_ready_state(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        if on_system(scope, this) {
            return Ok(read(scope, this, |e| e.ready_state() as u32).unwrap_or(0));
        }
        Ok(media::with(scope, this, |e| e.ready as u32))
    }

    fn get_seeking(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::seeking).unwrap_or(false));
        }
        Ok(media::with(scope, this, |e| e.seeking))
    }

    fn get_current_time(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<f64> {
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::current_time).unwrap_or(0.0));
        }
        Ok(media::with(scope, this, |e| e.time))
    }

    fn set_current_time(scope: &mut Scope<'_, '_>, this: NodeId, value: f64) -> Result<()> {
        let t = finite("currentTime", value)?;
        if on_system(scope, this) {
            sys(scope, this, |e| e.set_current_time(t));
            return Ok(());
        }
        media::seek(scope, this, t);
        Ok(())
    }

    fn fast_seek(scope: &mut Scope<'_, '_>, this: NodeId, time: f64) -> Result<()> {
        let t = finite("currentTime", time)?;
        if on_system(scope, this) {
            sys(scope, this, |e| e.set_current_time(t));
            return Ok(());
        }
        media::seek(scope, this, t);
        Ok(())
    }

    fn get_duration(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<f64> {
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::duration).unwrap_or(f64::NAN));
        }
        Ok(media::with(scope, this, |e| e.duration))
    }

    fn get_paused(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::paused).unwrap_or(true));
        }
        Ok(media::with(scope, this, |e| e.paused))
    }

    fn get_default_playback_rate(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<f64> {
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::default_playback_rate).unwrap_or(1.0));
        }
        Ok(media::with(scope, this, |e| e.default_rate))
    }

    fn set_default_playback_rate(
        scope: &mut Scope<'_, '_>,
        this: NodeId,
        value: f64,
    ) -> Result<()> {
        let v = finite("defaultPlaybackRate", value)?;
        if on_system(scope, this) {
            return match sys(scope, this, |e| e.set_default_playback_rate(v)) {
                Some(Err(r)) => Err(refused(r, "defaultPlaybackRate")),
                _ => Ok(()),
            };
        }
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
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::playback_rate).unwrap_or(1.0));
        }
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
        if on_system(scope, this) {
            // The system's player may not play every rate: the page hears
            // that the speed did not change.
            return match sys(scope, this, |e| e.set_playback_rate(v)) {
                Some(Err(r)) => Err(refused(r, "playbackRate")),
                _ => Ok(()),
            };
        }
        let changed = media::with(scope, this, |e| std::mem::replace(&mut e.rate, v) != v);
        media::sync_decoder(scope, this);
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
        // The system's player does not say what it played: empty there.
        let r = if on_system(scope, this) {
            Vec::new()
        } else {
            media::with(scope, this, |e| e.played.clone())
        };
        Ok(new_ranges(scope, r))
    }

    fn get_seekable(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        if on_system(scope, this) {
            let r = read(scope, this, MediaElement::seekable).unwrap_or_default();
            return Ok(new_ranges(scope, r));
        }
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
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::ended).unwrap_or(false));
        }
        Ok(media::with(scope, this, |e| e.ended))
    }

    fn get_autoplay(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(flag(scope, this, "autoplay"))
    }

    fn set_autoplay(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_flag(scope, this, "autoplay", value);
        follow_attributes(scope, this);
        Ok(())
    }

    fn get_loop(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(flag(scope, this, "loop"))
    }

    fn set_loop(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        set_flag(scope, this, "loop", value);
        follow_attributes(scope, this);
        Ok(())
    }

    fn play<'s>(scope: &mut Scope<'s, '_>, this: NodeId) -> Result<Value<'s>> {
        if on_system(scope, this) {
            let host = glue::host(scope);
            if sys(scope, this, |_| ()).is_some()
                && let Some(p) = video::play(scope, &host, this)
            {
                return Ok(p.into());
            }
            // No player: the card is on its way.
            let resolver = v8::PromiseResolver::new(scope).ok_or(Error::Thrown)?;
            let e = media::dom_exception(
                scope,
                "NotSupportedError",
                "The element has no supported sources.",
            );
            resolver.reject(scope, e);
            return Ok(resolver.get_promise(scope).into());
        }
        media::play(scope, this)
    }

    fn pause(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        if on_system(scope, this) {
            sys(scope, this, MediaElement::pause);
            return Ok(());
        }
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
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::volume).unwrap_or(1.0));
        }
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
        if on_system(scope, this) {
            sys(scope, this, |e| e.set_volume(value));
            return Ok(());
        }
        let changed = media::with(scope, this, |e| {
            std::mem::replace(&mut e.volume, value) != value
        });
        media::sync_decoder(scope, this);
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
        if on_system(scope, this) {
            return Ok(read(scope, this, MediaElement::muted).unwrap_or(false));
        }
        Ok(media::with(scope, this, |e| e.muted))
    }

    fn set_muted(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        if on_system(scope, this) {
            sys(scope, this, |e| e.set_muted(value));
            return Ok(());
        }
        let changed = media::with(scope, this, |e| {
            std::mem::replace(&mut e.muted, value) != value
        });
        media::sync_decoder(scope, this);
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
