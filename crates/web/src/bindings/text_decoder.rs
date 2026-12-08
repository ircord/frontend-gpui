//! `TextDecoder`: bytes to strings in any encoding of the Encoding
//! Standard, through `encoding_rs`, which implements that standard.

use std::cell::RefCell;

use encoding_rs::{CoderResult, Decoder, DecoderResult, Encoding};

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

pub struct DecoderData {
    encoding: &'static Encoding,
    fatal: bool,
    ignore_bom: bool,
    /// The decoder of a stream in progress.
    stream: RefCell<Option<Decoder>>,
}

impl DecoderData {
    fn fresh(&self) -> Decoder {
        if self.ignore_bom {
            self.encoding.new_decoder_without_bom_handling()
        } else {
            self.encoding.new_decoder_with_bom_removal()
        }
    }
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&DecoderData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let d = host
        .object::<DecoderData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&d))
}

impl TextDecoderImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, label: Option<String>, options: Value<'s>) -> Result<PlatformRef> {
        let label = label.unwrap_or_else(|| "utf-8".into());
        let encoding = Encoding::for_label(label.trim().as_bytes())
            .filter(|e| *e != encoding_rs::REPLACEMENT)
            .ok_or_else(|| {
                Error::Range(format!(
                    "Failed to construct 'TextDecoder': The encoding label provided ('{label}') is invalid."
                ))
            })?;
        let fatal = values::bool_member(scope, options, "fatal", false)?;
        let ignore_bom = values::bool_member(scope, options, "ignoreBOM", false)?;
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(
            realm,
            iface::TextDecoder,
            Box::new(DecoderData {
                encoding,
                fatal,
                ignore_bom,
                stream: RefCell::new(None),
            }),
        ))
    }

    fn get_encoding(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |d| d.encoding.name().to_ascii_lowercase())
    }

    fn get_fatal(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |d| d.fatal)
    }

    fn get_ignore_bom(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<bool> {
        with(scope, this, |d| d.ignore_bom)
    }

    fn decode<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, input: Value<'s>, options: Value<'s>) -> Result<String> {
        let bytes = if input.is_undefined() {
            Vec::new()
        } else {
            values::bytes(input).ok_or_else(|| {
                Error::Type("Failed to execute 'decode' on 'TextDecoder': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.".into())
            })?
        };
        let stream = values::bool_member(scope, options, "stream", false)?;
        with(scope, this, |d| {
            let mut decoder = d.stream.borrow_mut().take().unwrap_or_else(|| d.fresh());
            let last = !stream;
            let mut out = String::with_capacity(decoder.max_utf8_buffer_length(bytes.len()).unwrap_or(bytes.len() * 3 + 16));
            if d.fatal {
                let (result, _) = decoder.decode_to_string_without_replacement(&bytes, &mut out, last);
                if let DecoderResult::Malformed(_, _) = result {
                    return Err(Error::Type(
                        "Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid.".into(),
                    ));
                }
            } else {
                let (result, _, _) = decoder.decode_to_string(&bytes, &mut out, last);
                debug_assert!(matches!(result, CoderResult::InputEmpty));
            }
            if stream {
                *d.stream.borrow_mut() = Some(decoder);
            }
            Ok(out)
        })?
    }
}
