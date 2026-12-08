//! HTML's structured clone (`postMessage`, `structuredClone`) on V8's own
//! serializer, which knows every JavaScript type. Of the platform's
//! objects only a `MessagePort` in the transfer list goes across; any
//! other is a `DataCloneError`. Transferred `ArrayBuffer`s move: the
//! sender's is detached.

use v8::{ValueDeserializerHelper, ValueSerializerHelper};

use crate::bindings::generated::iface;
use crate::host::RealmId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

/// A value on its way to another realm (or the same one).
pub struct Serialized {
    bytes: Vec<u8>,
    /// The contents of the transferred buffers, by transfer index.
    buffers: Vec<Vec<u8>>,
    /// The ports the receiver gets, by transfer index: new ports in the
    /// receiving realm, entangled where the sent ones were.
    pub ports: Vec<PlatformRef>,
}

struct Writer {
    /// Ids of the ports being transferred, by index.
    ports: Vec<u32>,
}

impl v8::ValueSerializerImpl for Writer {
    fn throw_data_clone_error<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        message: v8::Local<'s, v8::String>,
    ) {
        let m = message.to_rust_string_lossy(scope);
        let e = glue::dom_exception(scope, "DataCloneError", &m);
        scope.throw_exception(e);
    }

    fn write_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        object: v8::Local<'s, v8::Object>,
        out: &dyn ValueSerializerHelper,
    ) -> Option<bool> {
        if let Some((i, id)) = glue::fields(scope, object)
            && i == iface::MessagePort
            && let Some(at) = self.ports.iter().position(|p| *p == id)
        {
            out.write_uint32(at as u32);
            return Some(true);
        }
        let name = glue::fields(scope, object)
            .and_then(|(i, _)| crate::bindings::generated::NAMES.get(i as usize).copied())
            .unwrap_or("object");
        let e = glue::dom_exception(
            scope,
            "DataCloneError",
            &format!("{name} object could not be cloned."),
        );
        scope.throw_exception(e);
        None
    }
}

struct Reader {
    ports: Vec<PlatformRef>,
}

impl v8::ValueDeserializerImpl for Reader {
    fn read_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        input: &dyn ValueDeserializerHelper,
    ) -> Option<v8::Local<'s, v8::Object>> {
        let mut at = 0;
        if !input.read_uint32(&mut at) {
            return None;
        }
        let port = *self.ports.get(at as usize)?;
        glue::wrap_platform(scope, port).ok()
    }
}

/// What a transfer list (`sequence<object>`, as a value) holds.
struct Transfer<'s> {
    ports: Vec<PlatformRef>,
    buffers: Vec<v8::Local<'s, v8::ArrayBuffer>>,
}

fn transfer_list<'s>(scope: &mut Scope<'s, '_>, list: Value<'s>) -> Result<Transfer<'s>> {
    let mut out = Transfer {
        ports: Vec::new(),
        buffers: Vec::new(),
    };
    if list.is_null_or_undefined() {
        return Ok(out);
    }
    let items = glue::to_sequence(scope, list, "transfer", |_, v| Ok(v))?;
    for v in items {
        if let Ok(b) = v8::Local::<v8::ArrayBuffer>::try_from(v) {
            if out.buffers.contains(&b) {
                return Err(Error::Dom(
                    "DataCloneError",
                    "ArrayBuffer at index is a duplicate.".into(),
                ));
            }
            if b.was_detached() {
                return Err(Error::Dom(
                    "DataCloneError",
                    "An ArrayBuffer is detached and could not be cloned.".into(),
                ));
            }
            out.buffers.push(b);
            continue;
        }
        let port = v8::Local::<v8::Object>::try_from(v)
            .ok()
            .and_then(|o| glue::fields(scope, o))
            .filter(|(i, _)| *i == iface::MessagePort);
        match port {
            Some((i, id)) => {
                let r = PlatformRef { iface: i, id };
                if out.ports.contains(&r) {
                    return Err(Error::Dom(
                        "DataCloneError",
                        "Message port is a duplicate.".into(),
                    ));
                }
                out.ports.push(r);
            }
            None => {
                return Err(Error::Dom(
                    "DataCloneError",
                    "Value at index is not a transferable type.".into(),
                ));
            }
        }
    }
    Ok(out)
}

/// The `transfer` member of a `StructuredSerializeOptions` dictionary.
pub fn transfer_option<'s>(scope: &mut Scope<'s, '_>, options: Value<'s>) -> Result<Value<'s>> {
    Ok(values::member(scope, options, "transfer")?.unwrap_or_else(|| v8::undefined(scope).into()))
}

/// Serialize `value` with `transfer` for `to`, the realm that will read it.
pub fn serialize<'s>(
    scope: &mut Scope<'s, '_>,
    value: Value<'s>,
    transfer: Value<'s>,
    to: RealmId,
) -> Result<Serialized> {
    let t = transfer_list(scope, transfer)?;
    for p in &t.ports {
        if crate::bindings::message_port::is_detached(scope, *p) {
            return Err(Error::Dom(
                "DataCloneError",
                "A port is already closed or transferred.".into(),
            ));
        }
    }
    let ctx = scope.get_current_context();
    let bytes = {
        let writer = v8::ValueSerializer::new(
            scope,
            Box::new(Writer {
                ports: t.ports.iter().map(|p| p.id).collect(),
            }),
        );
        writer.write_header();
        for (i, b) in t.buffers.iter().enumerate() {
            writer.transfer_array_buffer(i as u32, *b);
        }
        if writer.write_value(ctx, value) != Some(true) {
            return Err(Error::Thrown);
        }
        writer.release()
    };
    let buffers = t
        .buffers
        .iter()
        .map(|b| {
            let data = values::bytes((*b).into()).unwrap_or_default();
            b.detach(None);
            data
        })
        .collect();
    let ports = t
        .ports
        .iter()
        .map(|p| crate::bindings::message_port::transfer(scope, *p, to))
        .collect();
    Ok(Serialized {
        bytes,
        buffers,
        ports,
    })
}

/// Read `s` in the current realm; also gives the ports it carried.
pub fn deserialize<'s>(scope: &mut Scope<'s, '_>, s: &Serialized) -> Result<Value<'s>> {
    let ctx = scope.get_current_context();
    let reader = v8::ValueDeserializer::new(
        scope,
        Box::new(Reader {
            ports: s.ports.clone(),
        }),
        &s.bytes,
    );
    if reader.read_header(ctx) != Some(true) {
        return Err(Error::Thrown);
    }
    for (i, data) in s.buffers.iter().enumerate() {
        let b = values::array_buffer(scope, data.clone());
        reader.transfer_array_buffer(i as u32, b);
    }
    reader.read_value(ctx).ok_or(Error::Thrown)
}

/// `structuredClone(value, options)`.
pub fn structured_clone<'s>(
    scope: &mut Scope<'s, '_>,
    value: Value<'s>,
    options: Value<'s>,
) -> Result<Value<'s>> {
    let transfer = transfer_option(scope, options)?;
    let realm = glue::current_realm(scope);
    let s = serialize(scope, value, transfer, realm)?;
    deserialize(scope, &s)
}
