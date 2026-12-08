//! `ScreenOrientation`: the viewport's, which the page cannot lock.

use super::Impl;
use super::generated::*;
use super::window::css_viewport;
use crate::events::{self, Target};
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};
use crate::js::values;

impl ScreenOrientationImpl for Impl {
    fn lock<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef, _orientation: String) -> Result<Value<'s>> {
        values::settled(
            scope,
            Err(Error::Dom("NotSupportedError", "The page cannot turn the app's view.".into())),
        )
    }

    fn unlock(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<()> {
        Ok(())
    }

    fn get_type(scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<String> {
        let (w, h) = css_viewport(&glue::host(scope));
        Ok(if h > w { "portrait-primary" } else { "landscape-primary" }.into())
    }

    fn get_angle(_scope: &mut Scope<'_, '_>, _this: PlatformRef) -> Result<u32> {
        Ok(0)
    }

    fn get_onchange<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef) -> Result<Value<'s>> {
        Ok(events::get_handler(scope, Target::Object(this.id), "change"))
    }

    fn set_onchange<'s>(scope: &mut Scope<'s, '_>, this: PlatformRef, value: Value<'s>) -> Result<()> {
        events::set_handler(scope, Target::Object(this.id), "change", Some(value));
        Ok(())
    }
}
