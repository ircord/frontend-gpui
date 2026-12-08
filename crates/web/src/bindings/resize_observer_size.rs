//! `ResizeObserverSize`: a box's inline and block size (horizontal text,
//! so width and height).

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

fn size(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<(f64, f64)> {
    glue::host(scope)
        .object::<(f64, f64)>(this)
        .map(|s| *s)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

impl ResizeObserverSizeImpl for Impl {
    fn get_inline_size(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(size(scope, this)?.0)
    }

    fn get_block_size(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(size(scope, this)?.1)
    }
}
