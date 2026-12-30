//! Tables with more rows than an ordinary grid may have (10,000), and than 16 bits can count.
//! Every row has its place, and is painted and hit there.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{NodeId, QualName, ns};
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;

const STYLE: &str =
    "<!DOCTYPE html><style>body { margin: 0; background: white } table { border-spacing: 0 }
    td { width: 10px; height: 10px; padding: 0 }</style>";

const ROW: &str = "<tr><td>";

/// `count` rows of `cells`, the last of which has the id `last`
fn rows(count: usize, cells: &str) -> String {
    let rows = format!("<tr>{cells}").repeat(count - 1);
    format!("{rows}<tr id=last>{cells}")
}

fn load(table: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{table}<div id=after>"))
}

/// Where a box starts and ends in the block direction
fn extent(harness: &Harness, selector: &str) -> (f32, f32) {
    let rect = harness.layout_rect(selector);
    (rect.y, rect.y + rect.height)
}

fn scroll_to(harness: &mut Harness, y: f32) {
    let scroll = blitz_dom::util::Point {
        x: 0.0,
        y: y as f64,
    };
    harness.base_mut().set_viewport_scroll(scroll);
}

/// The colors at the given positions of the viewport
fn pixels<const N: usize>(harness: &mut Harness, at: [(usize, usize); N]) -> [[u8; 3]; N] {
    let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, 100, 600, 0, 0),
        100,
        600,
    );
    at.map(|(x, y)| {
        let index = 4 * (100 * y + x);
        [buffer[index], buffer[index + 1], buffer[index + 2]]
    })
}

#[test]
fn every_row_has_its_place() {
    for count in [10_001, 32_768, 100_000] {
        let harness = load(&format!("<table>{}</table>", rows(count, "<td><td>")));
        let end = 10.0 * count as f32;
        assert_eq!(extent(&harness, "table"), (0.0, end), "{count} rows");
        let last = (end - 10.0, end);
        assert_eq!(extent(&harness, "#last td"), last, "{count} rows");
        assert_eq!(extent(&harness, "#last td + td"), last, "{count} rows");
        assert_eq!(extent(&harness, "#after").0, end, "{count} rows");
    }
}

#[test]
fn spacing_and_row_groups_of_a_long_table() {
    // The footer comes first in the document
    let harness = load(&format!(
        "<table style='border-spacing:2px;border:3px solid'><tfoot id=f><tr><td></tfoot>
         <thead id=h><tr><td></thead><tbody>{}</table>",
        rows(40_000, "<td>")
    ));
    let start = |row: u32| (3 + 2 + 12 * row) as f32;
    let row = |row: u32| (start(row), start(row) + 10.0);
    assert_eq!(extent(&harness, "#h td"), row(0));
    assert_eq!(extent(&harness, "#last td"), row(40_000));
    assert_eq!(extent(&harness, "#f td"), row(40_001));
    assert_eq!(extent(&harness, "table"), (0.0, start(40_002) + 3.0));
}

#[test]
fn cells_span_rows_past_the_limits_of_a_grid() {
    // (first row, rowspan, the row that it ends before) in a table of 70,000 rows
    let check = |cells: &[(usize, &str, usize)]| {
        let mut rows = vec![ROW.to_string(); 70_000];
        for (row, span, _) in cells {
            rows[*row] += &format!("<td id=span{row}-{span} rowspan={span}>");
            rows[*row + 1] = format!("<tr><td id=next{row}>");
        }
        let harness = load(&format!("<table>{}</table>", rows.concat()));
        let y = |row: usize| 10.0 * row as f32;
        for &(row, span, end) in cells {
            let cell = extent(&harness, &format!("#span{row}-{span}"));
            assert_eq!(cell, (y(row), y(end)), "rowspan={span} in row {row}");
            let next = extent(&harness, &format!("#next{row}"));
            assert_eq!(next, (y(row + 1), y(row + 2)), "after row {row}");
        }
        assert_eq!(extent(&harness, "table"), (0.0, y(70_000)));
    };
    check(&[
        (9_999, "2", 10_001),
        (32_766, "3", 32_769),
        (65_534, "4", 65_538),
        (69_998, "9", 70_000),
    ]);
    // HTML: a span is at most 65,534 rows, or all that are left
    check(&[
        (0, "0", 70_000),
        (5, "20000", 20_005),
        (5, "100000", 65_539),
    ]);
}

