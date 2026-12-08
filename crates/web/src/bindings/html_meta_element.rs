//! `HTMLMetaElement`.

use super::Impl;
use super::generated::*;
use super::html_element::reflect;

impl HTMLMetaElementImpl for Impl {
    reflect! {
        get_name set_name "name": string,
        get_http_equiv set_http_equiv "http-equiv": string,
        get_content set_content "content": string,
        get_media set_media "media": string,
    }
}
