//! `VideoPlaybackQuality`. The engine shows no frames itself, and says so:
//! none decoded, none dropped.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub(crate) struct QualityData {
    pub created: f64,
}

impl VideoPlaybackQualityImpl for Impl {
    fn get_creation_time(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        let host = glue::host(scope);
        host.object::<QualityData>(this)
            .map(|q| q.created)
            .ok_or_else(|| Error::Type("Illegal invocation".into()))
    }

    fn get_dropped_video_frames(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(0)
    }

    fn get_total_video_frames(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(0)
    }
}
