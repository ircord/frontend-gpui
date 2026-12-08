//! `Headers`: a header list with a guard. A `Request`'s or `Response`'s
//! headers share its list (`fetch::HeaderList` in an `Rc`).

use std::cell::RefCell;
use std::rc::Rc;

use super::Impl;
use super::generated::*;
use crate::fetch::{self, HeaderList};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Guard {
    None,
    /// A request's: headers the network sets are ignored.
    Request,
    /// A response's from the network, or an error: no changes.
    Immutable,
    Response,
}

pub(crate) struct HeadersData {
    pub list: Rc<RefCell<HeaderList>>,
    pub guard: Guard,
}

/// A `Headers` object over `list`.
pub(crate) fn new_headers(
    scope: &mut Scope<'_, '_>,
    list: Rc<RefCell<HeaderList>>,
    guard: Guard,
) -> PlatformRef {
    let host = glue::host(scope);
    let realm = glue::current_realm(scope);
    host.new_object(realm, iface::Headers, Box::new(HeadersData { list, guard }))
}

/// The pairs of a `HeadersInit`: another `Headers`, a sequence of pairs or
/// a record.
pub(crate) fn headers_init<'s>(scope: &mut Scope<'s, '_>, init: Value<'s>) -> Result<HeaderList> {
    if init.is_null_or_undefined() {
        return Ok(Vec::new());
    }
    if let Ok(r) = glue::to_platform(scope, init, iface::Headers, "Headers") {
        let host = glue::host(scope);
        return Ok(host
            .object::<HeadersData>(r)
            .map(|h| h.list.borrow().clone())
            .unwrap_or_default());
    }
    let obj = v8::Local::<v8::Object>::try_from(init).map_err(|_| {
        Error::Type("Failed to construct 'Headers': The provided value is not of type '(record<ByteString, ByteString> or sequence<sequence<ByteString>>)'.".into())
    })?;
    let iter = v8::Symbol::get_iterator(scope);
    let has_iter = obj.get(scope, iter.into()).is_some_and(|f| f.is_function());
    let mut out = Vec::new();
    if has_iter {
        let items = array_from(scope, init)?;
        for i in 0..items.length() {
            let pair = items.get_index(scope, i).ok_or(Error::Thrown)?;
            let pair = array_from(scope, pair)?;
            if pair.length() != 2 {
                return Err(Error::Type(
                    "Failed to construct 'Headers': Invalid value".into(),
                ));
            }
            let k = pair.get_index(scope, 0).ok_or(Error::Thrown)?;
            let v = pair.get_index(scope, 1).ok_or(Error::Thrown)?;
            out.push((glue::to_string(scope, k)?, glue::to_string(scope, v)?));
        }
    } else {
        let keys = obj
            .get_own_property_names(scope, v8::GetPropertyNamesArgs::default())
            .ok_or(Error::Thrown)?;
        for i in 0..keys.length() {
            let k = keys.get_index(scope, i).ok_or(Error::Thrown)?;
            let v = obj.get(scope, k).ok_or(Error::Thrown)?;
            out.push((glue::to_string(scope, k)?, glue::to_string(scope, v)?));
        }
    }
    Ok(out)
}

/// `Array.from(v)`.
fn array_from<'s>(scope: &mut Scope<'s, '_>, v: Value<'s>) -> Result<v8::Local<'s, v8::Array>> {
    if let Ok(a) = v8::Local::<v8::Array>::try_from(v) {
        return Ok(a);
    }
    let global = scope.get_current_context().global(scope);
    let k = glue::name(scope, "Array");
    let array = global.get(scope, k.into()).ok_or(Error::Thrown)?;
    let array = v8::Local::<v8::Object>::try_from(array).map_err(|_| Error::Thrown)?;
    let k = glue::name(scope, "from");
    let from = array.get(scope, k.into()).ok_or(Error::Thrown)?;
    let from = v8::Local::<v8::Function>::try_from(from).map_err(|_| Error::Thrown)?;
    let out = from.call(scope, array.into(), &[v]).ok_or(Error::Thrown)?;
    v8::Local::<v8::Array>::try_from(out).map_err(|_| Error::Type("not a sequence".into()))
}

