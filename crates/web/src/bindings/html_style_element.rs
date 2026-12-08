//! `HTMLStyleElement`.

use super::Impl;
use super::generated::*;
use super::html_element::reflect;

impl HTMLStyleElementImpl for Impl {
    reflect! {
        get_media set_media "media": string,
        get_type set_type "type": string,
    }
}
