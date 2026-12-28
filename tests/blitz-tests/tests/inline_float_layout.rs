//! A float in inline content has the same layout as one between blocks, apart from its place: the
//! offsets of `position: relative` (CSS2 §9.4.3), its own scrollable overflow and what it adds
//! to that of its container (css-overflow-3 §2.2), and its padding.

use blitz_test_harness::Harness;

/// The `#float` with `style` in a 200px by 100px scroll container, first below a block and then
/// below the same block in inline content.
fn harnesses(container: &str, style: &str, content: &str) -> [Harness; 2] {
    ["", "<i></i>"].map(|inline_content| {
        Harness::from_html(&format!(
            r#"<!DOCTYPE html><style>
                body {{ margin: 0; font-size: 0; line-height: 0; }}
                i {{ display: inline-block; vertical-align: top; height: 20px; }}
                #container {{ width: 200px; height: 100px; overflow: auto; }}
                #float {{ float: left; width: 40px; height: 20px; }}
                #content {{ width: 60px; height: 120px; }}
            </style>
            <div id="container" style="{container}"><div style="height: 50px"></div>{inline_content}
                <div id="float" style="{style}">{content}</div></div>"#
        ))
    })
}

fn position(harness: &Harness) -> (f32, f32) {
    let rect = harness.layout_rect("#float");
    (rect.x, rect.y)
}

fn scroll_size(harness: &Harness, selector: &str) -> (f32, f32) {
    let doc = harness.base();
    let node = doc.get_node(harness.node(selector)).unwrap();
    (node.scroll_width(), node.scroll_height())
}

#[test]
fn relative_float_is_offset_from_its_place() {
    for (container, style, expected) in [
        ("", "left: 15px; top: 8px", (15.0, 58.0)),
        ("", "right: 15px; bottom: 8px", (-15.0, 42.0)),
        (
            "",
            "left: 15px; right: 1px; top: 8px; bottom: 1px",
            (15.0, 58.0),
        ),
        ("direction: rtl", "left: 1px; right: 15px", (-15.0, 50.0)),
        ("direction: rtl", "left: 15px", (15.0, 50.0)),
        ("", "left: 10%; top: 10%", (20.0, 60.0)),
        ("height: auto", "left: 10%; top: 10%", (20.0, 50.0)),
        ("", "position: static; left: 15px", (0.0, 50.0)),
    ] {
        for harness in harnesses(container, &format!("position: relative; {style}"), "") {
            assert_eq!(position(&harness), expected, "{container}; {style}");
        }
    }
}

#[test]
fn offset_of_a_relative_float_moves_no_other_box() {
    let harness = Harness::from_html(
        r#"<!DOCTYPE html><style>
            body { margin: 0; font-size: 0; line-height: 0; }
            i, b { display: inline-block; vertical-align: top; width: 40px; height: 20px; }
        </style>
        <div style="width: 200px">
            <i></i><b style="float: left; position: relative; left: 15px; top: 8px"></b><i id="a"></i>
        </div>"#,
    );
    assert_eq!(harness.layout_rect("#a").x, 80.0);
    assert_eq!(harness.layout_rect("#a").y, 0.0);
}

#[test]
fn float_with_overflow_has_a_scroll_range() {
    for harness in harnesses("", "overflow: auto", r#"<div id="content"></div>"#) {
        assert_eq!(scroll_size(&harness, "#float"), (60.0, 120.0));
        // Of the float, only its own box can be scrolled to
        assert_eq!(scroll_size(&harness, "#container"), (200.0, 100.0));
    }
}

