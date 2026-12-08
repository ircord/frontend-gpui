//! `PerformanceNavigation` (legacy): every page here is a fresh
//! navigation without redirects counted.

use super::Impl;
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};
use crate::js::values;

impl PerformanceNavigationImpl for Impl {
    fn get_type(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(0)
    }

    fn get_redirect_count(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(0)
    }

    fn to_json<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef) -> Result<Value<'s>> {
        let zero = values::number(scope, 0.0);
        Ok(values::object(scope, &[("type", zero), ("redirectCount", zero)]).into())
    }
}
