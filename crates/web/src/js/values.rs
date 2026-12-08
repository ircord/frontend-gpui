//! The JavaScript values bindings receive unconverted (dictionaries,
//! buffers) or hand back (byte arrays, promises): reading and making them.

use super::glue::{self, Error, Result, Scope, Value};

/// A dictionary's member: `None` when the dictionary is `undefined` or
/// `null` or the member is `undefined`. Anything else that is not an
/// object is a `TypeError`, as WebIDL converts dictionaries.
pub fn member<'s>(
    scope: &mut Scope<'s, '_>,
    dict: Value<'s>,
    key: &str,
) -> Result<Option<Value<'s>>> {
    if dict.is_null_or_undefined() {
        return Ok(None);
    }
    let Ok(obj) = v8::Local::<v8::Object>::try_from(dict) else {
        return Err(Error::Type(
            "The provided value is not of type 'object'.".into(),
        ));
    };
    let k = glue::name(scope, key);
    let v = obj.get(scope, k.into()).ok_or(Error::Thrown)?;
    Ok((!v.is_undefined()).then_some(v))
}

pub fn bool_member(
    scope: &mut Scope<'_, '_>,
    dict: Value<'_>,
    key: &str,
    default: bool,
) -> Result<bool> {
    let dict = v8::Local::new(scope, dict);
    Ok(match member(scope, dict, key)? {
        Some(v) => v.boolean_value(scope),
        None => default,
    })
}

pub fn string_member(
    scope: &mut Scope<'_, '_>,
    dict: Value<'_>,
    key: &str,
) -> Result<Option<String>> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) => Ok(Some(glue::to_string(scope, v)?)),
        None => Ok(None),
    }
}

pub fn f64_member(scope: &mut Scope<'_, '_>, dict: Value<'_>, key: &str) -> Result<Option<f64>> {
    let dict = v8::Local::new(scope, dict);
    match member(scope, dict, key)? {
        Some(v) => Ok(Some(glue::to_f64(scope, v)?)),
        None => Ok(None),
    }
}

/// A plain object with `fields`, for `toJSON` and dictionaries handed
/// back.
pub fn object<'s>(
    scope: &mut Scope<'s, '_>,
    fields: &[(&str, Value<'s>)],
) -> v8::Local<'s, v8::Object> {
    let obj = v8::Object::new(scope);
    for (k, v) in fields {
        let key = glue::name(scope, k);
        obj.create_data_property(scope, key.into(), *v);
    }
    obj
}

pub fn number<'s>(scope: &mut Scope<'s, '_>, n: f64) -> Value<'s> {
    v8::Number::new(scope, n).into()
}

/// The bytes a `BufferSource` shows: an `ArrayBuffer`, a typed array or a
/// `DataView`. `None` for anything else.
pub fn bytes(v: Value<'_>) -> Option<Vec<u8>> {
    if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(v) {
        let mut out = vec![0; view.byte_length()];
        view.copy_contents(&mut out);
        return Some(out);
    }
    if let Ok(buffer) = v8::Local::<v8::ArrayBuffer>::try_from(v) {
        let store = buffer.get_backing_store();
        return Some(
            store[..buffer.byte_length()]
                .iter()
                .map(|c| c.get())
                .collect(),
        );
    }
    if let Ok(buffer) = v8::Local::<v8::SharedArrayBuffer>::try_from(v) {
        let store = buffer.get_backing_store();
        return Some(
            store[..buffer.byte_length()]
                .iter()
                .map(|c| c.get())
                .collect(),
        );
    }
    None
}

/// Write `data` into the bytes `view` shows, from its start; no more than
/// it holds. Returns how many were written.
pub fn write_view(
    scope: &mut Scope<'_, '_>,
    view: v8::Local<v8::ArrayBufferView>,
    data: &[u8],
) -> usize {
    let Some(buffer) = view.buffer(scope) else {
        return 0;
    };
    let store = buffer.get_backing_store();
    let start = view.byte_offset();
    let n = data.len().min(view.byte_length());
    for (cell, b) in store[start..start + n].iter().zip(data) {
        cell.set(*b);
    }
    n
}

pub fn array_buffer<'s>(
    scope: &mut Scope<'s, '_>,
    data: Vec<u8>,
) -> v8::Local<'s, v8::ArrayBuffer> {
    let store = v8::ArrayBuffer::new_backing_store_from_vec(data).make_shared();
    v8::ArrayBuffer::with_backing_store(scope, &store)
}

pub fn uint8_array<'s>(scope: &mut Scope<'s, '_>, data: Vec<u8>) -> Result<Value<'s>> {
    let len = data.len();
    let buffer = array_buffer(scope, data);
    Ok(v8::Uint8Array::new(scope, buffer, 0, len)
        .ok_or(Error::Thrown)?
        .into())
}

/// A promise already settled with `result`: fulfilled with its value, or
/// rejected with its error as script would see it thrown.
pub fn settled<'s>(scope: &mut Scope<'s, '_>, result: Result<Value<'s>>) -> Result<Value<'s>> {
    let resolver = v8::PromiseResolver::new(scope).ok_or(Error::Thrown)?;
    match result {
        Ok(v) => {
            resolver.resolve(scope, v);
        }
        Err(e) => {
            let reason = error_value(scope, e);
            resolver.reject(scope, reason);
        }
    }
    Ok(resolver.get_promise(scope).into())
}

/// The exception `e` would throw, as a value.
pub fn error_value<'s>(scope: &mut Scope<'s, '_>, e: Error) -> Value<'s> {
    match e {
        Error::Type(m) => {
            let m = glue::string(scope, &m);
            v8::Exception::type_error(scope, m)
        }
        Error::Range(m) => {
            let m = glue::string(scope, &m);
            v8::Exception::range_error(scope, m)
        }
        Error::Dom(kind, m) => glue::dom_exception(scope, kind, &m),
        Error::Unimplemented(what) => {
            glue::host(scope)
                .diagnostics
                .borrow_mut()
                .unimplemented(what);
            let m = glue::string(scope, &format!("{what} is not implemented by this engine"));
            v8::Exception::type_error(scope, m)
        }
        Error::Thrown => v8::undefined(scope).into(),
    }
}

/// Call `f` with `args` and `this`, reporting what it throws as an
/// uncaught error of the page, as callbacks the engine runs do.
pub fn call_reporting<'s>(
    scope: &mut Scope<'s, '_>,
    f: v8::Local<'s, v8::Function>,
    this: Value<'s>,
    args: &[Value<'s>],
) {
    v8::tc_scope!(let tc, scope);
    f.call(tc, this, args);
    if let Some(e) = tc.exception() {
        let m = tc.message();
        let text = glue::describe_exception(tc, e, m);
        glue::host(tc).diagnostics.borrow_mut().error(text);
    }
}
