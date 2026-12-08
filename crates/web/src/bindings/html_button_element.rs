//! `HTMLButtonElement`.

use super::Impl;
use super::generated::*;
use super::html_element::{enumerated, reflect, set_attr};
use crate::dom::NodeId;
use crate::js::glue::{Result, Scope};

impl HTMLButtonElementImpl for Impl {
    reflect! {
        get_disabled set_disabled "disabled": bool,
        get_name set_name "name": string,
        get_value set_value "value": string,
    }

    fn get_type(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(scope, this, "type", &["submit", "reset", "button"], "submit", "submit"))
    }

    fn set_type(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "type", Some(&value));
        Ok(())
    }
}
