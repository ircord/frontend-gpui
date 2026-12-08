//! `History`: one entry, the embedded page.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, PlatformRef, Result, Scope};

pub(crate) fn history(scope: &mut Scope<'_, '_>, realm: crate::host::RealmId) -> PlatformRef {
    let host = glue::host(scope);
    let doc = host.document_of(realm);
    host.same_object(doc, iface::History, || Box::new(()))
}

impl HistoryImpl for Impl {
    fn get_length(_: &mut Scope<'_, '_>, _: PlatformRef) -> Result<u32> {
        Ok(1)
    }
}
