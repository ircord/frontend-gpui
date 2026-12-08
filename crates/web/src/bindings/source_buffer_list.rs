//! `SourceBufferList`: a media source's buffers. All of them are active:
//! each buffer holds one track.

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use crate::events::{self, Target};
use crate::js::glue::{self, PlatformRef, Result, Scope, Value};
use crate::media::MediaSourceData;

/// Which media source a list belongs to.
pub(crate) struct ListData {
    pub source: PlatformRef,
}

fn buffers(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Vec<PlatformRef> {
    let host = glue::host(scope);
    let Some(source) = host.object::<ListData>(this).map(|l| l.source) else {
        return Vec::new();
    };
    host.object::<MediaSourceData>(source)
        .map(|m| m.buffers.clone())
        .unwrap_or_default()
}

impl SourceBufferListImpl for Impl {
    handlers!(Target::from_platform, PlatformRef;
        get_onaddsourcebuffer set_onaddsourcebuffer "addsourcebuffer",
        get_onremovesourcebuffer set_onremovesourcebuffer "removesourcebuffer",
    );

    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        Ok(buffers(scope, this).len() as u32)
    }

    fn item(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        index: u32,
    ) -> Result<Option<PlatformRef>> {
        Ok(buffers(scope, this).get(index as usize).copied())
    }
}
