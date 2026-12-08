//! `DOMException`.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub struct DomExceptionData {
    pub name: String,
    pub message: String,
}

/// The legacy codes of the names that have one.
fn code(name: &str) -> u32 {
    const CODES: &[(&str, u32)] = &[
        ("IndexSizeError", 1),
        ("HierarchyRequestError", 3),
        ("WrongDocumentError", 4),
        ("InvalidCharacterError", 5),
        ("NoModificationAllowedError", 7),
        ("NotFoundError", 8),
        ("NotSupportedError", 9),
        ("InUseAttributeError", 10),
        ("InvalidStateError", 11),
        ("SyntaxError", 12),
        ("InvalidModificationError", 13),
        ("NamespaceError", 14),
        ("InvalidAccessError", 15),
        ("TypeMismatchError", 17),
        ("SecurityError", 18),
        ("NetworkError", 19),
        ("AbortError", 20),
        ("URLMismatchError", 21),
        ("QuotaExceededError", 22),
        ("TimeoutError", 23),
        ("InvalidNodeTypeError", 24),
        ("DataCloneError", 25),
    ];
    CODES.iter().find(|(n, _)| *n == name).map_or(0, |(_, c)| *c)
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&DomExceptionData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let e = host
        .object::<DomExceptionData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&e))
}

impl DOMExceptionImpl for Impl {
    fn construct(scope: &mut Scope<'_, '_>, message: Option<String>, name: Option<String>) -> Result<PlatformRef> {
        let host = glue::host(scope);
        let realm = glue::current_realm(scope);
        Ok(host.new_object(
            realm,
            iface::DOMException,
            Box::new(DomExceptionData {
                name: name.unwrap_or_else(|| "Error".into()),
                message: message.unwrap_or_default(),
            }),
        ))
    }

    fn get_name(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |e| e.name.clone())
    }

    fn get_message(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |e| e.message.clone())
    }

    fn get_code(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        with(scope, this, |e| code(&e.name))
    }
}
