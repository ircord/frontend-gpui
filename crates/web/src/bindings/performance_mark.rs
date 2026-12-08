//! `PerformanceMark`: a named moment (User Timing).

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, PlatformRef, Result, Scope, Value};

impl PerformanceMarkImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, mark_name: String, mark_options: Value<'s>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        let data = super::performance::make_mark(scope, realm, mark_name, mark_options)?;
        // Made by script, not by `mark()`: not in the timeline.
        Ok(host.new_object(realm, iface::PerformanceMark, Box::new(data)))
    }

    fn get_detail<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        super::performance_entry::detail(scope, this)
    }
}
