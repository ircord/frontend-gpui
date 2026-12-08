//! `console`: kept in the page's diagnostics, and in the log at debug
//! level.

use super::Impl;
use super::generated::*;
use crate::js::glue::{self, Result, Scope, Value};

fn record(scope: &mut Scope<'_, '_>, level: &str, data: &[Value<'_>]) {
    let text = data
        .iter()
        .map(|v| {
            if v.is_string() || v.is_number() || v.is_boolean() || v.is_null_or_undefined() {
                v.to_rust_string_lossy(scope)
            } else {
                v8::json::stringify(scope, *v)
                    .map(|s| s.to_rust_string_lossy(scope))
                    .unwrap_or_else(|| v.to_rust_string_lossy(scope))
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    glue::host(scope)
        .diagnostics
        .borrow_mut()
        .console(format!("{level}: {text}"));
}

impl consoleImpl for Impl {
    fn assert<'s>(scope: &mut Scope<'s, '_>, condition: Option<bool>, data: Vec<Value<'s>>) -> Result<()> {
        if !condition.unwrap_or(false) {
            record(scope, "assert", &data);
        }
        Ok(())
    }

    fn clear(_scope: &mut Scope<'_, '_>) -> Result<()> {
        Ok(())
    }

    fn debug<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "debug", &data);
        Ok(())
    }

    fn error<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "error", &data);
        Ok(())
    }

    fn info<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "info", &data);
        Ok(())
    }

    fn log<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "log", &data);
        Ok(())
    }

    fn table<'s>(scope: &mut Scope<'s, '_>, tabular_data: Value<'s>, _properties: Option<Vec<String>>) -> Result<()> {
        record(scope, "table", &[tabular_data]);
        Ok(())
    }

    fn trace<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "trace", &data);
        Ok(())
    }

    fn warn<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "warn", &data);
        Ok(())
    }

    fn dir<'s>(scope: &mut Scope<'s, '_>, item: Value<'s>, _options: Value<'s>) -> Result<()> {
        record(scope, "dir", &[item]);
        Ok(())
    }

    fn dirxml<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "dirxml", &data);
        Ok(())
    }

    fn count(_scope: &mut Scope<'_, '_>, _label: Option<String>) -> Result<()> {
        Ok(())
    }

    fn count_reset(_scope: &mut Scope<'_, '_>, _label: Option<String>) -> Result<()> {
        Ok(())
    }

    fn group<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "group", &data);
        Ok(())
    }

    fn group_collapsed<'s>(scope: &mut Scope<'s, '_>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "group", &data);
        Ok(())
    }

    fn group_end(_scope: &mut Scope<'_, '_>) -> Result<()> {
        Ok(())
    }

    fn time(_scope: &mut Scope<'_, '_>, _label: Option<String>) -> Result<()> {
        Ok(())
    }

    fn time_log<'s>(scope: &mut Scope<'s, '_>, _label: Option<String>, data: Vec<Value<'s>>) -> Result<()> {
        record(scope, "timeLog", &data);
        Ok(())
    }

    fn time_end(_scope: &mut Scope<'_, '_>, _label: Option<String>) -> Result<()> {
        Ok(())
    }
}
