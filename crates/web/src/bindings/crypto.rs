//! `Crypto`: random values from the operating system (through `ring`),
//! UUIDs, and `subtle` for digests.

use ring::rand::{SecureRandom, SystemRandom};

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

/// The most `getRandomValues` fills at once.
const MAX: usize = 65536;

pub(crate) fn random(buf: &mut [u8]) -> Result<()> {
    SystemRandom::new()
        .fill(buf)
        .map_err(|_| Error::Dom("OperationError", "The system has no random numbers to give.".into()))
}

impl CryptoImpl for Impl {
    fn get_subtle(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = host
            .objects
            .borrow()
            .get(this.id as usize)
            .and_then(|o| o.as_ref().map(|o| o.realm))
            .unwrap_or_else(|| glue::current_realm(scope));
        let doc = host.document_of(realm);
        Ok(host.same_object(doc, iface::SubtleCrypto, || Box::new(())))
    }

    fn get_random_values<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef, array: Value<'s>) -> Result<Value<'s>> {
        let integer = array.is_int8_array()
            || array.is_uint8_array()
            || array.is_uint8_clamped_array()
            || array.is_int16_array()
            || array.is_uint16_array()
            || array.is_int32_array()
            || array.is_uint32_array()
            || array.is_big_int64_array()
            || array.is_big_uint64_array();
        let view = v8::Local::<v8::ArrayBufferView>::try_from(array).map_err(|_| {
            Error::Type("Failed to execute 'getRandomValues' on 'Crypto': parameter 1 is not of type 'ArrayBufferView'.".into())
        })?;
        if !integer {
            return Err(Error::Dom(
                "TypeMismatchError",
                "Failed to execute 'getRandomValues' on 'Crypto': The provided ArrayBufferView is of type 'Float32', which is not an integer array type.".into(),
            ));
        }
        let len = view.byte_length();
        if len > MAX {
            return Err(Error::Dom(
                "QuotaExceededError",
                format!("Failed to execute 'getRandomValues' on 'Crypto': The ArrayBufferView's byte length ({len}) exceeds the number of bytes of entropy available via this API ({MAX})."),
            ));
        }
        let mut buf = vec![0; len];
        random(&mut buf)?;
        values::write_view(scope, view, &buf);
        Ok(array)
    }

    fn random_uuid(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<String> {
        let mut b = [0u8; 16];
        random(&mut b)?;
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
        Ok(format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        ))
    }
}
