//! `TimeRanges`: a snapshot of buffered, played or seekable time.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub(crate) struct TimeRangesData(pub Vec<(f64, f64)>);

pub(crate) fn new_ranges(scope: &mut Scope<'_, '_>, ranges: Vec<(f64, f64)>) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface::TimeRanges, Box::new(TimeRangesData(ranges)))
}

fn at(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32, end: bool) -> Result<f64> {
    let host = glue::host(scope);
    let r = host
        .object::<TimeRangesData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    r.0.get(index as usize)
        .map(|x| if end { x.1 } else { x.0 })
        .ok_or_else(|| {
            Error::Dom(
                "IndexSizeError",
                format!("Failed to execute '{}' on 'TimeRanges': The index provided ({index}) is greater than or equal to the maximum bound ({}).", if end { "end" } else { "start" }, r.0.len()),
            )
        })
}

impl TimeRangesImpl for Impl {
    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        let host = glue::host(scope);
        Ok(host
            .object::<TimeRangesData>(this)
            .map_or(0, |r| r.0.len() as u32))
    }

    fn start(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<f64> {
        at(scope, this, index, false)
    }

    fn end(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<f64> {
        at(scope, this, index, true)
    }
}
