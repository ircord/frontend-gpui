//! `HTMLLinkElement`. Nothing a link names is fetched for script.

use super::Impl;
use super::element::token_list;
use super::generated::*;
use super::html_element::{cors_setting, reflect, set_attr};
use crate::dom::NodeId;
use crate::js::glue::{PlatformRef, Result, Scope};

/// `rel` tokens a link's `relList.supports` knows: those the engine acts
/// on. It fetches nothing a `<link>` names (no stylesheets, preloads or
/// connections), so none; `supports` answers false rather than claim the
/// work.
const REL: &[&str] = &[];

impl HTMLLinkElementImpl for Impl {
    reflect! {
        get_href set_href "href": url,
        get_rel set_rel "rel": string,
        get_as set_as "as": string,
        get_media set_media "media": string,
        get_hreflang set_hreflang "hreflang": string,
        get_type set_type "type": string,
    }

    fn get_cross_origin(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<String>> {
        Ok(cors_setting(scope, this))
    }

    fn set_cross_origin(scope: &mut Scope<'_, '_>, this: NodeId, value: Option<String>) -> Result<()> {
        set_attr(scope, this, "crossorigin", value.as_deref());
        Ok(())
    }

    fn get_rel_list(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(token_list(scope, this, iface::HTMLLinkElement, "rel", Some(REL)))
    }
}
