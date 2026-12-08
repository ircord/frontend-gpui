//! `PerformanceMeasure`: the time between two moments (User Timing).

use super::Impl;
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl PerformanceMeasureImpl for Impl {
    fn get_detail<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        super::performance_entry::detail(scope, this)
    }
}
