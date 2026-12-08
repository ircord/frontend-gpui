//! `HTMLVideoElement`: its size attributes and the picture size: the
//! system player's (`crate::video`) where the page has one, otherwise what
//! the media header gave (`crate::media`).

use super::Impl;
use super::generated::*;
use super::video_playback_quality::QualityData;
use crate::dom::NodeId;
use crate::js::glue::{self, PlatformRef, Result, Scope};
use crate::media;

fn number(scope: &mut Scope<'_, '_>, node: NodeId, name: &str) -> u32 {
    glue::host(scope)
        .dom
        .borrow()
        .attribute(node, name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

fn set(scope: &mut Scope<'_, '_>, node: NodeId, name: &str, value: &str) {
    glue::host(scope)
        .dom
        .borrow_mut()
        .set_attribute(node, name, value);
}

impl HTMLVideoElementImpl for Impl {
    fn get_width(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(number(scope, this, "width"))
    }

    fn set_width(scope: &mut Scope<'_, '_>, this: NodeId, value: u32) -> Result<()> {
        set(scope, this, "width", &value.to_string());
        Ok(())
    }

    fn get_height(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(number(scope, this, "height"))
    }

    fn set_height(scope: &mut Scope<'_, '_>, this: NodeId, value: u32) -> Result<()> {
        set(scope, this, "height", &value.to_string());
        Ok(())
    }

    fn get_video_width(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        if glue::host(scope).videos.borrow().plays() && !media::in_shell(scope, this) {
            let host = glue::host(scope);
            return Ok(crate::video::read(&host, this, |e| e.video_width()).unwrap_or(0));
        }
        Ok(media::with(scope, this, |e| {
            if e.ready > 0 { e.size.0 } else { 0 }
        }))
    }

    fn get_video_height(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        if glue::host(scope).videos.borrow().plays() && !media::in_shell(scope, this) {
            let host = glue::host(scope);
            return Ok(crate::video::read(&host, this, |e| e.video_height()).unwrap_or(0));
        }
        Ok(media::with(scope, this, |e| {
            if e.ready > 0 { e.size.1 } else { 0 }
        }))
    }

    fn get_poster(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        let Some(v) = dom.attribute(this, "poster") else {
            return Ok(String::new());
        };
        let base = dom
            .document_data(dom.node(this).owner)
            .and_then(|d| d.url.clone());
        Ok(base
            .and_then(|b| b.join(v).ok())
            .map(|u| u.to_string())
            .unwrap_or_else(|| v.to_string()))
    }

    fn set_poster(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set(scope, this, "poster", &value);
        Ok(())
    }

    fn get_plays_inline(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(glue::host(scope)
            .dom
            .borrow()
            .has_attribute(this, "playsinline"))
    }

    fn set_plays_inline(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        let host = glue::host(scope);
        let mut dom = host.dom.borrow_mut();
        if value {
            dom.set_attribute(this, "playsinline", "");
        } else {
            dom.remove_attribute(this, "playsinline");
        }
        Ok(())
    }

    fn get_video_playback_quality(scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        let created = host.now_ms();
        Ok(host.new_object(
            realm,
            iface::VideoPlaybackQuality,
            Box::new(QualityData { created }),
        ))
    }
}
