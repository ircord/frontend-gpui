//! `SVGElement`: what SVG elements share with HTML ones (focus, `dataset`,
//! `style`, the event handlers).

use super::Impl;
use super::generated::*;
use super::html_element::{dataset, global_event_handlers, reflect, set_attr, style, tab_index};
use crate::dom::{NodeId, ns};
use crate::events::Target;
use crate::js::glue::{self, PlatformRef, Result, Scope, Value};

/// The nearest `svg` element around `this`, not counting itself.
fn outer_svg(scope: &mut Scope<'_, '_>, this: NodeId) -> Option<NodeId> {
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    dom.ancestors(this).find(|a| {
        dom.node(*a)
            .element()
            .is_some_and(|e| e.name.ns == ns!(svg) && &*e.name.local == "svg")
    })
}

impl SVGElementImpl for Impl {
    global_event_handlers!(Target::Node, NodeId);

    reflect! {
        get_nonce set_nonce "nonce": string,
        get_autofocus set_autofocus "autofocus": bool,
    }

    fn get_owner_svg_element(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(outer_svg(scope, this))
    }

    fn get_viewport_element(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<Option<NodeId>> {
        Ok(outer_svg(scope, this))
    }

    fn get_dataset(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(dataset(scope, this))
    }

    fn get_tab_index(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<i32> {
        Ok(tab_index(scope, this))
    }

    fn set_tab_index(scope: &mut Scope<'_, '_>, this: NodeId, value: i32) -> Result<()> {
        set_attr(scope, this, "tabindex", Some(&value.to_string()));
        Ok(())
    }

    fn focus<'s>(scope: &mut Scope<'s, '_>, this: NodeId, _options: Value<'s>) -> Result<()> {
        super::html_element::focus(scope, this);
        Ok(())
    }

    fn blur(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        super::html_element::blur(scope, this);
        Ok(())
    }

    fn get_style(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<PlatformRef> {
        Ok(style(scope, this))
    }
}
