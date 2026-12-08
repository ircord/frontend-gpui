//! `SourceBufferList`: a media source's buffers (`sourceBuffers`), or
//! those of them whose first initialization segment came
//! (`activeSourceBuffers`).

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use crate::events::Target;
use crate::js::glue::{self, PlatformRef, Result, Scope};
use crate::media::{MediaSourceData, SourceBufferData};

/// Which media source a list belongs to.
pub(crate) struct ListData {
    pub source: PlatformRef,
    pub active: bool,
}

fn buffers(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Vec<PlatformRef> {
    let host = glue::host(scope);
    let Some((source, active)) = host.object::<ListData>(this).map(|l| (l.source, l.active)) else {
        return Vec::new();
    };
    let all = host
        .object::<MediaSourceData>(source)
        .map(|m| m.buffers.clone())
        .unwrap_or_default();
    if !active {
        return all;
    }
    all.into_iter()
        .filter(|b| host.object::<SourceBufferData>(*b).is_some_and(|d| d.active))
        .collect()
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
