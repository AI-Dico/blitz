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
