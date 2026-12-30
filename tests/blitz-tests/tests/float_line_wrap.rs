//! A float that does not fit beside the content before it goes below that line. If the line then
//! breaks at an opportunity before the float, the float moves on with the content around it.

use blitz_test_harness::Harness;

/// `content` has 50x10 boxes and 10px high floats as wide as the 120px container.
fn positions<const N: usize>(content: &str, selectors: [&str; N]) -> [f32; N] {
    let harness = Harness::from_html(&format!(
        r#"<!DOCTYPE html><style>
            body {{ margin: 0; font-size: 0; line-height: 0; }}
            i, b {{ display: inline-block; width: 50px; height: 10px; }}
            b {{ float: left; width: 120px; }}
        </style>
        <div style="width: 120px">{content}</div>"#
    ));
    selectors.map(|selector| harness.layout_rect(selector).y)
}

#[test]
fn float_after_the_break_is_placed_once() {
    let content = r#"<i></i> <nobr><i id="a"></i><b id="float"></b><i id="b"></i></nobr>
        <i id="c"></i>"#;
    assert_eq!(
        positions(content, ["#a", "#b", "#float", "#c"]),
        [10.0, 10.0, 20.0, 30.0]
    );
}

#[test]
fn float_before_the_break_is_placed_below_the_line() {
    let content = r#"<i></i> <i id="a"></i><b id="float"></b> <i id="b"></i>"#;
    let selectors = ["#a", "#float", "#b"];
    assert_eq!(positions(content, selectors), [0.0, 10.0, 20.0]);
    // Another float to come makes no difference
    let content = format!(r#"{content} <i></i><b id="last"></b>"#);
    assert_eq!(positions(&content, selectors), [0.0, 10.0, 20.0]);
    assert_eq!(positions(&content, ["#last"]), [30.0]);
}

#[test]
fn break_between_two_floats() {
    let content =
        r#"<i></i><b id="first"></b> <nobr><i id="a"></i><b id="second"></b><i></i></nobr>"#;
    assert_eq!(
        positions(content, ["#first", "#a", "#second"]),
        [10.0, 20.0, 30.0]
    );
}

#[test]
fn next_line_wraps_before_the_float() {
    // The hanging indent leaves room for three of the letters before the float
    let content = r#"<div style="width: 10ch; font: 10px/10px monospace; overflow-wrap: anywhere;
        text-indent: 7ch hanging">aaaa bbbb<b id="float"></b>bb</div>"#;
    assert_eq!(positions(content, ["#float"]), [30.0]);
}

#[test]
fn float_below_the_last_line_adds_no_line() {
    let content = r#"<div style="line-height: 10px"><i style="vertical-align: top"></i>
            <b id="float"></b></div>
        <div id="after"></div>"#;
    assert_eq!(positions(content, ["#float", "#after"]), [10.0, 10.0]);
}

/// The y of `selectors` and the x of all `i`, in a container with 20px wide and 25px high floats
fn boxes<const N: usize>(content: &str, selectors: [&str; N]) -> ([f32; N], Vec<(f32, f32)>) {
    let html = format!(
        r#"<!DOCTYPE html><style>
            body {{ margin: 0; font-size: 0; line-height: 0; }}
            i, b {{ display: inline-block; width: 50px; height: 10px; }}
            b {{ float: left; width: 20px; height: 25px; }}
        </style>
        <div style="width: 120px">{content}</div>"#
    );
    let harness = Harness::from_html(&html);
    let boxes = harness.query_all("i").into_iter().map(|id| {
        let doc = harness.base();
        let mut position = (0.0, 0.0);
        let mut current = Some(id);
        while let Some(node) = current.and_then(|id| doc.get_node(id)) {
            position.0 += node.final_layout().location.x;
            position.1 += node.final_layout().location.y;
            current = node.layout_parent.get();
        }
        position
    });
    (
        selectors.map(|selector| harness.layout_rect(selector).y),
        boxes.collect(),
    )
}

#[test]
fn float_that_fitted_moves_on_with_the_line() {
    let lines = [
        (0.0, 0.0),
        (20.0, 10.0),
        (60.0, 10.0),
        (20.0, 20.0),
        (70.0, 20.0),
        (20.0, 30.0),
    ];
    let content = r#"<i></i> <nobr><i style="width: 40px"></i><b id="float"></b><i></i></nobr>
        <i></i><i></i><i></i>"#;
    assert_eq!(boxes(content, ["#float"]), ([10.0], lines.to_vec()));
}

#[test]
fn float_before_the_break_stays() {
    let content = r#"<i></i><b id="first"></b> <nobr><i style="width: 40px"></i>
        <b id="second"></b><i></i></nobr> <i></i>"#;
    // There is no room for the second line beside the first float
    assert_eq!(
        boxes(content, ["#first", "#second"]),
        (
            [0.0, 25.0],
            vec![(20.0, 0.0), (20.0, 25.0), (60.0, 25.0), (20.0, 35.0)]
        )
    );
}

#[test]
fn line_moves_below_a_float_with_its_own() {
    // The content does not fit between the first two and its own float
    let content = r#"<b style="width: 10px; height: 5px"></b>
        <b style="float: right; width: 50px; height: 12px"></b><nobr><i style="width: 40px"></i>
        <b id="float"></b><i></i></nobr>"#;
    assert_eq!(
        boxes(content, ["#float"]),
        ([12.0], vec![(20.0, 12.0), (60.0, 12.0)])
    );
}

#[test]
fn cleared_float_goes_below_the_line() {
    let content =
        r#"<b style="height: 5px"></b><i></i><b id="float" style="clear: left"></b><i></i>"#;
    assert_eq!(
        boxes(content, ["#float"]),
        ([10.0], vec![(20.0, 0.0), (70.0, 0.0)])
    );
}

#[test]
fn line_without_its_float_ends_where_it_did() {
    // There would be room for the rest once the float has moved on
    let content = r#"<i></i> <nobr><i style="width: 40px"></i><b id="float"></b><i style="width: 25px"></i></nobr>"#;
    let lines = vec![(0.0, 0.0), (20.0, 10.0), (60.0, 10.0)];
    assert_eq!(boxes(content, ["#float"]), ([10.0], lines));
    // It is still aligned in the full width
    let content = format!(r#"<div style="text-align: right">{content}</div>"#);
    let lines = vec![(70.0, 0.0), (55.0, 10.0), (95.0, 10.0)];
    assert_eq!(boxes(&content, ["#float"]), ([10.0], lines));
}

/// The expected positions are those of Chrome
#[test]
fn retried_lines_with_floats() {
    // A line below a float, as it is too wide for the space beside that, whose own float then moves on
    let content = r#"<b style="width: 70px"></b><i style="width: 70px"></i>
        <nobr><i style="width: 20px"></i><b id="float"></b><i style="width: 40px"></i></nobr>"#;
    let lines = vec![(0.0, 25.0), (20.0, 35.0), (40.0, 35.0)];
    assert_eq!(boxes(content, ["#float"]), ([35.0], lines));

    // A line that is too tall for the space beside the first float, whose own float is not above the second
    let content = r#"<b style="width: 40px; height: 5px"></b><b style="clear: left; width: 60px"></b>
        <nobr><i style="width: 20px"></i><b id="float" style="float: right; width: 10px"></b><i style="width: 20px"></i></nobr>"#;
    let lines = vec![(60.0, 0.0), (80.0, 0.0)];
    assert_eq!(boxes(content, ["#float"]), ([10.0], lines));

    // A line that is only too wide beside its own float
    let content =
        r#"<nobr><i style="width: 40px"></i><b id="float"></b><i style="width: 70px"></i></nobr>"#;
    let lines = vec![(20.0, 0.0), (60.0, 0.0)];
    assert_eq!(boxes(content, ["#float"]), ([0.0], lines));

    // Lines above
    let content = r#"<i></i><i></i> <i></i>
        <nobr><i style="width: 40px"></i><b id="float"></b><i></i></nobr>"#;
    let lines = vec![
        (0.0, 0.0),
        (50.0, 0.0),
        (0.0, 10.0),
        (20.0, 20.0),
        (60.0, 20.0),
    ];
    assert_eq!(boxes(content, ["#float"]), ([20.0], lines));

    // The box before the float has no width, and neither has the float, so both fit on the first line
    let content = r#"<i></i> <nobr><i style="width: 0"></i><b id="float" style="width: 0"></b><i style="width: 80px"></i></nobr>"#;
    let lines = vec![(0.0, 0.0), (0.0, 10.0), (0.0, 10.0)];
    assert_eq!(boxes(content, ["#float"]), ([10.0], lines));

    // The second line keeps the float that did not fit on the first one, and the next one moves on
    let content = r#"<i style="width: 60px"></i>
        <nobr><i style="width: 10px"></i><b id="a" style="width: 53px; height: 5px"></b><i style="width: 51px"></i></nobr>
        <nobr><i style="width: 2px"></i><b id="b" style="width: 2px; height: 5px"></b><i style="width: 80px"></i></nobr>"#;
    let lines = vec![
        (0.0, 0.0),
        (53.0, 10.0),
        (63.0, 10.0),
        (2.0, 20.0),
        (4.0, 20.0),
    ];
    assert_eq!(boxes(content, ["#a", "#b"]), ([10.0, 20.0], lines));
}

#[test]
fn boxes_in_a_float_that_moves_on_are_positioned_once() {
    let harness = Harness::from_html(
        r#"<div id="root" style="position: relative; width: 120px; font-size: 0">
            <i style="display: inline-block; width: 50px; height: 10px"></i> <nobr>
            <i style="display: inline-block; width: 40px; height: 10px"></i><b style="float: left; width: 20px">
            <b style="position: absolute"></b></b><i style="display: inline-block; width: 50px"></i></nobr></div>"#,
    );
    let doc = harness.base();
    let root = doc.get_node(harness.node("#root")).unwrap();
    assert_eq!(root.hoisted_children.borrow().len(), 1);
}

#[test]
fn many_floats_that_move_on() {
    // Every line starts over once for its float
    let count = 4000;
    let content = r#"<i style="width: 90px"></i> <nobr><i style="width: 10px"></i>
        <b style="height: 5px"></b><i></i></nobr> "#
        .repeat(count);
    let start = std::time::Instant::now();
    let (_, positions) = boxes(&content, []);
    assert_eq!(positions.last().unwrap().1, (20 * count) as f32 - 10.0);
    assert!(start.elapsed().as_secs() < 60);
}

/// The line is laid out again below each of the floats above it. That must not visit all of the text
/// after the line every time.
#[test]
fn a_line_that_passes_many_floats_looks_ahead_a_little() {
    let count = 3000;
    let above = r#"<b style="clear: left; width: 60px"></b>"#.repeat(count);
    let rest = "<i></i> ".repeat(count);
    let time = |line: &str| {
        let start = std::time::Instant::now();
        let content = format!("{above}{line}{rest}");
        let y = positions(&content, ["#a"]);
        assert_eq!(y, [(10 * count) as f32], "{line}");
        start.elapsed()
    };
    let plain = time(r#"<i id="a" style="width: 90px"></i> "#);
    let with_float = time(r#"<i id="a" style="width: 90px"></i><b style="width: 40px"></b> "#);
    assert!(
        with_float < 3 * plain,
        "{with_float:?}, {plain:?} without a float"
    );
}
