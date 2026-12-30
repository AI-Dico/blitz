//! What the columns of a table get if `min-width` makes it wider than they need, as Chromium has it
//! (<https://drafts.csswg.org/css-tables-3/#distributing-width-to-columns>).

use blitz_dom::{QualName, ns};
use blitz_test_harness::Harness;

/// The widths of `#t` and of the cells in its first row. Each cell has a box in it to give it content.
fn harness(table: &str, cells: &[(&str, u32)]) -> Harness {
    let cells: String = cells
        .iter()
        .map(|(css, content)| {
            format!("<td style='{css}'><div style='width:{content}px;height:9px'></div>")
        })
        .collect();
    Harness::from_html(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} td {{ padding: 0 }}</style>
         <table id=t style='border-spacing:0;{table}'><tr>{cells}</table>"
    ))
}

fn widths(harness: &Harness) -> Vec<f32> {
    let width = |id| (harness.layout_rect_of(id).width * 10.0).round() / 10.0;
    let boxes = harness.query_all("#t, td");
    boxes.into_iter().map(width).collect()
}

const FIXED: &[(&str, u32)] = &[("width:50px", 20), ("width:100px", 20)];
const FIXED_AND_PERCENT: &[(&str, u32)] = &[("width:50px", 20), ("width:30%", 20)];

#[test]
fn fixed_columns_share_the_width_that_min_width_adds() {
    let zero = &[("width:0", 0), ("width:0", 0)];
    let auto = &[("", 50), ("", 100)];
    let fixed_and_auto = &[("width:50px", 20), ("", 100)];
    let two_fixed_and_percent = &[("width:50px", 20), ("width:100px", 20), ("width:20%", 20)];
    let all = &[("width:50px", 20), ("width:20%", 20), ("", 30)];
    for table in [
        "min-width:400px",
        "min-width:400px;max-width:300px",
        "min-width:400px;table-layout:fixed",
        "width:120px;min-width:400px",
        "width:400px",
    ] {
        for (cells, expected) in [
            (FIXED, &[133.0, 267.0][..]),
            (zero, &[200.0, 200.0]),
            (auto, &[133.0, 267.0]),
            (fixed_and_auto, &[50.0, 350.0]),
            (FIXED_AND_PERCENT, &[280.0, 120.0]),
            (two_fixed_and_percent, &[107.0, 213.0, 80.0]),
            (all, &[50.0, 80.0, 270.0]),
        ] {
            let widths = widths(&harness(table, cells));
            assert_eq!(widths[0], 400.0, "{table} {cells:?}");
            assert_eq!(widths[1..], *expected, "{table} {cells:?}");
        }
    }
}

#[test]
fn fixed_columns_share_the_width_of_the_fixed_table_layout() {
    let table = "table-layout:fixed;width:120px;min-width:400px";
    for (cells, expected) in [
        (FIXED, [400.0, 133.0, 267.0]),
        (FIXED_AND_PERCENT, [400.0, 280.0, 120.0]),
        (&[("width:0", 0), ("width:10%", 50)], [400.0, 0.0, 400.0]),
    ] {
        assert_eq!(widths(&harness(table, cells)), expected, "{cells:?}");
    }
}

#[test]
fn fixed_columns_share_the_width_that_a_percentage_adds() {
    // The second column needs 10% of the table, so that the table gets 500px
    for (fixed, expected) in [
        ("width:50px", [500.0, 450.0, 50.0]),
        ("width:0", [500.0, 450.0, 50.0]),
    ] {
        let content = if fixed == "width:0" { 0 } else { 20 };
        let cells = &[(fixed, content), ("width:10%", 50)];
        for table in ["", "min-width:200px"] {
            assert_eq!(widths(&harness(table, cells)), expected, "{fixed} {table}");
        }
    }
    // Without fixed columns the others share it
    let percentages = &[("width:10%", 50), ("width:20%", 30)];
    assert_eq!(widths(&harness("", percentages)), [500.0, 167.0, 333.0]);
}

#[test]
fn spacing_and_edges_come_off_the_width_that_is_shared() {
    let table =
        "min-width:400px;border-spacing:5px;padding:7px;border:3px solid;box-sizing:border-box";
    // 400 - 2 * (7 + 3) - 3 * 5 = 365
    assert_eq!(widths(&harness(table, FIXED)), [400.0, 122.0, 243.0]);
}

#[test]
fn a_changed_min_width_gives_the_columns_of_a_new_table() {
    let steps = [
        "",
        "min-width:400px",
        "min-width:90%",
        "min-width:160px",
        "",
    ];
    let mut changed = harness(steps[0], FIXED);
    for css in steps {
        let table = changed.node("#t");
        let css_text = format!("border-spacing:0;{css}");
        let name = QualName::new(None, ns!(), "style".into());
        let mut doc = changed.base_mut();
        doc.mutate().set_attribute(table, name, &css_text);
        drop(doc);
        changed.pump();
        assert_eq!(widths(&changed), widths(&harness(css, FIXED)), "{css}");
    }
}
