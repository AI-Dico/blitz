//! `flow-start`, `flow-end` and `anchor-center`, which our branch of Stylo parses.

use blitz_test_harness::Harness;

/// The position of `#item`, 20 by 20 pixels, in a 100 by 100 pixel box at 0, 0
fn position(container: &str, item: &str) -> (f32, f32) {
    let page = Harness::from_html(&format!(
        "<!DOCTYPE html><body style='margin:0'>\
        <div style='position:relative;width:100px;height:100px;{container}'>\
        <div id=item style='width:20px;height:20px;{item}'></div></div>"
    ));
    let rect = page.layout_rect("#item");
    (rect.x, rect.y)
}

#[test]
fn flow_start_and_flow_end() {
    for (container, item) in [
        ("display:flex;justify-content:flow-start", ""),
        ("display:flex;justify-content:flow-end", ""),
        (
            "display:flex;flex-direction:row-reverse;justify-content:flow-start",
            "",
        ),
        (
            "display:flex;flex-flow:wrap-reverse;align-content:flow-start",
            "",
        ),
        (
            "display:flex;flex-flow:wrap-reverse;align-items:safe flow-end",
            "",
        ),
        (
            "display:flex;flex-flow:wrap-reverse",
            "align-self:flow-start",
        ),
        ("display:grid", "place-self:flow-end flow-start"),
        ("display:grid;place-content:flow-end", ""),
        (
            "display:flex;flex-direction:row-reverse",
            "position:absolute;align-self:flow-end",
        ),
    ] {
        let flex = |style: &str| {
            style
                .replace("flow-start", "flex-start")
                .replace("flow-end", "flex-end")
        };
        let expected = position(&flex(container), &flex(item));
        assert_eq!(position(container, item), expected, "{container} / {item}");
    }
    assert_eq!(
        position(
            "display:flex;flex-direction:row-reverse;justify-content:flow-start",
            ""
        ),
        (80.0, 0.0)
    );
    assert_eq!(
        position("display:grid;place-content:flow-end", ""),
        (80.0, 80.0)
    );
}

#[test]
fn anchor_center_without_an_anchor_is_center() {
    for (item, expected) in [
        ("justify-self:anchor-center", (40.0, 0.0)),
        ("inset:0;place-self:anchor-center", (40.0, 40.0)),
        ("inset:0;align-self:unsafe anchor-center", (0.0, 40.0)),
    ] {
        assert_eq!(
            position("", &format!("position:absolute;{item}")),
            expected,
            "{item}"
        );
    }
}
