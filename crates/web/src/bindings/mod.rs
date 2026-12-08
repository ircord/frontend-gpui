//! The bindings: generated glue (`generated`, from `webidl/`) and the
//! implementations, one file per interface, each `impl <Name>Impl for Impl`.
//! An interface without a file gets the defaults, which report every member
//! as not implemented.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::dom::{Node, NodeData, ns};

/// What implements every interface's trait.
pub struct Impl;

#[allow(
    non_snake_case,
    non_upper_case_globals,
    non_camel_case_types,
    unused_variables,
    unused_mut,
    unused_imports,
    clippy::all
)]
pub mod generated {
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}

include!(concat!(env!("OUT_DIR"), "/binding_modules.rs"));

/// The interface id named `name`, if the WebIDL declares it.
pub fn interface(name: &str) -> Option<u16> {
    static BY_NAME: OnceLock<HashMap<&'static str, u16>> = OnceLock::new();
    BY_NAME
        .get_or_init(|| {
            generated::NAMES
                .iter()
                .enumerate()
                .map(|(i, n)| (*n, i as u16))
                .collect()
        })
        .get(name)
        .copied()
}

/// HTML elements whose interface is not `HTML` + a capitalised tag name.
const HTML_INTERFACES: &[(&str, &str)] = &[
    ("a", "HTMLAnchorElement"),
    ("img", "HTMLImageElement"),
    ("iframe", "HTMLIFrameElement"),
    ("p", "HTMLParagraphElement"),
    ("ul", "HTMLUListElement"),
    ("ol", "HTMLOListElement"),
    ("li", "HTMLLIElement"),
    ("dl", "HTMLDListElement"),
    ("br", "HTMLBRElement"),
    ("hr", "HTMLHRElement"),
    ("tr", "HTMLTableRowElement"),
    ("td", "HTMLTableCellElement"),
    ("th", "HTMLTableCellElement"),
    ("h1", "HTMLHeadingElement"),
    ("h2", "HTMLHeadingElement"),
    ("h3", "HTMLHeadingElement"),
    ("h4", "HTMLHeadingElement"),
    ("h5", "HTMLHeadingElement"),
    ("h6", "HTMLHeadingElement"),
    ("textarea", "HTMLTextAreaElement"),
    ("optgroup", "HTMLOptGroupElement"),
    ("fieldset", "HTMLFieldSetElement"),
    ("datalist", "HTMLDataListElement"),
    ("tbody", "HTMLTableSectionElement"),
    ("thead", "HTMLTableSectionElement"),
    ("tfoot", "HTMLTableSectionElement"),
    ("caption", "HTMLTableCaptionElement"),
    ("col", "HTMLTableColElement"),
    ("colgroup", "HTMLTableColElement"),
    ("q", "HTMLQuoteElement"),
    ("blockquote", "HTMLQuoteElement"),
    ("ins", "HTMLModElement"),
    ("del", "HTMLModElement"),
    ("listing", "HTMLPreElement"),
    ("xmp", "HTMLPreElement"),
    ("dir", "HTMLDirectoryElement"),
    ("frameset", "HTMLFrameSetElement"),
];

/// The other HTML elements, whose interface is `HTML` + their capitalised
/// name (`video`: `HTMLVideoElement`).
const NAMED_HTML: &[&str] = &[
    "area", "audio", "base", "body", "button", "canvas", "data", "details", "dialog", "div",
    "embed", "font", "form", "frame", "head", "html", "input", "label", "legend", "link", "map",
    "marquee", "menu", "meta", "meter", "object", "option", "output", "param", "picture", "pre",
    "progress", "script", "select", "slot", "source", "span", "style", "table", "template", "time",
    "title", "track", "video",
];

