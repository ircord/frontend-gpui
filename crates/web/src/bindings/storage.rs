//! `Storage`: `localStorage` and `sessionStorage`, by origin. Both live in
//! memory only: local storage for as long as the engine process runs
//! (every page it loads shares it), session storage for the page. Nothing
//! is written to disk. Each origin may keep 5 MiB (counted, as browsers
//! do, in UTF-16 code units of keys and values).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::host::RealmId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

const QUOTA: usize = 5 * 1024 * 1024;

type Items = BTreeMap<String, String>;

fn local() -> &'static Mutex<HashMap<String, Items>> {
    static LOCAL: OnceLock<Mutex<HashMap<String, Items>>> = OnceLock::new();
    LOCAL.get_or_init(Default::default)
}

#[derive(Default)]
struct Session {
    items: RefCell<HashMap<String, Items>>,
    /// The storage object of each document, local (`true`) or session.
    objects: RefCell<HashMap<(NodeId, bool), PlatformRef>>,
}

pub struct StorageData {
    local: bool,
    origin: String,
}

/// `window.localStorage` (`local`) or `window.sessionStorage`.
pub(crate) fn storage(scope: &mut Scope<'_, '_>, realm: RealmId, local: bool) -> Result<PlatformRef> {
    let host = glue::host(scope);
    let origin = super::window::origin(&host, realm);
    if !origin.is_tuple() {
        return Err(Error::Dom(
            "SecurityError",
            "Storage is disabled inside 'data:' URLs and other opaque origins.".into(),
        ));
    }
    let doc = host.document_of(realm);
    let session = host.state::<Session>();
    if let Some(r) = session.objects.borrow().get(&(doc, local))
        && host.object::<StorageData>(*r).is_some()
    {
        return Ok(*r);
    }
    let r = host.new_object(
        realm,
        iface::Storage,
        Box::new(StorageData {
            local,
            origin: origin.ascii_serialization(),
        }),
    );
    session.objects.borrow_mut().insert((doc, local), r);
    Ok(r)
}

/// Run `f` on the items of the storage `this` stands for.
fn items<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&mut Items) -> R) -> Result<R> {
    let host = glue::host(scope);
    let (local_kind, origin) = {
        let d = host
            .object::<StorageData>(this)
            .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
        (d.local, d.origin.clone())
    };
    if local_kind {
        let mut all = local().lock().unwrap_or_else(|e| e.into_inner());
        Ok(f(all.entry(origin).or_default()))
    } else {
        let session = host.state::<Session>();
        let mut all = session.items.borrow_mut();
        Ok(f(all.entry(origin).or_default()))
    }
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

impl StorageImpl for Impl {
    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        items(scope, this, |i| i.len() as u32)
    }

    /// The keys, so `storage.key` and `Object.keys(storage)` see them.
    fn supported_property_names(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<String>> {
        items(scope, this, |i| i.keys().cloned().collect())
    }

    fn key(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<Option<String>> {
        items(scope, this, |i| i.keys().nth(index as usize).cloned())
    }

    fn get_item(scope: &mut Scope<'_, '_>, this: PlatformRef, key: String) -> Result<Option<String>> {
        items(scope, this, |i| i.get(&key).cloned())
    }

    fn set_item(scope: &mut Scope<'_, '_>, this: PlatformRef, key: String, value: String) -> Result<()> {
        items(scope, this, |i| {
            let used: usize = i
                .iter()
                .filter(|(k, _)| **k != key)
                .map(|(k, v)| units(k) + units(v))
                .sum();
            if used + units(&key) + units(&value) > QUOTA {
                return Err(Error::Dom(
                    "QuotaExceededError",
                    format!("Failed to execute 'setItem' on 'Storage': Setting the value of '{key}' exceeded the quota."),
                ));
            }
            i.insert(key, value);
            Ok(())
        })?
    }

    fn remove_item(scope: &mut Scope<'_, '_>, this: PlatformRef, key: String) -> Result<()> {
        items(scope, this, |i| {
            i.remove(&key);
        })
    }

    fn clear(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<()> {
        items(scope, this, |i| i.clear())
    }
}
