//! Floats and lines are placed in the block formatting context before the margins that collapse
//! through the top of the blocks around them are all known, so these are looked up beforehand.
//! The expected positions are those of Chrome.

use blitz_test_harness::Harness;

/// The y of each selector in a 200px wide formatting context with `content`, and its height
fn positions<const N: usize>(content: &str, selectors: [&str; N]) -> ([f32; N], f32) {
    let harness = Harness::from_html(&format!(
        r#"<!DOCTYPE html><style>
            body {{ margin: 0; font-size: 0; line-height: 0; }}
            #root {{ display: flow-root; width: 200px; }}
            i {{ display: inline-block; width: 50px; height: 20px; }}
            .l {{ float: left; width: 60px; height: 70px; }}
            .r {{ float: right; width: 60px; height: 70px; }}
            .tall {{ width: 20px; height: 300px; }}
            .wide {{ width: 130px; height: 10px; }}
        </style><div id="root">{content}</div>"#
    ));
    (
        selectors.map(|selector| harness.layout_rect(selector).y),
        harness.layout_rect("#root").height,
    )
}

#[test]
fn margin_of_a_paragraph_after_a_float() {
    // The float moves down with the paragraph, so five lines are beside it, not four
    let content = format!(
        r#"<div><div class="l" id="float" style="width: 100px; height: 90px"></div>
            <div style="margin-top: 16px">{}<i id="tenth"></i><i id="next"></i></div></div>"#,
        "<i></i>".repeat(9)
    );
    assert_eq!(
        positions(&content, ["#float", "#tenth", "#next"]),
        ([16.0, 96.0, 116.0], 136.0)
    );
}

#[test]
fn float_after_a_block_whose_margin_leaves_the_parent() {
    let content = r#"<div><div style="margin-top: 10px"><div style="height: 80px"></div>
            <div class="r" id="a"></div></div>
        <div class="r" id="b"></div></div>"#;
    assert_eq!(positions(content, ["#a", "#b"]), ([90.0, 90.0], 160.0));
}

#[test]
fn margins_that_collapse_through_empty_blocks() {
    let content = r#"<div style="height: 10px"></div>
        <div style="margin-top: 20px"><div class="l" id="a"></div>
            <div style="margin: 30px 0"></div><div style="margin-top: 40px; height: 5px"></div></div>
        <div class="l" id="b" style="width: 150px"></div>"#;
    assert_eq!(positions(content, ["#a", "#b"]), ([50.0, 120.0], 190.0));
}

#[test]
fn negative_margin_moves_the_floats_together() {
    let content = r#"<div class="l" id="a" style="height: 30px"></div>
        <div style="height: 0; margin-top: -30px"><div class="r" id="b"></div></div>
        <div style="height: 1px"></div>"#;
    let (y, _) = positions(&format!("<div>{content}</div>"), ["#a", "#b"]);
    assert_eq!(y, [-30.0, -30.0]);
}

#[test]
fn formatting_context_below_a_short_float() {
    // Its margin leaves its parent, which puts it below the float
    let content = r#"<div class="l" style="height: 15px"></div>
        <div><div id="a" style="overflow: hidden; margin-top: 20px; height: 10px"></div></div>"#;
    assert_eq!(positions(content, ["#a"]), ([20.0], 30.0));
    // Here it is pushed down by the float instead, so its margin does not leave its parent
    let content = r#"<div class="l"></div><div id="parent"><div style="margin-top: 10px"></div>
        <div id="a" style="overflow: hidden; margin-top: 20px; height: 10px; width: 150px"></div>
        <div class="r" id="b"></div></div>"#;
    assert_eq!(
        positions(content, ["#parent", "#a", "#b"]),
        ([10.0, 70.0, 80.0], 150.0)
    );
}

#[test]
fn clearance_keeps_a_margin_inside() {
    let content = |margin| {
        format!(
            r#"<div class="l" style="height: 25px"></div>
            <div id="parent"><div id="a" style="clear: left; margin-top: {margin}; height: 10px"></div></div>
            <div class="r" id="b"></div>"#
        )
    };
    let selectors = ["#parent", "#a", "#b"];
    let without = positions(&content("30px"), selectors);
    assert_eq!(without, ([30.0, 30.0, 40.0], 110.0));
    let with = positions(&content("10px"), selectors);
    assert_eq!(with, ([0.0, 25.0, 35.0], 105.0));
}