/// HTML elements that are plain `HTMLElement`s.
const PLAIN_HTML: &[&str] = &[
    "abbr",
    "address",
    "article",
    "aside",
    "b",
    "bdi",
    "bdo",
    "cite",
    "code",
    "dd",
    "dfn",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hgroup",
    "i",
    "kbd",
    "main",
    "mark",
    "nav",
    "noscript",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "search",
    "section",
    "small",
    "strong",
    "sub",
    "summary",
    "sup",
    "u",
    "var",
    "wbr",
    // Obsolete, but still HTML's, as plain `HTMLElement`s.
    "acronym",
    "basefont",
    "big",
    "center",
    "nobr",
    "noembed",
    "noframes",
    "plaintext",
    "rb",
    "rtc",
    "strike",
    "tt",
];

/// The most derived interface the WebIDL declares for a node.
pub fn interface_for_node(node: &Node) -> u16 {
    let first = |names: &[&str]| names.iter().find_map(|n| interface(n));
    let found = match &node.data {
        NodeData::Document(_) => first(&["Document", "Node"]),
        NodeData::Doctype { .. } => first(&["DocumentType", "Node"]),
        NodeData::Text(_) => first(&["Text", "CharacterData", "Node"]),
        NodeData::Comment(_) => first(&["Comment", "CharacterData", "Node"]),
        NodeData::ProcessingInstruction { .. } => {
            first(&["ProcessingInstruction", "CharacterData", "Node"])
        }
        NodeData::Fragment => first(&["DocumentFragment", "Node"]),
        NodeData::Element(e) if e.name.ns == ns!(html) => {
            let local = &*e.name.local;
            let specific = HTML_INTERFACES
                .iter()
                .find(|(tag, _)| *tag == local)
                .map(|(_, iface)| iface.to_string())
                .or_else(|| {
                    NAMED_HTML.contains(&local).then(|| {
                        let mut chars = local.chars();
                        let head = chars.next().unwrap_or_default().to_ascii_uppercase();
                        format!("HTML{head}{}Element", chars.as_str())
                    })
                });
            // HTML's own elements and custom elements (with a hyphen) are
            // `HTMLElement`s at least, while their own interface is not
            // declared yet; only a name HTML does not define is unknown.
            let html = specific.is_some() || PLAIN_HTML.contains(&local) || local.contains('-');
            specific
                .and_then(|name| interface(&name))
                .or_else(|| (!html).then(|| interface("HTMLUnknownElement")).flatten())
                .or_else(|| first(&["HTMLElement", "Element", "Node"]))
        }
        NodeData::Element(e) if e.name.ns == ns!(svg) => {
            let svg_root = &*e.name.local == "svg";
            if svg_root {
                first(&["SVGSVGElement", "SVGElement", "Element", "Node"])
            } else {
                first(&["SVGElement", "Element", "Node"])
            }
        }
        NodeData::Element(_) => first(&["Element", "Node"]),
    };
    found.expect("the WebIDL declares Node")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::Dom;

    #[test]
    fn nodes_get_their_most_derived_interface() {
        let mut dom = Dom::new();
        let doc = dom.create_document(None);
        let name = |dom: &Dom, n| generated::NAMES[interface_for_node(dom.node(n)) as usize];
        let div = dom.create_html_element(doc, "div");
        let script = dom.create_html_element(doc, "script");
        let iframe = dom.create_html_element(doc, "iframe");
        let custom = dom.create_html_element(doc, "yt-progress-bar");
        let section = dom.create_html_element(doc, "section");
        let blink = dom.create_html_element(doc, "blink");
        let video = dom.create_html_element(doc, "video");
        let center = dom.create_html_element(doc, "center");
        let text = dom.create_text(doc, "t");
        assert_eq!(name(&dom, doc), "Document");
        assert_eq!(name(&dom, div), "HTMLDivElement");
        assert_eq!(name(&dom, script), "HTMLScriptElement");
        assert_eq!(name(&dom, iframe), "HTMLIFrameElement");
        assert_eq!(name(&dom, custom), "HTMLElement");
        assert_eq!(name(&dom, section), "HTMLElement");
        assert_eq!(name(&dom, blink), "HTMLUnknownElement");
        assert_eq!(name(&dom, video), "HTMLVideoElement");
        // Not declared, but HTML's: never "unknown".
        assert_eq!(name(&dom, center), "HTMLElement");
        assert_eq!(name(&dom, text), "Text");
    }
}
