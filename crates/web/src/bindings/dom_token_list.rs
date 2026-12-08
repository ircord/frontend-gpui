//! `DOMTokenList`: an element's space-separated attribute as a set
//! (`classList`, `relList`).

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope};

pub(crate) struct Tokens {
    pub element: NodeId,
    pub attr: &'static str,
    /// The tokens `supports` knows, for lists that have them.
    pub supported: Option<&'static [&'static str]>,
}

fn list(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<(NodeId, &'static str, Option<&'static [&'static str]>)> {
    let host = glue::host(scope);
    let t = host
        .object::<Tokens>(this)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))?;
    Ok((t.element, t.attr, t.supported))
}

/// The ordered set of tokens in `text`.
pub(crate) fn parse(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in text.split_ascii_whitespace() {
        if !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
    }
    out
}

fn tokens(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<String>> {
    let (el, attr, _) = list(scope, this)?;
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    Ok(parse(dom.attribute(el, attr).unwrap_or("")))
}

/// The update steps: write the set back, unless there is no attribute
/// and nothing to write.
fn update(scope: &mut Scope<'_, '_>, this: PlatformRef, set: &[String]) -> Result<()> {
    let (el, attr, _) = list(scope, this)?;
    let absent = glue::host(scope).dom.borrow().attribute(el, attr).is_none();
    if absent && set.is_empty() {
        return Ok(());
    }
    super::attr::set_local(scope, el, attr, &set.join(" "));
    Ok(())
}

fn check_empty(token: &str) -> Result<()> {
    if token.is_empty() {
        return Err(Error::Dom("SyntaxError", "The token must not be empty.".into()));
    }
    Ok(())
}

fn check(token: &str) -> Result<()> {
    check_empty(token)?;
    if token.contains([' ', '\t', '\n', '\x0c', '\r']) {
        return Err(Error::Dom(
            "InvalidCharacterError",
            format!("The token '{token}' contains whitespace."),
        ));
    }
    Ok(())
}

impl DOMTokenListImpl for Impl {
    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        Ok(tokens(scope, this)?.len() as u32)
    }

    fn item(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<Option<String>> {
        Ok(tokens(scope, this)?.into_iter().nth(index as usize))
    }

    fn contains(scope: &mut Scope<'_, '_>, this: PlatformRef, token: String) -> Result<bool> {
        Ok(tokens(scope, this)?.contains(&token))
    }

    fn add(scope: &mut Scope<'_, '_>, this: PlatformRef, add: Vec<String>) -> Result<()> {
        for t in &add {
            check(t)?;
        }
        let mut set = tokens(scope, this)?;
        for t in add {
            if !set.contains(&t) {
                set.push(t);
            }
        }
        update(scope, this, &set)
    }

    fn remove(scope: &mut Scope<'_, '_>, this: PlatformRef, remove: Vec<String>) -> Result<()> {
        for t in &remove {
            check(t)?;
        }
        let mut set = tokens(scope, this)?;
        set.retain(|t| !remove.contains(t));
        update(scope, this, &set)
    }

    fn toggle(scope: &mut Scope<'_, '_>, this: PlatformRef, token: String, force: Option<bool>) -> Result<bool> {
        check(&token)?;
        let mut set = tokens(scope, this)?;
        if set.contains(&token) {
            if force == Some(true) {
                return Ok(true);
            }
            set.retain(|t| *t != token);
            update(scope, this, &set)?;
            return Ok(false);
        }
        if force == Some(false) {
            return Ok(false);
        }
        set.push(token);
        update(scope, this, &set)?;
        Ok(true)
    }

    fn replace(scope: &mut Scope<'_, '_>, this: PlatformRef, token: String, new_token: String) -> Result<bool> {
        check_empty(&token)?;
        check_empty(&new_token)?;
        check(&token)?;
        check(&new_token)?;
        let set = tokens(scope, this)?;
        if !set.contains(&token) {
            return Ok(false);
        }
        let mut out: Vec<String> = Vec::new();
        for t in set {
            let t = if t == token { new_token.clone() } else { t };
            if !out.contains(&t) {
                out.push(t);
            }
        }
        update(scope, this, &out)?;
        Ok(true)
    }

    fn supports(scope: &mut Scope<'_, '_>, this: PlatformRef, token: String) -> Result<bool> {
        let (_, attr, supported) = list(scope, this)?;
        match supported {
            Some(known) => Ok(known.contains(&token.to_ascii_lowercase().as_str())),
            None => Err(Error::Type(format!(
                "The '{attr}' attribute has no supported tokens."
            ))),
        }
    }

    fn get_value(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        let (el, attr, _) = list(scope, this)?;
        let host = glue::host(scope);
        let dom = host.dom.borrow();
        Ok(dom.attribute(el, attr).unwrap_or("").to_string())
    }

    fn set_value(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        let (el, attr, _) = list(scope, this)?;
        super::attr::set_local(scope, el, attr, &value);
        Ok(())
    }
}