/// A block whose height is limited by its content keeps the margins and floats that reach out of
/// it, also when the box around it is measured
#[test]
fn height_limited_by_the_content() {
    let cases = [
        // The margin collapses through the block
        (
            "height: 10px; max-height: min-content",
            r#"<div style="margin-bottom: 25px"></div>"#,
            [25.0, 25.0],
        ),
        (
            "height: 10px; min-height: min-content",
            r#"<div style="margin-bottom: 25px"></div>"#,
            [25.0, 35.0],
        ),
        // The margin below the content is not part of the content's height
        (
            "height: 100px; max-height: fit-content; border-top: 2px solid",
            r#"<div style="margin-top: 10px"></div>"#,
            [0.0, 2.0],
        ),
        (
            "height: 40px; max-height: fit-content",
            r#"<div style="height: 20px; margin: 5px 0 30px"></div>"#,
            [5.0, 25.0],
        ),
        // A float sticks out of the block
        (
            "height: 10px; min-height: min-content",
            r#"<div class="l"></div><div style="height: 20px"></div>"#,
            [0.0, 20.0],
        ),
        (
            "min-height: 30px; max-height: min-content",
            r#"<div class="l"></div><div style="height: 40px"></div>"#,
            [0.0, 40.0],
        ),
    ];
    let boxes = [
        "display: flow-root",
        "float: left; width: 200px",
        "display: inline-block; vertical-align: top; width: 200px",
        "display: table-cell; width: 200px",
    ];
    for (style, content, expected) in cases {
        for outer in boxes {
            let html = format!(
                r#"<div style="display: flex; flex-direction: column"><div>
                    <div id="outer" style="{outer}"><div id="a" style="{style}">{content}</div>
                        <div id="b"></div></div></div></div>"#
            );
            let ([a, b], _) = positions(&html, ["#a", "#b"]);
            assert_eq!([a, b], expected, "{style} in {outer}");
            let float_bottom = if content.contains("class") { 70.0 } else { 0.0 };
            let height = positions(&html, []).1;
            assert_eq!(height, expected[1].max(float_bottom), "{style} in {outer}");
        }
    }
}

#[test]
fn float_out_of_a_limited_height_in_a_measured_slot() {
    // The flow root is measured to find its place beside the floats
    let content = r#"<div class="l" style="height: 50px"></div>
        <div class="l" style="height: 90px; clear: left; width: 120px"></div>
        <div id="a" style="display: flow-root"><div style="height: 5px; min-height: min-content">
            <div class="r"></div></div></div>"#;
    assert_eq!(positions(content, ["#a"]), ([0.0], 140.0));
}

#[test]
fn line_with_only_an_empty_box_separates_margins() {
    let content = r#"<div id="a"><i style="height: 0"></i>
        <div id="b" style="margin-top: 10px; height: 5px"></div></div>"#;
    assert_eq!(positions(content, ["#a", "#b"]), ([0.0, 10.0], 15.0));
}

