//! `HTMLCanvasElement`. The engine has no canvas drawing: `getContext`
//! answers `null`, as a browser does for a context it cannot make, and
//! counts the miss.

use super::Impl;
use super::generated::*;
use super::html_element::{attr, parse_int, set_attr};
use crate::dom::NodeId;
use crate::js::glue::{self, Result, Scope, Value};

/// HTML's reflection of a non-negative `unsigned long` with a default:
/// values past 2³¹−1 read as the default.
fn size(scope: &mut Scope<'_, '_>, this: NodeId, name: &str, default: u32) -> u32 {
    attr(scope, this, name)
        .and_then(|v| parse_int(&v))
        .filter(|v| (0..=i64::from(i32::MAX)).contains(v))
        .map_or(default, |v| v as u32)
}

fn set_size(scope: &mut Scope<'_, '_>, this: NodeId, name: &str, value: u32, default: u32) {
    let value = if value > i32::MAX as u32 { default } else { value };
    set_attr(scope, this, name, Some(&value.to_string()));
}

impl HTMLCanvasElementImpl for Impl {
    fn get_width(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(size(scope, this, "width", 300))
    }

    fn set_width(scope: &mut Scope<'_, '_>, this: NodeId, value: u32) -> Result<()> {
        set_size(scope, this, "width", value, 300);
        Ok(())
    }

    fn get_height(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<u32> {
        Ok(size(scope, this, "height", 150))
    }

    fn set_height(scope: &mut Scope<'_, '_>, this: NodeId, value: u32) -> Result<()> {
        set_size(scope, this, "height", value, 150);
        Ok(())
    }

    fn get_context<'s>(scope: &mut Scope<'s, '_>, _this: NodeId, context_id: String, _options: Value<'s>) -> Result<Value<'s>> {
        glue::host(scope)
            .diagnostics
            .borrow_mut()
            .unimplemented(&format!("HTMLCanvasElement.getContext {context_id}"));
        Ok(v8::null(scope).into())
    }
}
