//! `KeyboardEvent`, with the legacy `keyCode` and `charCode` players still
//! read for their shortcuts.

use super::Impl;
use super::event::{base, init_bool, init_string, init_u32, make, modifier_state, ui_getters, ui_init};
use super::generated::*;
use crate::js::glue::{PlatformRef, Result, Scope, Value};

/// The legacy `keyCode` of a key, from its `key` and `code` (UI Events'
/// tables for a US layout).
pub(crate) fn key_code(key: &str, code: &str) -> u32 {
    let named = match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Shift" => 16,
        "Control" => 17,
        "Alt" => 18,
        "Pause" => 19,
        "CapsLock" => 20,
        "Escape" => 27,
        " " => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Insert" => 45,
        "Delete" => 46,
        "Meta" => 91,
        "ContextMenu" => 93,
        _ => 0,
    };
    if named != 0 {
        return named;
    }
    if let Some(n) = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok())
        && (1..=24).contains(&n)
    {
        return 111 + n;
    }
    // Printable keys: by the physical key, so a shifted digit is still its
    // digit, as browsers report.
    if let Some(c) = code.strip_prefix("Key").and_then(|c| c.chars().next()) {
        return c.to_ascii_uppercase() as u32;
    }
    if let Some(c) = code.strip_prefix("Digit").and_then(|c| c.chars().next()) {
        return c as u32;
    }
    if let Some(d) = code.strip_prefix("Numpad").and_then(|c| c.parse::<u32>().ok()) {
        return 96 + d;
    }
    match code {
        "Semicolon" => 186,
        "Equal" => 187,
        "Comma" => 188,
        "Minus" => 189,
        "Period" => 190,
        "Slash" => 191,
        "Backquote" => 192,
        "BracketLeft" => 219,
        "Backslash" => 220,
        "BracketRight" => 221,
        "Quote" => 222,
        "NumpadMultiply" => 106,
        "NumpadAdd" => 107,
        "NumpadSubtract" => 109,
        "NumpadDecimal" => 110,
        "NumpadDivide" => 111,
        _ => {
            let mut chars = key.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u32,
                _ => 0,
            }
        }
    }
}

/// `KeyboardEvent.location` from the physical key: left or right of a
/// pair of modifiers, or the numeric keypad.
pub(crate) fn location(code: &str) -> u32 {
    let modifier = |side: &str| {
        ["Shift", "Control", "Alt", "Meta", "OS"]
            .iter()
            .any(|m| code.strip_prefix(m) == Some(side))
    };
    if code.starts_with("Numpad") {
        3
    } else if modifier("Left") {
        1
    } else if modifier("Right") {
        2
    } else {
        0
    }
}

/// The `charCode` of a `keypress`: the character's code point.
pub(crate) fn char_code(key: &str) -> u32 {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => c as u32,
        _ if key == "Enter" => 13,
        _ => 0,
    }
}

impl KeyboardEventImpl for Impl {
    fn construct<'s>(scope: &mut Scope<'s, '_>, r#type: String, init: Value<'s>) -> Result<PlatformRef> {
        let mut data = base(scope, &r#type, init)?;
        ui_init(scope, init, data.ui())?;
        let key = init_string(scope, init, "key")?.unwrap_or_default();
        let code = init_string(scope, init, "code")?.unwrap_or_default();
        let location = init_u32(scope, init, "location")?;
        let repeat = init_bool(scope, init, "repeat")?;
        let is_composing = init_bool(scope, init, "isComposing")?;
        let char_code = init_u32(scope, init, "charCode")?;
        let key_code = init_u32(scope, init, "keyCode")?;
        let ui = data.ui();
        ui.key = key;
        ui.code = code;
        ui.location = location;
        ui.repeat = repeat;
        ui.is_composing = is_composing;
        ui.char_code = char_code;
        ui.key_code = key_code;
        Ok(make(scope, iface::KeyboardEvent, data))
    }

    ui_getters! {
        get_key: String = |u| u.key.clone();
        get_code: String = |u| u.code.clone();
        get_location: u32 = |u| u.location;
        get_ctrl_key: bool = |u| u.ctrl;
        get_shift_key: bool = |u| u.shift;
        get_alt_key: bool = |u| u.alt;
        get_meta_key: bool = |u| u.meta;
        get_repeat: bool = |u| u.repeat;
        get_is_composing: bool = |u| u.is_composing;
        get_char_code: u32 = |u| u.char_code;
        get_key_code: u32 = |u| u.key_code;
    }

    fn get_modifier_state(scope: &mut Scope<'_, '_>, this: PlatformRef, key_arg: String) -> Result<bool> {
        super::event::with_ui(scope, this, |u| modifier_state(u, &key_arg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_locations() {
        assert_eq!(location("ShiftLeft"), 1);
        assert_eq!(location("ControlRight"), 2);
        assert_eq!(location("Numpad5"), 3);
        assert_eq!(location("BracketLeft"), 0);
        assert_eq!(location("ArrowRight"), 0);
        assert_eq!(key_code("*", "NumpadMultiply"), 106);
    }

    #[test]
    fn key_codes_follow_the_legacy_tables() {
        assert_eq!(key_code("k", "KeyK"), 75);
        assert_eq!(key_code("K", "KeyK"), 75);
        assert_eq!(key_code(" ", "Space"), 32);
        assert_eq!(key_code("ArrowLeft", "ArrowLeft"), 37);
        assert_eq!(key_code("!", "Digit1"), 49);
        assert_eq!(key_code("F11", "F11"), 122);
        assert_eq!(key_code(",", "Comma"), 188);
        assert_eq!(key_code("Escape", "Escape"), 27);
        assert_eq!(char_code("k"), 107);
        assert_eq!(char_code("Shift"), 0);
    }
}
