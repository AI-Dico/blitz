//! The rendering mode a document is in.
//!
//! A document with no doctype, or with a doctype from before HTML 4, is a quirks-mode
//! document: browsers lay it out by the rules of the quirks standard
//! (<https://quirks.spec.whatwg.org/>) rather than by the CSS rules alone. The HTML parser
//! decides the mode from the doctype; this is where the mode is carried from the parser to
//! CSS parsing, selector matching, style and layout.

pub use selectors::matching::QuirksMode;

use crate::Node;
use markup5ever::{local_name, ns};

/// The first HTML body or frameset child of the HTML document element.
pub(crate) fn body_of(root: &Node) -> Option<&Node> {
    let el = root.element_data()?;
    if el.name.ns != ns!(html) || el.name.local != local_name!("html") {
        return None;
    }
    root.children
        .iter()
        .map(|&id| &root.tree()[id])
        .find(|node| {
            node.element_data().is_some_and(|el| {
                el.name.ns == ns!(html)
                    && matches!(el.name.local, local_name!("body") | local_name!("frameset"))
            })
        })
}

/// HTML §15.3.9 ignores comments and inter-element whitespace, unlike
/// :empty (which counts whitespace) and :first-child (which ignores text).
pub(crate) fn substantial_text(text: &str) -> bool {
    text.contains(|c| !matches!(c, ' ' | '\t' | '\r' | '\n' | '\x0c'))
}

pub(crate) fn substantial(node: &Node) -> bool {
    node.is_element()
        || node
            .text_data()
            .is_some_and(|text| substantial_text(&text.content))
}
