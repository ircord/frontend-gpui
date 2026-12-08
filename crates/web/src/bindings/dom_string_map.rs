//! `DOMStringMap`: `element.dataset`, the `data-*` attributes by
//! camel-cased name.

use super::Impl;
use super::generated::*;
use crate::dom::{NodeId, ns};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub(crate) struct Dataset(pub NodeId);

fn element(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<NodeId> {
    glue::host(scope)
        .object::<Dataset>(this)
        .map(|d| d.0)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

/// `fooBar` → `data-foo-bar`.
pub(crate) fn attribute_name(name: &str) -> String {
    let mut out = String::from("data-");
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `data-foo-bar` → `fooBar`; `None` for attributes that are not in the
/// map.
pub(crate) fn property_name(attr: &str) -> Option<String> {
    let rest = attr.strip_prefix("data-")?;
    if attr.chars().any(|c| c.is_ascii_uppercase()) {
        return None;
    }
    let mut out = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '-'
            && let Some(n) = chars.peek().copied()
            && n.is_ascii_lowercase()
        {
            out.push(n.to_ascii_uppercase());
            chars.next();
        } else {
            out.push(c);
        }
    }
    Some(out)
}

impl DOMStringMapImpl for Impl {
    fn supported_property_names(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<String>> {
        let el = element(scope, this)?;
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        Ok(dom
            .node(el)
            .element()
            .map(|e| {
                e.attrs
                    .iter()
                    .filter(|a| a.name.ns == ns!())
                    .filter_map(|a| property_name(&a.name.local))
                    .collect()
            })
            .unwrap_or_default())
    }

    fn named_getter(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<Option<String>> {
        let el = element(scope, this)?;
        let attr = attribute_name(&name);
        if property_name(&attr).as_deref() != Some(name.as_str()) {
            return Ok(None);
        }
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        Ok(dom.attribute(el, &attr).map(str::to_string))
    }

    fn named_setter(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String, value: String) -> Result<()> {
        let el = element(scope, this)?;
        let mut chars = name.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '-' && chars.peek().is_some_and(|n| n.is_ascii_lowercase()) {
                return Err(Error::Dom(
                    "SyntaxError",
                    format!("'{name}' is not a valid dataset name."),
                ));
            }
        }
        let attr = attribute_name(&name);
        if !super::element::valid_attribute_name(&attr) {
            return Err(Error::Dom(
                "InvalidCharacterError",
                format!("'{attr}' is not a valid attribute name."),
            ));
        }
        super::attr::set_local(scope, el, &attr, &value);
        Ok(())
    }

    fn named_deleter(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<()> {
        let el = element(scope, this)?;
        let attr = attribute_name(&name);
        // Only the map's own names: `-foo` is not `data--foo`'s.
        if property_name(&attr).as_deref() == Some(name.as_str()) {
            super::attr::remove_local(scope, el, &attr);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_convert_both_ways() {
        assert_eq!(attribute_name("fooBar"), "data-foo-bar");
        assert_eq!(property_name("data-foo-bar").as_deref(), Some("fooBar"));
        assert_eq!(property_name("data-x").as_deref(), Some("x"));
        assert_eq!(property_name("data--a").as_deref(), Some("A"));
        assert_eq!(property_name("dat-x"), None);
    }
}
