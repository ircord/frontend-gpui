//! `matchMedia`: a media query list evaluated on the document's own Stylo
//! device, so it answers exactly as the page's `@media` rules do.

use std::borrow::Cow;

use cssparser::Parser;
use style::context::QuirksMode;
use style::media_queries::MediaList;
use style::parser::ParserContext;
use style::stylesheets::{CssRuleType, CustomMediaEvaluator, Origin, UrlExtraData};
use style_traits::ParsingMode;

use blitz_dom::BaseDocument;

pub(crate) fn matches(doc: &mut BaseDocument, query: &str) -> bool {
    let url = UrlExtraData(doc.url().clone().into());
    let context = ParserContext::new(
        Origin::Author,
        &url,
        Some(CssRuleType::Media),
        ParsingMode::DEFAULT,
        QuirksMode::NoQuirks,
        Cow::Owned(Default::default()),
        None,
        None,
        Default::default(),
    );
    let mut parser = Parser::new(query);
    let mut context = context;
    let list = MediaList::parse(&mut context, &mut parser);
    let device = doc.stylist_device();
    list.evaluate(
        device,
        QuirksMode::NoQuirks,
        &mut CustomMediaEvaluator::none(),
    )
}
