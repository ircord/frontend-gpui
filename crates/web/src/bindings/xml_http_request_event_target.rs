//! `XMLHttpRequestEventTarget`: the event handler attributes an
//! `XMLHttpRequest` and its `upload` share.

use super::Impl;
use super::generated::*;
use super::html_element::handlers;
use crate::events::{self, Target};
use crate::js::glue::{PlatformRef, Result, Scope, Value};

impl XMLHttpRequestEventTargetImpl for Impl {
    handlers!(Target::from_platform, PlatformRef;
        get_onloadstart set_onloadstart "loadstart",
        get_onprogress set_onprogress "progress",
        get_onabort set_onabort "abort",
        get_onerror set_onerror "error",
        get_onload set_onload "load",
        get_ontimeout set_ontimeout "timeout",
        get_onloadend set_onloadend "loadend",
    );
}
