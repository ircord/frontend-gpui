//! `HTMLInputElement`: attributes, and the checkedness and value a
//! script or the person changed (kept apart from the attributes, which
//! hold the defaults).

use std::cell::RefCell;

use super::Impl;
use super::generated::*;
use super::html_element::{attr, enumerated, reflect, set_attr};
use crate::dom::NodeId;
use crate::js::glue::{self, Result, Scope};

/// The key of an input's state among the host's same-object entries.
const STATE: u16 = u16::MAX - 10;

#[derive(Default)]
struct State {
    checked: Option<bool>,
    value: Option<String>,
}

struct Cell(RefCell<State>);

fn state<R>(scope: &mut Scope<'_, '_>, this: NodeId, f: impl FnOnce(&mut State) -> R) -> R {
    let host = glue::host(scope);
    let r = host.same_object_keyed(this, STATE, iface::HTMLInputElement, || {
        Box::new(Cell(RefCell::new(State::default())))
    });
    let cell = host.object::<Cell>(r).expect("an input's state");
    let mut s = cell.0.borrow_mut();
    f(&mut s)
}

/// An input's checkedness where script or the person changed it, for
/// `:checked`; reads without making the state.
pub(crate) fn checked_state(host: &crate::host::Host, this: NodeId) -> Option<bool> {
    let r = host.same_object.borrow().get(&(this, STATE)).copied()?;
    host.object::<Cell>(r).and_then(|c| c.0.borrow().checked)
}

/// HTML's value modes, by type.
enum Mode {
    Value,
    Default,
    DefaultOn,
    Filename,
}

fn mode(ty: &str) -> Mode {
    match ty {
        "hidden" | "submit" | "image" | "reset" | "button" => Mode::Default,
        "checkbox" | "radio" => Mode::DefaultOn,
        "file" => Mode::Filename,
        _ => Mode::Value,
    }
}

const TYPES: &[&str] = &[
    "hidden", "text", "search", "tel", "url", "email", "password", "date", "month", "week", "time",
    "datetime-local", "number", "range", "color", "checkbox", "radio", "file", "submit", "image",
    "reset", "button",
];

impl HTMLInputElementImpl for Impl {
    reflect! {
        get_accept set_accept "accept": string,
        get_alt set_alt "alt": string,
        get_autocomplete set_autocomplete "autocomplete": string,
        get_default_checked set_default_checked "checked": bool,
        get_disabled set_disabled "disabled": bool,
        get_max set_max "max": string,
        get_min set_min "min": string,
        get_name set_name "name": string,
        get_placeholder set_placeholder "placeholder": string,
        get_read_only set_read_only "readonly": bool,
        get_required set_required "required": bool,
        get_step set_step "step": string,
        get_default_value set_default_value "value": string,
    }

    fn get_checked(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<bool> {
        let dirty = state(scope, this, |s| s.checked);
        Ok(dirty.unwrap_or_else(|| attr(scope, this, "checked").is_some()))
    }

    fn set_checked(scope: &mut Scope<'_, '_>, this: NodeId, value: bool) -> Result<()> {
        state(scope, this, |s| s.checked = Some(value));
        Ok(())
    }

    fn get_type(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        Ok(enumerated(scope, this, "type", TYPES, "text", "text"))
    }

    fn set_type(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        set_attr(scope, this, "type", Some(&value));
        Ok(())
    }

    fn get_value(scope: &mut Scope<'_, '_>, this: NodeId) -> Result<String> {
        let ty = <Impl as HTMLInputElementImpl>::get_type(scope, this)?;
        Ok(match mode(&ty) {
            Mode::Value => {
                let dirty = state(scope, this, |s| s.value.clone());
                dirty.unwrap_or_else(|| attr(scope, this, "value").unwrap_or_default())
            }
            Mode::Default => attr(scope, this, "value").unwrap_or_default(),
            Mode::DefaultOn => attr(scope, this, "value").unwrap_or_else(|| "on".into()),
            // No file is ever chosen here.
            Mode::Filename => String::new(),
        })
    }

    fn set_value(scope: &mut Scope<'_, '_>, this: NodeId, value: String) -> Result<()> {
        let ty = <Impl as HTMLInputElementImpl>::get_type(scope, this)?;
        match mode(&ty) {
            Mode::Value => state(scope, this, |s| s.value = Some(value)),
            Mode::Default | Mode::DefaultOn => set_attr(scope, this, "value", Some(&value)),
            Mode::Filename if value.is_empty() => {}
            Mode::Filename => {
                return Err(crate::js::glue::Error::Dom(
                    "InvalidStateError",
                    "A file input's value can only be cleared.".into(),
                ));
            }
        }
        Ok(())
    }

    fn select(_scope: &mut Scope<'_, '_>, _this: NodeId) -> Result<()> {
        Ok(())
    }
}
