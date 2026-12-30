//! The baselines of a multi-column box: the highest first baseline and the lowest last baseline of
//! its columns (<https://drafts.csswg.org/css-align-3/#baseline-export>). The numbers are Chromium's.

use blitz_dom::{QualName, ns};
use blitz_test_harness::Harness;

/// A block with one line of text, whose baseline is in the middle of the line without a font
fn line(height: u32, css: &str) -> String {
    format!(
        "<div class=k style='line-height:{height}px;{css}'>\
         <span style='display:inline-block'></span></div>"
    )
}

const FIRST: &str = "display:flex;align-items:baseline";

/// A multi-column box 100px wide next to an empty box that shows its baseline
fn harness(container: &str, columns: &str, children: &str) -> Harness {
    Harness::from_html(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} .k {{ break-inside: avoid }}
         #p {{ display: inline-block; width: 1px; height: 0 }}</style>
         <div style='{container};font:0/20px monospace'><div id=m style='display:inline-block;\
         width:100px;column-gap:0;{columns}'>{children}</div><span id=p></span></div>"
    ))
}

/// The distance from the top of the multi-column box to its baseline
fn baseline(harness: &Harness) -> f32 {
    harness.layout_rect("#p").y - harness.layout_rect("#m").y
}

/// The first and the last baseline. An inline-block is aligned by its last one.
fn baselines(columns: &str, children: &str) -> [f32; 2] {
    [FIRST, ""].map(|container| baseline(&harness(container, columns, children)))
}

#[test]
fn text_that_hangs_out_of_a_low_child_stays_in_its_column() {
    let low = |line_height| line(line_height, "height:10px");
    let normal = line(20, "");
    let nested = format!("<div class=k style='height:10px'>{}</div>", low(80));
    for (children, expected) in [
        (format!("{}{normal}", low(60)), [10.0, 30.0]),
        (low(60).repeat(2), [30.0, 30.0]),
        (format!("{normal}{}", low(60)), [10.0, 30.0]),
        (format!("{normal}{normal}{}", low(100)), [10.0, 50.0]),
        (
            format!("{}{}", low(60), line(20, "").repeat(3)),
            [10.0, 30.0],
        ),
        (format!("{nested}{normal}"), [10.0, 40.0]),
        (
            format!("{}<div class=k style='height:10px'></div>", low(60)),
            [30.0, 30.0],
        ),
    ] {
        assert_eq!(
            baselines("columns:2;height:15px", &children),
            expected,
            "{children}"
        );
    }
}

#[test]
fn all_columns_take_part() {
    let text = |line_height| line(line_height, "");
    let padded = line(20, "padding-top:20px");
    let table = "<table class=k style='border-spacing:0;line-height:60px'><td style='padding:0'>\
                 <span style='display:inline-block'></span></table>";
    for (children, expected) in [
        (text(20) + &text(20), [10.0, 10.0]),
        (text(40) + &text(20), [10.0, 20.0]),
        (text(20) + &text(40), [10.0, 20.0]),
        (padded + &text(20), [10.0, 30.0]),
        (text(20) + &text(40) + &text(20) + &text(20), [10.0, 40.0]),
        // A table has a first baseline only
        (table.to_string() + &text(20), [10.0, 10.0]),
        // Without a baseline in it, the box stands on its bottom edge
        (
            "<div class=k style='height:20px'></div>".repeat(2),
            [20.0, 20.0],
        ),
        (String::new(), [0.0, 0.0]),
    ] {
        assert_eq!(baselines("columns:2", &children), expected, "{children}");
        let [first, last] = expected.map(|baseline| baseline + 10.0);
        let edges = "columns:2;padding:7px 0;border:solid;border-width:3px 0";
        if children.contains("span") {
            assert_eq!(baselines(edges, &children), [first, last], "{children}");
        }
    }
    // Layout containment hides the baselines
    let children = text(20) + &text(40);
    assert_eq!(
        baselines("columns:2;contain:layout", &children),
        [40.0, 40.0]
    );
}

#[test]
fn a_relative_offset_moves_neither_the_columns_nor_the_baseline() {
    let places = |columns: &str, children: &str| -> Vec<(f32, f32)> {
        let harness = harness("", columns, children);
        let place = |child| {
            let rect = harness.layout_rect_of(child);
            (rect.x, rect.y)
        };
        harness.query_all(".k").into_iter().map(place).collect()
    };
    let children = line(20, "position:relative;top:30px") + &line(20, "");
    for columns in ["columns:2", "columns:2;height:15px"] {
        assert_eq!(baselines(columns, &children), [10.0, 10.0], "{columns}");
        assert_eq!(places(columns, &children), [(0.0, 30.0), (50.0, 0.0)]);
    }
    let float = line(20, "float:left;width:10px;position:relative;top:-15px");
    let children = line(20, "").repeat(2) + &float + &line(20, "");
    let columns = "columns:2;height:25px";
    let expected = [(0.0, 0.0), (50.0, 0.0), (100.0, -15.0), (100.0, 0.0)];
    assert_eq!(places(columns, &children), expected);
    assert_eq!(baselines(columns, &children), [10.0, 10.0]);
}

#[test]
fn the_baseline_moves_with_the_aligned_content() {
    let columns = "columns:1;height:100px;align-content:end";
    assert_eq!(baselines(columns, &line(20, "")), [90.0, 90.0]);
}

#[test]
fn a_changed_line_gives_the_baseline_of_a_new_box() {
    for container in [FIRST, ""] {
        let load = |css: &str| {
            let first = line(20, &format!("height:10px;{css}")).replacen("<div ", "<div id=a ", 1);
            harness(container, "columns:2;height:15px", &(first + &line(20, "")))
        };
        let mut changed = load("");
        for css in [
            "line-height:60px",
            "line-height:8px",
            "line-height:100px",
            "",
        ] {
            let node = changed.node("#a");
            let name = QualName::new(None, ns!(), "style".into());
            let style = format!("line-height:20px;height:10px;{css}");
            let mut doc = changed.base_mut();
            doc.mutate().set_attribute(node, name, &style);
            drop(doc);
            changed.pump();
            assert_eq!(
                baseline(&changed),
                baseline(&load(css)),
                "{container} {css}"
            );
        }
    }
}

#[test]
fn nested_multi_column_boxes_take_linear_time() {
    // Measuring each level twice would take minutes for 25 levels
    for (innermost, expected) in [(line(20, ""), [5.0, 10.0]), (String::new(), [0.0, 0.0])] {
        let mut children = innermost;
        let has_text = !children.is_empty();
        for _ in 0..25 {
            let next = if has_text {
                line(10, "")
            } else {
                String::new()
            };
            children = format!("<div class=k style='columns:2'>{children}{next}</div>");
        }
        assert_eq!(baselines("columns:2", &children), expected);
    }
}
