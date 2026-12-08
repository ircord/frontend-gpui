//! `HTMLImageElement` and `new Image()`. The engine does not fetch
//! pictures for script: an image is never loaded, so it has no natural
//! size, counts as complete (broken) and cannot be decoded. Each source
//! script gives it fails with a trusted `error` event, counted as
//! unimplemented (`attr::changed`).

use super::Impl;
use super::generated::*;
use super::html_element::{cors_setting, enumerated, reflect, set_attr, url_attr};
use crate::dom::NodeId;
use crate::js::glue::{self, Result, Scope, Value};

impl HTMLImageElementImpl for Impl {
    fn factory_image(scope: &mut Scope<'_, '_>, width: Option<u32>, height: Option<u32>) -> Result<NodeId> {
        let host = glue::host(scope);
        let doc = host.document_of(glue::current_realm(scope));
        let img = host.dom.borrow_mut().create_html_element(doc, "img");
        if let Some(w) = width {
            set_attr(scope, img, "width", Some(&w.to_string()));
        }
        if let Some(h) = height {
            set_attr(scope, img, "height", Some(&h.to_string()));
        }
        Ok(img)
    }

    reflect! {
        get_alt set_alt "alt": string,
        get_src set_src "src": url,
        get_srcset set_srcset "srcset": string,
        get_sizes set_sizes "sizes": string,
        get_use_map set_use_map "usemap": string,
        get_is_map set_is_map "ismap": bool,
        get_width set_width "width": u32,
        get_height set_height "height": u32,
    }

    fn get_cross_origin(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(cors_setting(scope, this))
    }

    fn set_cross_origin(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<String>) -> Result<()> {
        set_attr(scope, this, "crossorigin", value.as_deref());
        Ok(())
    }

    fn get_natural_width(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<u32> {
        Ok(0)
    }

    fn get_natural_height(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<u32> {
        Ok(0)
    }

    fn get_complete(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<bool> {
        Ok(true)
    }

    fn get_current_src(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(url_attr(scope, this, "src"))
    }

    fn get_referrer_policy(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(
            scope,
            this,
            "referrerpolicy",
            &[
                "no-referrer",
                "no-referrer-when-downgrade",
                "same-origin",
                "origin",
                "strict-origin",
                "origin-when-cross-origin",
                "strict-origin-when-cross-origin",
                "unsafe-url",
            ],
            "",
            "",
        ))
    }

    fn set_referrer_policy(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "referrerpolicy", Some(&value));
        Ok(())
    }

    fn get_decoding(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(scope, this, "decoding", &["sync", "async", "auto"], "auto", "auto"))
    }

    fn set_decoding(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "decoding", Some(&value));
        Ok(())
    }

    fn get_loading(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(scope, this, "loading", &["lazy", "eager"], "eager", "eager"))
    }

    fn set_loading(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "loading", Some(&value));
        Ok(())
    }

    fn get_fetch_priority(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(scope, this, "fetchpriority", &["high", "low", "auto"], "auto", "auto"))
    }

    fn set_fetch_priority(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "fetchpriority", Some(&value));
        Ok(())
    }

    fn decode<'s>(scope: &mut Scope<'s, '_>, _this: NodeId) -> Result<Value<'s>> {
        let e = glue::dom_exception(scope, "EncodingError", "The image was not loaded.");
        glue::settled(scope, e, true)
    }
}
