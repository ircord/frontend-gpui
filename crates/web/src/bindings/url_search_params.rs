//! `URLSearchParams`: a name-value list in `application/x-www-form-urlencoded`
//! form, tied to its `URL`'s query when it belongs to one.

use std::cell::RefCell;
use std::rc::Rc;

use url::Url;
use url::form_urlencoded;

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

pub(crate) struct ParamsData {
    pub list: Vec<(String, String)>,
    pub url: Option<Rc<RefCell<Url>>>,
}

pub(crate) fn parse_query(q: &str) -> Vec<(String, String)> {
    form_urlencoded::parse(q.as_bytes()).into_owned().collect()
}

pub(crate) fn serialize(list: &[(String, String)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(list)
        .finish()
}

/// The serialization of the params object `r` (a request body).
pub(crate) fn serialize_ref(scope: &mut Scope<'_, '_>, r: PlatformRef) -> String {
    glue::host(scope)
        .object::<ParamsData>(r)
        .map(|p| serialize(&p.list))
        .unwrap_or_default()
}

fn with<R>(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&mut Vec<(String, String)>) -> R,
) -> Result<R> {
    let host = glue::host(scope);
    let mut p = host
        .object_mut::<ParamsData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&mut p.list))
}

/// After a change: the URL's query follows the list.
fn update(scope: &mut Scope<'_, '_>, this: PlatformRef) {
    let host = glue::host(scope);
    let Some(p) = host.object::<ParamsData>(this) else {
        return;
    };
    if let Some(u) = &p.url {
        let s = serialize(&p.list);
        u.borrow_mut()
            .set_query((!s.is_empty()).then_some(s.as_str()));
    }
}

fn change<R>(
    scope: &mut Scope<'_, '_>,
    this: PlatformRef,
    f: impl FnOnce(&mut Vec<(String, String)>) -> R,
) -> Result<R> {
    let r = with(scope, this, f)?;
    update(scope, this);
    Ok(r)
}

impl URLSearchParamsImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, init: Value<'s>) -> Result<PlatformRef> {
        let mut list = Vec::new();
        if let Ok(r) = glue::to_platform(scope, init, iface::URLSearchParams, "URLSearchParams") {
            list = glue::host(scope)
                .object::<ParamsData>(r)
                .map(|p| p.list.clone())
                .unwrap_or_default();
        } else if init.is_object() && !init.is_string_object() {
            // A sequence of pairs, or a record: the same shapes `Headers`
            // takes.
            for (k, v) in super::headers::headers_init(scope, init)? {
                list.push((k, v));
            }
        } else if !init.is_undefined() {
            let s = glue::to_string(scope, init)?;
            list = parse_query(s.strip_prefix('?').unwrap_or(&s));
        }
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(
            realm,
            iface::URLSearchParams,
            Box::new(ParamsData { list, url: None }),
        ))
    }

    fn get_size(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |l| l.len() as u32)
    }

    fn append(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        name: String,
        value: String,
    ) -> Result<()> {
        change(scope, this, |l| l.push((name, value)))
    }

    fn delete(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        name: String,
        value: Option<String>,
    ) -> Result<()> {
        change(scope, this, |l| {
            l.retain(|(k, v)| !(*k == name && value.as_ref().is_none_or(|x| x == v)))
        })
    }

    fn get(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<Option<String>> {
        with(scope, this, |l| {
            l.iter().find(|(k, _)| *k == name).map(|(_, v)| v.clone())
        })
    }

    fn get_all(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<Vec<String>> {
        with(scope, this, |l| {
            l.iter()
                .filter(|(k, _)| *k == name)
                .map(|(_, v)| v.clone())
                .collect()
        })
    }

    fn has(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        name: String,
        value: Option<String>,
    ) -> Result<bool> {
        with(scope, this, |l| {
            l.iter()
                .any(|(k, v)| *k == name && value.as_ref().is_none_or(|x| x == v))
        })
    }

    fn set(
        scope: &mut Scope<'_, '_>,
        this: PlatformRef,
        name: String,
        value: String,
    ) -> Result<()> {
        change(scope, this, |l| {
            match l.iter().position(|(k, _)| *k == name) {
                Some(i) => {
                    l[i].1 = value;
                    let mut seen = 0;
                    l.retain(|(k, _)| {
                        if *k == name {
                            seen += 1;
                            seen == 1
                        } else {
                            true
                        }
                    });
                }
                None => l.push((name, value)),
            }
        })
    }

    fn sort(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        // By code units of the names, keeping the order of equal ones.
        change(scope, this, |l| {
            l.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()))
        })
    }

    fn stringify(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |l| serialize(l))
    }

    fn pairs<'s>(
        scope: &mut Scope<'s, '_>,
        this: PlatformRef,
    ) -> Result<Vec<(Value<'s>, Value<'s>)>> {
        let list = with(scope, this, |l| l.clone())?;
        Ok(list
            .into_iter()
            .map(|(k, v)| {
                let k: Value = glue::string(scope, &k).into();
                let v: Value = glue::string(scope, &v).into();
                (k, v)
            })
            .collect())
    }
}