#[test]
fn float_adds_to_the_scroll_range_of_its_container() {
    let content = r#"<div id="content"></div>"#;
    for (style, content, expected) in [
        ("width: 300px; height: 150px", "", (300.0, 200.0)),
        ("margin: 10px 0 0 180px", "", (220.0, 100.0)),
        (
            "position: relative; left: 180px; top: 80px",
            "",
            (220.0, 150.0),
        ),
        (
            "width: 0; height: 0; position: relative; left: 300px; top: 100px",
            "",
            (200.0, 100.0),
        ),
        // The content overflows the float, and is 60px wide and 120px high
        ("margin-left: 150px", content, (210.0, 170.0)),
        (
            "margin-left: 150px; border: 5px solid",
            content,
            (215.0, 175.0),
        ),
        (
            "margin-left: 150px; overflow-x: clip",
            content,
            (200.0, 170.0),
        ),
        (
            "margin-left: 150px; overflow-y: clip",
            content,
            (210.0, 100.0),
        ),
        (
            "margin-left: 150px; contain: layout",
            content,
            (200.0, 100.0),
        ),
    ] {
        for harness in harnesses("", style, content) {
            assert_eq!(scroll_size(&harness, "#container"), expected, "{style}");
        }
    }
    // Right-to-left content overflows the float on the left
    for harness in harnesses("direction: rtl", "", content) {
        assert_eq!(scroll_size(&harness, "#container"), (220.0, 170.0));
    }
    // Content above the container only counts if that does not scroll
    let content = r#"<div id="content" style="position: relative; top: -80px"></div>"#;
    for harness in harnesses("overflow: visible", "", content) {
        let doc = harness.base();
        let container = doc.get_node(harness.node("#container")).unwrap();
        let overflow = container.final_layout().scrollable_overflow_rect;
        assert_eq!((overflow.top(), overflow.bottom()), (-30.0, 90.0));
    }
}

#[test]
fn percentage_padding_of_a_float_is_a_fraction_of_the_width() {
    for harness in harnesses("", "padding: 10%", "") {
        let doc = harness.base();
        let layout = *doc.get_node(harness.node("#float")).unwrap().final_layout();
        assert_eq!((layout.padding.left, layout.padding.top), (20.0, 20.0));
    }
}

#[test]
fn stretched_float_fills_the_height() {
    for harness in harnesses("", "height: stretch; margin: 10px 0 5px", "") {
        assert_eq!(harness.layout_rect("#float").height, 85.0);
    }
}

#[test]
fn scroll_container_cannot_reach_a_float_ahead_of_its_origin() {
    for (style, expected) in [
        ("left: 180px; top: 90px", (220.0, 110.0)),
        ("left: -20px; top: 90px", (200.0, 110.0)),
        ("left: -60px; top: 90px", (200.0, 100.0)),
        ("left: 180px; top: -30px", (200.0, 100.0)),
    ] {
        assert_eq!(inline_scroll_size("ltr", style), expected, "{style}");
    }
    // The float starts at the right edge, which is where the origin is
    for (style, expected) in [
        ("left: -180px; top: 90px", (220.0, 110.0)),
        ("left: 20px; top: 90px", (200.0, 110.0)),
        ("left: 60px; top: 90px", (200.0, 100.0)),
    ] {
        assert_eq!(inline_scroll_size("rtl", style), expected, "rtl; {style}");
    }
}

/// The scroll size of a 200px by 100px container which holds a relatively positioned float of
/// 40px by 20px in inline content
fn inline_scroll_size(direction: &str, style: &str) -> (f32, f32) {
    let harness = Harness::from_html(&format!(
        r#"<!DOCTYPE html><style>
            body {{ margin: 0; font-size: 0; line-height: 0; }}
            #container {{ width: 200px; height: 100px; border: 5px solid; overflow: auto; }}
            #float {{ float: inline-start; position: relative; width: 40px; height: 20px; }}
        </style>
        <div id="container" style="direction: {direction}"><i style="display: inline-block"></i>
            <div id="float" style="{style}"></div></div>"#
    ));
    scroll_size(&harness, "#container")
}

#[test]
fn block_without_scrolling_keeps_a_float_ahead_of_it() {
    let harness = Harness::from_html(
        r#"<!DOCTYPE html><body style="margin: 0; font-size: 0; line-height: 0">
        <div id="container" style="width: 200px; height: 100px; overflow: auto">
            <div style="margin-left: 100px"><i style="display: inline-block"></i>
                <div style="float: left; position: relative; left: -60px; top: 90px;
                    width: 40px; height: 20px"></div>
            </div>
        </div>"#,
    );
    assert_eq!(scroll_size(&harness, "#container"), (200.0, 110.0));
}
