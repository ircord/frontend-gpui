//! `MimeTypeArray`: empty, like `PluginArray`.

use super::Impl;
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl MimeTypeArrayImpl for Impl {
    fn get_length(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(0)
    }

    fn item<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef, _index: u32) -> Result<Value<'s>> {
        Ok(v8::null(scope).into())
    }

    fn named_item<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef, _name: String) -> Result<Value<'s>> {
        Ok(v8::null(scope).into())
    }
}
