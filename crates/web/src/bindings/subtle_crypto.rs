//! `SubtleCrypto`: digests only (SHA-1 and SHA-2, through `ring`). What
//! else Web Cryptography offers is not declared.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

fn digest<'s>(scope: &mut Scope<'s, '_>, algorithm: Value<'s>, data: Value<'s>) -> Result<Value<'s>> {
    let name = if algorithm.is_string() {
        glue::to_string(scope, algorithm)?
    } else if algorithm.is_object() {
        values::string_member(scope, algorithm, "name")?
            .ok_or_else(|| Error::Type("Algorithm: name: Missing or not a string".into()))?
    } else {
        return Err(Error::Type("Algorithm: Not an object".into()));
    };
    let algorithm = match name.to_ascii_uppercase().as_str() {
        "SHA-1" => &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        "SHA-256" => &ring::digest::SHA256,
        "SHA-384" => &ring::digest::SHA384,
        "SHA-512" => &ring::digest::SHA512,
        _ => return Err(Error::Dom("NotSupportedError", "Algorithm: Unrecognized name".into())),
    };
    let bytes = values::bytes(data).ok_or_else(|| {
        Error::Type("Failed to execute 'digest' on 'SubtleCrypto': parameter 2 is not of type '(ArrayBuffer or ArrayBufferView)'.".into())
    })?;
    let d = ring::digest::digest(algorithm, &bytes);
    Ok(values::array_buffer(scope, d.as_ref().to_vec()).into())
}

impl SubtleCryptoImpl for Impl {
    fn digest<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef, algorithm: Value<'s>, data: Value<'s>) -> Result<Value<'s>> {
        // Errors reject the promise; nothing is thrown.
        let result = digest(scope, algorithm, data);
        values::settled(scope, result)
    }
}
