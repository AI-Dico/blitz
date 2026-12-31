//! CSS 2.1 Appendix E: all positioned descendants with z-index: auto share
//! one paint level (step 8) and paint in tree order among themselves.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

fn center_pixel(html: &str) -> [u8; 3] {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(100, 100, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 1.0, 100, 100, 0, 0),
        100,
        100,
    );
    let idx = (50 * 100 + 50) * 4;
    [buffer[idx], buffer[idx + 1], buffer[idx + 2]]
}

#[test]
fn later_relative_sibling_paints_above_earlier_abspos() {
    let px = center_pixel(
        r#"<html><body style="margin:0">
            <div style="position:relative; width:100px; height:100px;">
                <div style="position:absolute; inset:0; background:#0000ff;"></div>
                <div style="position:relative; width:100px; height:100px; background:#ff0000;"></div>
            </div>
        </body></html>"#,
    );
    assert_eq!(
        px,
        [255, 0, 0],
        "later positioned (z-index auto) sibling must paint above earlier abspos sibling"
    );
}

#[test]
fn abspos_paints_above_earlier_static_sibling() {
    let px = center_pixel(
        r#"<html><body style="margin:0">
            <div style="position:relative; width:100px; height:100px;">
                <div style="width:100px; height:100px; background:#0000ff;"></div>
                <div style="position:absolute; inset:0; background:#ff0000;"></div>
            </div>
        </body></html>"#,
    );
    assert_eq!(px, [255, 0, 0], "abspos must paint above in-flow content");
}

#[test]
fn earlier_abspos_stays_below_static_when_later_in_tree_order_is_static() {
    // In-flow content paints below positioned content even when the
    // positioned element comes first in tree order.
    let px = center_pixel(
        r#"<html><body style="margin:0">
            <div style="position:relative; width:100px; height:100px;">
                <div style="position:absolute; inset:0; background:#ff0000;"></div>
                <div style="width:100px; height:100px; background:#0000ff;"></div>
            </div>
        </body></html>"#,
    );
    assert_eq!(
        px,
        [255, 0, 0],
        "positioned content paints above in-flow content regardless of tree order"
    );
}

#[test]
fn abspos_hoisted_from_inline_block_in_span_paints_in_tree_order() {
    // The abspos is hoisted past its layout parent (an inline-block nested in
    // a span) to the positioned inline root, and must still paint before the
    // later positioned inline-block.
    let px = center_pixel(
        r#"<html><body style="margin:0">
            <div style="position:relative; width:100px; height:100px; font-size:0;"><span><span style="display:inline-block"><div style="position:absolute; left:0; top:0; width:100px; height:100px; background:#ff0000;"></div></span></span><span style="display:inline-block; position:relative; vertical-align:top; width:100px; height:100px; background:#0000ff;"></span></div>
        </body></html>"#,
    );
    assert_eq!(
        px,
        [0, 0, 255],
        "later positioned inline-block must paint above the earlier hoisted abspos"
    );
}

/// Red is expected on top of blue, also within a positioned box
fn assert_red_on_top(body: &str) {
    for style in ["", "position: relative"] {
        let px = center_pixel(&format!(
            "<html><head><style>body {{ margin: 0 }} .r, .b {{ width: 100px; height: 100px }}\
             .r {{ background: #ff0000 }} .b {{ background: #0000ff }}\
             .up {{ margin-top: -100px }}</style></head>\
             <body><div style='{style}'>{body}</div></body></html>"
        ));
        assert_eq!(px, [255, 0, 0], "{style}: {body}");
    }
}

#[test]
fn a_stacking_context_paints_like_a_positioned_box() {
    for style in [
        "transform: translate(0)",
        "translate: 0px",
        "filter: opacity(1)",
        "isolation: isolate",
        "clip-path: inset(0)",
    ] {
        // Above later content, also from within another box, and above earlier positioned boxes
        assert_red_on_top(&format!(
            "<div class=r style='{style}'></div><div class='b up'></div>"
        ));
        assert_red_on_top(&format!(
            "<div><div class=r style='{style}'></div></div><div class='b up'></div>"
        ));
        assert_red_on_top(&format!(
            "<div class=b style='position: relative'></div><div class='r up' style='{style}'></div>"
        ));
        // Below later positioned boxes
        assert_red_on_top(&format!(
            "<div class=b style='{style}'></div><div class='r up' style='position: relative'></div>"
        ));
        assert_red_on_top(&format!(
            "<div class=b style='{style}; float: left'></div>\
             <div class=r style='position: absolute; top: 0'></div>"
        ));
    }
}

#[test]
fn z_index_does_not_apply_to_a_static_stacking_context() {
    assert_red_on_top(
        "<div class=b style='isolation: isolate; z-index: 5'></div>\
         <div class='r up' style='position: relative; z-index: 1'></div>",
    );
    assert_red_on_top(
        "<div style='display: flex'><div class=r style='isolation: isolate; z-index: 5'></div></div>\
         <div class='b up' style='position: relative; z-index: 1'></div>",
    );
}
