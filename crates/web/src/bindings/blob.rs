//! `Blob`: bytes with a type, kept in memory (`fetch::BlobData`).

use std::rc::Rc;

use super::Impl;
use super::generated::*;
use crate::fetch::{self, BlobData, Body, BodyState, Consume};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

fn data(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<BlobData> {
    glue::host(scope)
        .object::<BlobData>(this)
        .map(|b| b.clone())
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

/// A read of the whole blob, which is always there.
fn read<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, how: Consume) -> Result<Value<'s>> {
    let b = data(scope, this)?;
    let body: Body = BodyState::complete(b.bytes.to_vec(), b.ty);
    fetch::consume(scope, &body, how)
}

/// A relative index as `slice` takes it: negative from the end, clamped.
fn relative(i: Option<f64>, len: usize, default: usize) -> usize {
    match i {
        None => default,
        Some(i) if i.is_nan() => 0,
        Some(i) if i < 0.0 => (len as f64 + i).max(0.0) as usize,
        Some(i) => (i.min(len as f64)) as usize,
    }
}

impl BlobImpl for Impl {
    fn construct<'s>(
        scope: &mut Scope<'s, '_>,
        blob_parts: Value<'s>,
        options: Value<'s>,
    ) -> Result<PlatformRef> {
        let mut bytes = Vec::new();
        if !blob_parts.is_undefined() {
            let parts =
                glue::to_sequence(scope, blob_parts, "Failed to construct 'Blob'", |_, v| {
                    Ok(v)
                })?;
            for part in parts {
                if let Some(b) = fetch::blob_of(scope, part) {
                    bytes.extend_from_slice(&b.bytes);
                } else if let Some(buf) = fetch::buffer_bytes(part) {
                    bytes.extend_from_slice(&buf);
                } else {
                    bytes.extend_from_slice(glue::to_string(scope, part)?.as_bytes());
                }
            }
        }
        let mut ty = String::new();
        if let Ok(obj) = v8::Local::<v8::Object>::try_from(options) {
            let k = glue::name(scope, "type");
            let v = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
            if !v.is_undefined() {
                ty = fetch::blob_type(&glue::to_string(scope, v)?);
            }
        }
        Ok(fetch::new_blob(
            scope,
            BlobData {
                bytes: Rc::new(bytes),
                ty,
            },
        ))
    }

    fn get_size(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<f64> {
        Ok(data(scope, this)?.bytes.len() as f64)
    }

    fn get_type(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(data(scope, this)?.ty)
    }

    fn slice(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        start: Option<f64>,
        end: Option<f64>,
        content_type: Option<String>,
    ) -> Result<PlatformRef> {
        let b = data(scope, this)?;
        let len = b.bytes.len();
        let from = relative(start, len, 0);
        let to = relative(end, len, len).max(from);
        Ok(fetch::new_blob(
            scope,
            BlobData {
                bytes: Rc::new(b.bytes[from..to].to_vec()),
                ty: content_type
                    .map(|t| fetch::blob_type(&t))
                    .unwrap_or_default(),
            },
        ))
    }

    fn text<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        read(scope, this, Consume::Text)
    }

    fn array_buffer<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        read(scope, this, Consume::ArrayBuffer)
    }

    fn bytes<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        read(scope, this, Consume::Bytes)
    }
}
