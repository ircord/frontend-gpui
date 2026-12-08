//! `IdleDeadline`: how long an idle callback may run.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub struct Deadline {
    /// When the idle period ends, on the page's clock (ms).
    pub at: f64,
}

impl IdleDeadlineImpl for Impl {
    fn time_remaining(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let host = glue::host(scope);
        let at = host
            .object::<Deadline>(this)
            .map(|d| d.at)
            .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
        Ok((at - host.now_ms()).max(0.0))
    }

    fn get_did_timeout(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<bool> {
        Ok(false)
    }
}
