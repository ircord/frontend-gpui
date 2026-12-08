//! `TextEncoder`: strings to UTF-8.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

impl TextEncoderImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(realm, iface::TextEncoder, Box::new(())))
    }

    fn get_encoding(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<String> {
        Ok("utf-8".into())
    }

    fn encode<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef, input: Option<String>) -> Result<Value<'s>> {
        values::uint8_array(scope, input.unwrap_or_default().into_bytes())
    }

    /// As much of `source` as fits whole into `destination`: `read` counts
    /// UTF-16 code units, `written` bytes.
    fn encode_into<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef, source: String, destination: Value<'s>) -> Result<Value<'s>> {
        if !destination.is_uint8_array() {
            return Err(Error::Type(
                "Failed to execute 'encodeInto' on 'TextEncoder': parameter 2 is not of type 'Uint8Array'.".into(),
            ));
        }
        let view = v8::Local::<v8::ArrayBufferView>::try_from(destination).map_err(|_| Error::Thrown)?;
        let room = view.byte_length();
        let mut bytes = 0;
        let mut read = 0;
        for c in source.chars() {
            if bytes + c.len_utf8() > room {
                break;
            }
            bytes += c.len_utf8();
            read += c.len_utf16();
        }
        values::write_view(scope, view, &source.as_bytes()[..bytes]);
        let read = values::number(scope, read as f64);
        let written = values::number(scope, bytes as f64);
        Ok(values::object(scope, &[("read", read), ("written", written)]).into())
    }
}
