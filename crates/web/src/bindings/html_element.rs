//! `HTMLElement`, with the event handler attributes of
//! `GlobalEventHandlers`.

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::events::{self, Target};
use crate::js::glue::{Result, Scope, Value};

/// Getter and setter pairs for event handler attributes on `$this` targets.
macro_rules! handlers {
    ($target:expr, $this:ty; $($get:ident $set:ident $ty:literal),* $(,)?) => {
        $(
            fn $get<'s>(scope: &mut Scope<'s, '_>, this: $this) -> Result<Value<'s>> {
                Ok(events::get_handler(scope, $target(this), $ty))
            }
            fn $set<'s>(scope: &mut Scope<'s, '_>, this: $this, value: Value<'s>) -> Result<()> {
                events::set_handler(scope, $target(this), $ty, Some(value));
                Ok(())
            }
        )*
    };
}
pub(crate) use handlers;

impl HTMLElementImpl for Impl {
    handlers!(Target::Node, NodeId;
        get_onabort set_onabort "abort",
        get_onblur set_onblur "blur",
        get_onclick set_onclick "click",
        get_onerror set_onerror "error",
        get_onfocus set_onfocus "focus",
        get_onkeydown set_onkeydown "keydown",
        get_onkeyup set_onkeyup "keyup",
        get_onload set_onload "load",
        get_onmousedown set_onmousedown "mousedown",
        get_onmousemove set_onmousemove "mousemove",
        get_onmouseup set_onmouseup "mouseup",
        get_onresize set_onresize "resize",
        get_onscroll set_onscroll "scroll",
    );

    fn click(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<()> {
        events::fire_synthetic(scope, Target::Node(this), "click", true, true);
        Ok(())
    }

    fn get_hidden(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        Ok(crate::js::glue::host(scope).dom.borrow().has_attribute(this, "hidden"))
    }

    fn set_hidden(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        let host = crate::js::glue::host(scope);
        let mut dom = host.dom.borrow_mut();
        if value {
            dom.set_attribute(this, "hidden", "");
        } else {
            dom.remove_attribute(this, "hidden");
        }
        Ok(())
    }
}
