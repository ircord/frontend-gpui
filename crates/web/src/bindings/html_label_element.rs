//! `HTMLLabelElement`.

use super::Impl;
use super::generated::*;
use super::html_element::reflect;

impl HTMLLabelElementImpl for Impl {
    reflect! {
        get_html_for set_html_for "for": string,
    }
}