/// The content, the ids of boxes and their expected y, and the expected height around them
type Case = (&'static str, &'static [(&'static str, f32)], f32);

#[test]
fn floats_between_collapsing_margins() {
    let cases: [Case; 14] = [
        // A formatting context that has to go below the float leaves that where it is
        (
            r#"<div><div class="l" id="a" style="width: 200px"></div>
                <div id="b" style="overflow: hidden; margin-top: 30px; width: 150px; height: 10px"></div></div>
            <div class="l" id="c"></div>"#,
            &[("#a", 0.0), ("#b", 70.0), ("#c", 80.0)],
            150.0,
        ),
        // One beside the float moves it down
        (
            r#"<div><div class="l" id="a"></div>
                <div id="b" style="overflow: hidden; margin-top: 16px; height: 20px"></div></div>
            <div class="l" id="c"></div><div id="d" style="clear: left; height: 1px"></div>"#,
            &[("#a", 16.0), ("#b", 16.0), ("#c", 36.0), ("#d", 106.0)],
            107.0,
        ),
        (
            r#"<div><div><div class="l" id="a"></div>
                <div id="b" style="overflow: hidden; margin-top: 16px; height: 20px"></div></div>
            <div id="d" style="clear: left; height: 1px"></div></div>"#,
            &[("#a", 16.0), ("#b", 16.0), ("#d", 86.0)],
            87.0,
        ),
        // The float is above the margin of the cleared block, which needs no clearance
        (
            r#"<div style="height: 20px"></div>
            <div style="margin-top: 10px"><div class="l" id="a"></div></div>
            <div id="b" style="clear: left; margin-top: 80px; height: 10px"></div>"#,
            &[("#a", 30.0), ("#b", 100.0)],
            110.0,
        ),
        // Only margins that touch the top edge count
        (
            r#"<div style="margin-top: 8px"><div class="l" id="a"></div>
                <div style="padding-top: 1px"><div style="margin: 20px 0"></div></div></div>
            <div class="l" id="b"></div>"#,
            &[("#a", 8.0), ("#b", 29.0)],
            99.0,
        ),
        // Clearance ends the margins that move the parent
        (
            r#"<div class="l" style="height: 30px"></div>
            <div id="a"><div style="margin-top: 10px"></div>
                <div id="b" style="margin-top: 15px; clear: left; height: 5px"></div></div>
            <div class="r" id="c"></div>"#,
            &[("#a", 10.0), ("#b", 30.0), ("#c", 35.0)],
            105.0,
        ),
        (
            r#"<div id="a"><div class="l" style="height: 30px"></div>
                <div id="b" style="margin-top: 50px; clear: left; height: 5px"></div></div>
            <div class="r" id="c"></div>"#,
            &[("#a", 0.0), ("#b", 30.0), ("#c", 35.0)],
            105.0,
        ),
        // A block in one with clearance doesn't adjoin the float any more
        (
            r#"<div><div class="r" style="height: 15px"></div>
                <div id="a" style="clear: right; margin-top: -5px">
                    <div style="margin-bottom: -5px; clear: both"></div>
                    <div id="b" style="height: 10px"></div></div></div>"#,
            &[("#a", 15.0), ("#b", 15.0)],
            25.0,
        ),
        // The margin box of a float has no negative height
        (
            r#"<div class="r"></div><div class="r" style="width: 120px; height: 0; margin-bottom: -10px"></div>
            <div class="r" id="a" style="width: 120px; height: 30px; margin-top: 5px"></div>"#,
            &[("#a", 5.0)],
            70.0,
        ),
        // Beside another float, `#a` can't be moved later on
        (
            r#"<div class="r tall"></div><div style="margin-top: 8px"><div class="l" id="a"></div>
                <div style="margin: 12px 0; height: 5px"></div><div style="margin: 50px 0"></div></div>
            <div class="l wide" id="b"></div>"#,
            &[("#a", 12.0), ("#b", 82.0)],
            300.0,
        ),
        (
            r#"<div class="r tall"></div><div style="margin-top: 8px"><div class="l" id="a"></div>
                <div style="margin: 12px 0; padding-bottom: 5px"></div><div style="margin: 50px 0"></div></div>
            <div class="l wide" id="b"></div>"#,
            &[("#a", 12.0), ("#b", 82.0)],
            300.0,
        ),
        (
            r#"<div class="r tall"></div><div style="margin-top: 8px"><div class="l" id="a"></div>
                <div style="margin: 12px 0; height: 40px; max-height: min-content"></div>
                <div style="margin: 50px 0 0; height: 5px"></div></div>
            <div class="l wide" id="b"></div>"#,
            &[("#a", 50.0), ("#b", 120.0)],
            300.0,
        ),
        (
            r#"<div class="r tall"></div><div style="margin-top: 8px"><div class="l" id="a"></div>
                <div style="margin: 12px 0"><i style="height: 0"></i></div>
                <div style="margin: 50px 0 0; height: 5px"></div></div>
            <div class="l wide" id="b"></div>"#,
            &[("#a", 12.0), ("#b", 82.0)],
            300.0,
        ),
        // Percentages are of the width
        (
            r#"<div class="r tall"></div><div style="margin-top: 8px; width: 50%">
                <div class="l" id="a"></div><div style="margin: 40% 0 0; height: 5px"></div></div>
            <div class="l wide" id="b"></div>"#,
            &[("#a", 40.0), ("#b", 110.0)],
            300.0,
        ),
    ];
    for (content, expected, height) in cases {
        for (id, y) in expected {
            assert_eq!(
                positions(content, [*id]),
                ([*y], height),
                "{id} in {content}"
            );
        }
    }
}

#[test]
fn looking_for_a_baseline_leaves_the_height_alone() {
    // Nothing in it has a baseline, so the block is measured once more to look for one
    let content = r#"<div id="a" style="display: inline-block; width: 100px">
        <div style="height: 0; border-top: 2px solid; margin-bottom: -1px; min-height: min-content">
            <div style="margin-top: 10px"></div></div></div>"#;
    let harness = Harness::from_html(&format!(r#"<body style="line-height: 0">{content}"#));
    assert_eq!(harness.layout_rect("#a").height, 1.0);
}

/// A formatting context after a float settles where its parent and that float are. Floats before the
/// parent stay.
#[test]
fn floats_before_a_moved_block_stay() {
    let positions_of = |outer: &str, rest: &str| {
        let content = format!(
            r#"{outer}<div><div class="r" id="b" style="height: 100px"></div>
            <div style="overflow: hidden; margin-top: 20px; height: 10px"></div></div>{rest}"#
        );
        positions(&content, ["#b", "#after", "#right"])
    };
    let left = r#"<div class="l"></div>"#;
    let clear =
        r#"<div id="after" style="clear: left"></div><div id="right" style="clear: right"></div>"#;
    let cases = [
        (left, clear, [20.0, 70.0, 120.0], 120.0),
        (
            left,
            r#"<i></i><i id="after"></i><i></i><i></i><i id="right"></i>"#,
            [20.0, 50.0, 90.0],
            120.0,
        ),
        (
            r#"<div class="r"></div>"#,
            clear,
            [20.0, 30.0, 120.0],
            120.0,
        ),
        (
            r#"<div class="l" style="height: 10px"></div>"#,
            clear,
            [20.0, 30.0, 120.0],
            120.0,
        ),
        (
            r#"<div class="l" style="height: 0"></div>"#,
            clear,
            [20.0, 30.0, 120.0],
            120.0,
        ),
        (
            left,
            r#"<div class="l" id="after" style="width: 90px"></div><div class="r" id="right"></div>"#,
            [20.0, 70.0, 120.0],
            190.0,
        ),
    ];
    for (index, (outer, rest, wanted, height)) in cases.into_iter().enumerate() {
        assert_eq!(positions_of(outer, rest), (wanted, height), "{index}");
    }
}

/// The last line of a box is where its layout beside the floats has put it
#[test]
fn last_baseline_below_an_earlier_float() {
    for last in ["", r#"<div style="height: 1px"></div>"#, "<p></p><p></p>"] {
        let content = format!(
            r#"<div style="display: inline-block; width: 100px"><div class="l"></div>
            <div><div style="display: flow-root; clear: left"><i></i></div></div>{last}</div><i id="next"
            style="height: 0"></i>"#
        );
        assert_eq!(positions(&content, ["#next"]).0, [90.0], "{last}");
    }
}

#[test]
fn last_baselines_of_nested_blocks_take_linear_time() {
    // Every level ends without a line, so the last line is looked for in each of them
    let depth = 40;
    let content = format!(
        r#"<div style="display: inline-block; width: 100px"><div class="l"></div>{}<i></i>{}</div>"#,
        "<div>".repeat(depth),
        "<p></p></div>".repeat(depth)
    );
    let empty = content.replace("<i></i>", "");
    let start = std::time::Instant::now();
    for content in [content, empty] {
        positions(&content, []);
    }
    assert!(start.elapsed().as_secs() < 20);
}
