//! `MessageChannel`: two entangled ports.

use super::Impl;
use super::generated::*;
use super::message_port;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub struct ChannelData {
    port1: PlatformRef,
    port2: PlatformRef,
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&ChannelData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let c = host
        .object::<ChannelData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&c))
}

impl MessageChannelImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        let port1 = message_port::new_port(&host, realm);
        let port2 = message_port::new_port(&host, realm);
        message_port::entangle(&host, port1, port2);
        Ok(host.new_object(realm, iface::MessageChannel, Box::new(ChannelData { port1, port2 })))
    }

    fn get_port1(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        with(scope, this, |c| c.port1)
    }

    fn get_port2(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        with(scope, this, |c| c.port2)
    }
}
