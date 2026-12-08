//! `MutationRecord`: one change, as a mutation observer receives it.

use std::cell::Cell;

use super::Impl;
use super::generated::*;
use super::node_list::List;
use crate::dom::{NodeId, Record};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub struct RecordData {
    ty: &'static str,
    target: NodeId,
    added: Vec<NodeId>,
    removed: Vec<NodeId>,
    previous: Option<NodeId>,
    next: Option<NodeId>,
    attribute: Option<String>,
    namespace: Option<String>,
    old: Option<String>,
    added_list: Cell<Option<PlatformRef>>,
    removed_list: Cell<Option<PlatformRef>>,
}

impl RecordData {
    /// The record of `r`, with its old value when `old` is asked for.
    pub(crate) fn from_record(r: &Record, old: bool) -> Self {
        let mut d = RecordData {
            ty: "childList",
            target: NodeId(0),
            added: Vec::new(),
            removed: Vec::new(),
            previous: None,
            next: None,
            attribute: None,
            namespace: None,
            old: None,
            added_list: Cell::new(None),
            removed_list: Cell::new(None),
        };
        match r {
            Record::ChildList {
                target,
                added,
                removed,
                previous,
                next,
            } => {
                d.target = *target;
                d.added = added.clone();
                d.removed = removed.clone();
                d.previous = *previous;
                d.next = *next;
            }
            Record::Attribute { target, name, old: was } => {
                d.ty = "attributes";
                d.target = *target;
                d.attribute = Some(name.local.to_string());
                d.namespace = (!name.ns.is_empty()).then(|| name.ns.to_string());
                d.old = if old { was.clone() } else { None };
            }
            Record::CharacterData { target, old: was } => {
                d.ty = "characterData";
                d.target = *target;
                d.old = old.then(|| was.clone());
            }
        }
        d
    }
}

fn with<R>(scope: &mut Scope<'_, '_>, this: PlatformRef, f: impl FnOnce(&RecordData) -> R) -> Result<R> {
    let host = glue::host(scope);
    let r = host
        .object::<RecordData>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok(f(&r))
}

/// The record's `NodeList` of `added` (or removed) nodes, one per record.
fn list(scope: &mut Scope<'_, '_>, this: PlatformRef, added: bool) -> Result<PlatformRef> {
    let host = glue::host(scope);
    let (cached, nodes) = with(scope, this, |r| {
        let cell = if added { &r.added_list } else { &r.removed_list };
        (cell.get(), if added { r.added.clone() } else { r.removed.clone() })
    })?;
    if let Some(l) = cached
        && host.object::<List>(l).is_some()
    {
        return Ok(l);
    }
    let realm = host
        .objects
        .borrow()
        .get(this.id as usize)
        .and_then(|o| o.as_ref().map(|o| o.realm))
        .unwrap_or_else(|| glue::current_realm(scope));
    let l = host.new_object(realm, iface::NodeList, Box::new(List::Static(nodes)));
    with(scope, this, |r| {
        let cell = if added { &r.added_list } else { &r.removed_list };
        cell.set(Some(l));
    })?;
    Ok(l)
}

impl MutationRecordImpl for Impl {
    fn get_type(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        with(scope, this, |r| r.ty.to_string())
    }

    fn get_target(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<NodeId> {
        with(scope, this, |r| r.target)
    }

    fn get_added_nodes(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        list(scope, this, true)
    }

    fn get_removed_nodes(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<PlatformRef> {
        list(scope, this, false)
    }

    fn get_previous_sibling(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<NodeId>> {
        with(scope, this, |r| r.previous)
    }

    fn get_next_sibling(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<NodeId>> {
        with(scope, this, |r| r.next)
    }

    fn get_attribute_name(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<String>> {
        with(scope, this, |r| r.attribute.clone())
    }

    fn get_attribute_namespace(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<String>> {
        with(scope, this, |r| r.namespace.clone())
    }

    fn get_old_value(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Option<String>> {
        with(scope, this, |r| r.old.clone())
    }
}