#[test]
fn a_tall_spanning_cell_makes_its_rows_taller() {
    let harness = load(&format!(
        "<table>{}<tr><td><td rowspan=2 style='height:100px'><tr id=x><td></table>",
        ROW.repeat(39_998)
    ));
    assert_eq!(extent(&harness, "table"), (0.0, 399_980.0 + 100.0));
    assert_eq!(extent(&harness, "#x td"), (399_980.0 + 50.0, 400_080.0));
}

#[test]
fn the_last_rows_are_painted_and_hit() {
    const LIME: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255; 3];
    for (borders, gap) in [
        ("separate;border-spacing:2px", WHITE),
        ("collapse;--border:2px solid blue", BLUE),
    ] {
        let mut harness = load(&format!(
            "<style>#last {{ background: lime }} td {{ border: var(--border) }}</style>
             <table style='border-collapse:{borders}'>{}</table><div style='height:600px'>",
            rows(40_000, "<td>")
        ));
        let last = 2.0 + 12.0 * 39_999.0;
        assert_eq!(extent(&harness, "#last td").0, last, "{borders}");
        scroll_to(&mut harness, last - 102.0);
        // The row before it, the gap, the row, and the edge of the table
        let colors = pixels(&mut harness, [(7, 95), (7, 101), (7, 107), (7, 113)]);
        assert_eq!(colors, [WHITE, gap, LIME, gap], "{borders}");
        let hit = harness.hit_node(7.0, 107.0);
        assert_eq!(hit, harness.node("#last td"), "{borders}");
    }
}

#[test]
fn rows_are_added_to_a_long_table() {
    fn append(harness: &mut Harness, parent: NodeId, name: &str) -> NodeId {
        let name = QualName::new(None, ns!(html), name.into());
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        let node = mutator.create_element(name, Vec::new());
        mutator.append_children(parent, &[node]);
        node
    }

    for count in [9_999, 65_535] {
        let table = |count| load(&format!("<table><tbody>{}</table>", ROW.repeat(count)));
        let mut changed = table(count);
        for count in count + 1..count + 3 {
            let body = changed.node("tbody");
            let row = append(&mut changed, body, "tr");
            append(&mut changed, row, "td");
            changed.pump();
            let fresh = table(count);
            for selector in ["table", "tr:last-child td", "#after"] {
                let rects = [&changed, &fresh].map(|harness| extent(harness, selector));
                assert_eq!(rects[0], rects[1], "{selector} with {count} rows");
            }
            assert_eq!(extent(&changed, "#after").0, 10.0 * count as f32);
        }
    }
}

#[test]
fn the_rows_of_an_ordinary_grid_stay_limited() {
    // https://www.w3.org/TR/css-grid-1/#overlarge-grids
    let harness = load(
        "<div style='display:grid;grid-auto-rows:1px;grid-template-rows:repeat(20000, 1px)'>
         <div style='grid-row:1000000'></div></div>",
    );
    assert_eq!(extent(&harness, "#after").0, 10_000.0);
}

#[test]
fn spans_are_parsed_as_html_numbers() {
    for (value, rowspan, colspan) in [
        ("2x", 2, 2),
        ("+3", 3, 3),
        (" 2", 2, 2),
        ("-2", 1, 1),
        ("", 1, 1),
        ("0", 5, 1),
        ("99999999999", 5, 4),
    ] {
        let harness = load(&format!(
            "<table><tr><td id=r rowspan='{value}'><td>{}</table>
             <table><tr><td id=c colspan='{value}'><tr>{}</table>",
            ROW.repeat(4),
            "<td>".repeat(4)
        ));
        let rows = harness.layout_rect("#r").height;
        assert_eq!(rows, 10.0 * rowspan as f32, "rowspan='{value}'");
        let columns = harness.layout_rect("#c").width;
        assert_eq!(columns, 10.0 * colspan as f32, "colspan='{value}'");
    }
}
