//! SVG `<text>` selects its fonts from the document's `FontContext`, like HTML text.

use blitz_dom::{
    BULLET_FONT, DocumentConfig, FontContext, SvgFontResolver, build_font_ctx,
    build_single_font_ctx,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use std::sync::{Arc, Mutex};

const FONT: &[u8] = include_bytes!("../../../examples/todomvc/assets/DejaVuSans.woff2");

fn text_width(group: &usvg::Group) -> Option<f32> {
    group.children().iter().find_map(|node| match node {
        usvg::Node::Group(group) => text_width(group),
        usvg::Node::Text(text) => Some(text.bounding_box().width()),
        _ => None,
    })
}

#[test]
fn svg_text_uses_the_document_fonts() {
    let mut doc = HtmlDocument::from_html(
        r#"<html><body style="margin: 0">
            <span id="html" style="display: inline-block; font: 100px monospace">mmmm</span>
            <svg id="svg" width="1000" height="200">
                <text y="100" font-family="monospace" font-size="100">mmmm</text>
            </svg>
        </body></html>"#,
        DocumentConfig {
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            font_ctx: Some(build_single_font_ctx(FONT)),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();

    let html_id = doc.query_selector("#html").unwrap().unwrap();
    let html_width = doc.get_node(html_id).unwrap().final_layout().size.width;
    let svg_id = doc.query_selector("#svg").unwrap().unwrap();
    let tree = doc
        .get_node(svg_id)
        .unwrap()
        .element_data()
        .unwrap()
        .svg_data()
        .unwrap();
    let svg_width = text_width(tree.root()).expect("SVG text should be rendered");

    assert!(html_width > 0.0);
    assert!(
        (svg_width - html_width).abs() < 1.0,
        "SVG text is {svg_width}px wide, HTML text {html_width}px"
    );
}

#[test]
fn text_goes_on_to_the_next_font_when_one_is_not_usable() {
    let width = |fonts: FontContext, usable: fn(&[u8], u32) -> bool| {
        let fonts = Mutex::new(fonts);
        let resolvers = usvg::Resolvers {
            font: &SvgFontResolver::filtered(&fonts, usable),
            ..Default::default()
        };
        let svg = "<svg xmlns='http://www.w3.org/2000/svg'><text y='99' font-size='99'>\u{2022}</text></svg>";
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &resolvers).unwrap();
        text_width(tree.root())
    };
    let both = || build_font_ctx([BULLET_FONT, FONT]);
    let second = width(build_single_font_ctx(FONT), |_, _| true);
    assert!(second.is_some());
    assert_ne!(width(both(), |_, _| true), second);
    assert_eq!(width(both(), |font, _| font != BULLET_FONT), second);
    assert_eq!(width(both(), |_, _| false), None);
}
