//! `MediaError`: why a media element could not play.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub(crate) struct MediaErrorData {
    pub code: u16,
    pub message: String,
}

fn data<R>(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&MediaErrorData) -> R,
) -> Result<R> {
    let host = glue::host(scope);
    let d = host
        .object::<MediaErrorData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&d))
}

impl MediaErrorImpl for Impl {
    fn get_code(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        data(scope, this, |d| d.code as u32)
    }

    fn get_message(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        data(scope, this, |d| d.message.clone())
    }
}