fn check(name: &str, value: &str) -> Result<()> {
    if !fetch::valid_name(name) {
        return Err(Error::Type(format!("Invalid name: '{name}'")));
    }
    if !fetch::valid_value(value) {
        return Err(Error::Type(format!("Invalid value for '{name}'")));
    }
    Ok(())
}

/// Append to a list under a guard; false when the guard ignores it.
pub(crate) fn append(list: &mut HeaderList, guard: Guard, name: &str, value: &str) -> Result<()> {
    let value = fetch::normalize_value(value);
    check(name, &value)?;
    match guard {
        Guard::Immutable => return Err(Error::Type("Headers are immutable".into())),
        Guard::Request if fetch::forbidden_request_header(name) => return Ok(()),
        Guard::Response if fetch::forbidden_response_header(name) => return Ok(()),
        _ => {}
    }
    list.push((name.to_string(), value));
    Ok(())
}

fn with<R>(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&mut HeaderList, Guard) -> Result<R>,
) -> Result<R> {
    let host = glue::host(scope);
    let (list, guard) = {
        let h = host
            .object::<HeadersData>(this)
            .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
        (h.list.clone(), h.guard)
    };
    let mut l = list.borrow_mut();
    f(&mut l, guard)
}

impl HeadersImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, init: Value<'s>) -> Result<PlatformRef> {
        let pairs = headers_init(scope, init)?;
        let mut list = Vec::new();
        for (k, v) in pairs {
            append(&mut list, Guard::None, &k, &v)?;
        }
        Ok(new_headers(scope, Rc::new(RefCell::new(list)), Guard::None))
    }

    fn append(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        name: String,
        value: String,
    ) -> Result<()> {
        with(scope, this, |l, g| append(l, g, &name, &value))
    }

    fn delete(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<()> {
        with(scope, this, |l, g| {
            check(&name, "")?;
            match g {
                Guard::Immutable => return Err(Error::Type("Headers are immutable".into())),
                Guard::Request if fetch::forbidden_request_header(&name) => return Ok(()),
                _ => {}
            }
            l.retain(|(k, _)| !k.eq_ignore_ascii_case(&name));
            Ok(())
        })
    }

    fn get(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<Option<String>> {
        with(scope, this, |l, _| {
            check(&name, "")?;
            Ok(fetch::header_get(l, &name))
        })
    }

    fn get_set_cookie(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<String>> {
        with(scope, this, |l, _| {
            Ok(l.iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
                .map(|(_, v)| v.clone())
                .collect())
        })
    }

    fn has(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<bool> {
        with(scope, this, |l, _| {
            check(&name, "")?;
            Ok(l.iter().any(|(k, _)| k.eq_ignore_ascii_case(&name)))
        })
    }

    fn set(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        name: String,
        value: String,
    ) -> Result<()> {
        with(scope, this, |l, g| {
            let value = fetch::normalize_value(&value);
            check(&name, &value)?;
            match g {
                Guard::Immutable => return Err(Error::Type("Headers are immutable".into())),
                Guard::Request if fetch::forbidden_request_header(&name) => return Ok(()),
                Guard::Response if fetch::forbidden_response_header(&name) => return Ok(()),
                _ => {}
            }
            // The first of that name takes the value; the others go.
            match l.iter().position(|(k, _)| k.eq_ignore_ascii_case(&name)) {
                Some(i) => {
                    l[i].1 = value;
                    let mut seen = 0;
                    l.retain(|(k, _)| {
                        if k.eq_ignore_ascii_case(&name) {
                            seen += 1;
                            seen == 1
                        } else {
                            true
                        }
                    });
                }
                None => l.push((name, value)),
            }
            Ok(())
        })
    }

    fn pairs<'s>(
        scope: &mut Scope<'s, '_>,
        this: PlatformRef,
    ) -> Result<Vec<(Value<'s>, Value<'s>)>> {
        let pairs = with(scope, this, |l, _| Ok(fetch::sort_and_combine(l)))?;
        Ok(pairs
            .into_iter()
            .map(|(k, v)| {
                let k: Value = glue::string(scope, &k).into();
                let v: Value = glue::string(scope, &v).into();
                (k, v)
            })
            .collect())
    }
}
