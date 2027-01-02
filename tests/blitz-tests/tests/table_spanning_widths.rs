//! Widths of auto-layout tables, compared with the sizes browsers give them.

use blitz_test_harness::Harness;

fn widths<const N: usize>(html: &str, ids: [&str; N]) -> [f32; N] {
    let harness = Harness::from_html(&format!(
        r#"<!DOCTYPE html><body style="margin:0;font:16px sans-serif">{html}</body>"#
    ));
    ids.map(|id| harness.layout_rect(id).width)
}

const IMG: &str = "data:image/gif;base64,R0lGODlhAQABAAAAACw=";

#[test]
fn spanning_cell_width_is_spread_over_its_columns() {
    let html = r#"<table id="table" cellpadding="0" cellspacing="0">
        <tr><td id="span" colspan="2" width="200">Register now</td></tr>
        <tr><td id="a" width="100">a</td><td id="b" width="100">b</td></tr>
    </table>"#;
    assert_eq!(
        widths(html, ["#table", "#span", "#a", "#b"]),
        [200.0, 200.0, 100.0, 100.0]
    );
}

#[test]
fn table_grows_to_fit_content_wider_than_its_width() {
    let html = format!(
        r#"<table id="outer" width="300" cellpadding="0" cellspacing="0">
            <tr><td id="cell"><img id="img" width="500" height="20" style="display:block" src="{IMG}"></td></tr>
        </table>"#
    );
    assert_eq!(widths(&html, ["#outer", "#cell", "#img"]), [500.0; 3]);
}

#[test]
fn shrink_to_fit_block_makes_room_for_a_table_wider_than_its_width() {
    for style in ["float:left", "width:min-content", "width:max-content"] {
        let html = format!(
            r#"<div id="outer" style="{style}">
                <table id="table" style="width:30px;margin:0 10px" cellpadding="0" cellspacing="0">
                    <tr><td><div style="width:60px;height:10px"></div></td></tr>
                </table>
            </div>"#
        );
        assert_eq!(widths(&html, ["#outer", "#table"]), [80.0, 60.0]);
    }
}

#[test]
fn shrink_to_fit_block_leaves_out_the_percentage_margins_of_a_table() {
    for style in ["float:left", "width:min-content", "width:max-content"] {
        let html = format!(
            r#"<div style="width:400px"><div id="outer" style="{style}">
                <table id="table" style="width:30px;margin-left:10%" cellpadding="0" cellspacing="0">
                    <tr><td><div style="width:60px;height:10px"></div></td></tr>
                </table>
            </div></div>"#
        );
        assert_eq!(widths(&html, ["#outer", "#table"]), [60.0, 60.0]);
    }
}

#[test]
fn column_that_no_cell_starts_in_takes_no_width() {
    let html = r#"<table id="table" style="width:600px" cellpadding="0" cellspacing="0">
        <tr><td colspan="2">Heading text</td></tr>
        <tr><td><div id="red" style="height:40px"></div></td></tr>
        <tr><td colspan="2">More text</td></tr>
    </table>"#;
    assert_eq!(widths(html, ["#table", "#red"]), [600.0, 600.0]);
}

#[test]
fn declared_cell_widths_shrink_to_fit_the_container() {
    let html = r#"<div style="width:300px"><table id="table" cellpadding="0" cellspacing="0">
        <tr><td id="a" width="400">a</td><td id="b" width="400">b</td></tr>
    </table></div>"#;
    assert_eq!(widths(html, ["#table", "#a", "#b"]), [300.0, 150.0, 150.0]);
}

#[test]
fn spanning_cell_widens_columns_without_a_width_first() {
    let html = r#"<table id="table" cellpadding="0" cellspacing="0">
        <tr><td colspan="2" width="300">wide</td></tr>
        <tr><td id="a" width="100">a</td><td id="b">b</td></tr>
    </table>"#;
    assert_eq!(widths(html, ["#table", "#a", "#b"]), [300.0, 100.0, 200.0]);
    let html = html.replace("<td id=\"b\">", "<td id=\"b\" width=\"50\">");
    assert_eq!(widths(&html, ["#table", "#a", "#b"]), [300.0, 200.0, 100.0]);
}

#[test]
fn merged_columns_keep_later_cells_in_place() {
    // No cell starts in the second and the fourth column.
    let html = r#"<table id="table" style="width:400px" cellpadding="0" cellspacing="0">
        <tr><td id="a" colspan="2" width="100">a</td><td id="b" colspan="3" rowspan="2">b</td></tr>
        <tr><td id="c" colspan="2">c</td></tr>
        <tr><td colspan="2">d</td><td colspan="2" id="e">e</td><td id="f" width="50">f</td></tr>
    </table>"#;
    assert_eq!(
        widths(html, ["#table", "#a", "#b", "#c", "#e", "#f"]),
        [400.0, 100.0, 300.0, 100.0, 250.0, 50.0]
    );
}

#[test]
fn huge_spans_are_capped() {
    let cells = r#"<td colspan="65535">a</td>"#.repeat(70);
    let html = format!(
        r#"<table id="table" style="width:600px"><tr>{cells}</tr><tr><td colspan="0" rowspan="65535">b</td></tr></table>"#
    );
    let [width] = widths(&html, ["#table"]);
    assert!((600.0..2000.0).contains(&width), "{width}");
    // A cell past the last column that the grid can have is not placed before the others.
    let cells = "<td colspan=1000>".repeat(40);
    let harness = Harness::from_html(&format!(
        "<table style='table-layout:fixed;width:600px'><tr>{cells}<td id=last></table>"
    ));
    assert!(harness.layout_rect("#last").x > 500.0);
}

#[test]
fn columns_share_the_width_that_the_limits_of_the_table_leave() {
    for caption in ["", "<caption>c</caption>"] {
        for (style, wanted) in [
            ("width:400px;max-width:200px", 200.0),
            ("width:100px;min-width:300px", 300.0),
            ("max-width:200px", 200.0),
            ("min-width:700px", 700.0),
            (
                "width:400px;max-width:200px;box-sizing:border-box;border:5px solid",
                200.0,
            ),
        ] {
            let html = format!(
                r#"<table id="table" style="border-spacing:0;{style}">{caption}<tr>
                    <td id="a">some words that can wrap onto several lines</td><td id="b">B</td>
                </tr></table>"#
            );
            let [table, a, b] = widths(&html, ["#table", "#a", "#b"]);
            let border = if style.contains("border:") { 10.0 } else { 0.0 };
            assert_eq!(table, wanted, "{style} {caption}");
            assert!(
                (a + b + border - wanted).abs() < 1.0,
                "{style} {caption}: {a} + {b}"
            );
        }
    }
}

/// The heights of `ids` in a table without spacing or padding.
fn heights<const N: usize>(table: &str, ids: [&str; N]) -> [f32; N] {
    let harness = Harness::from_html(&format!(
        "<!DOCTYPE html><style>td {{ padding: 0 }}</style>{table}"
    ));
    ids.map(|id| harness.layout_rect(id).height)
}

#[test]
fn rowspans_end_with_their_row_group() {
    // css-tables/zero-rowspan-001 and -002; HTML's algorithm for ending a row group
    let page = |span: &str, group: &str| {
        format!(
            "<table id=t cellpadding=0 style='border-spacing:0 5px'><{group}>\
             <tr><td id=a rowspan={span}><td height=10><tr><td id=b width=10 height=10></{group}>\
             <tbody><tr><td id=c width=40 height=10><td height=10></table>"
        )
    };
    // Rows without a row group are one as well.
    for group in ["thead", "tbody", "tbody style='display:contents'"] {
        for span in ["0", "2", "9", "65535"] {
            let html = page(span, group);
            // Two rows and the spacing between them; three rows and four spacings
            assert_eq!(heights(&html, ["#a", "#t"]), [25., 50.], "{span} {group}");
            // The column of `a` is free again in the next group.
            assert_eq!(widths(&html, ["#a", "#c"]), [40.; 2], "{span} {group}");
        }
        assert_eq!(heights(&page("1", group), ["#a", "#t"]), [10., 50.]);
    }
    let table = |rows: &str| {
        let html = format!("<table id=t style='border-spacing:0 5px'>{rows}</table>");
        heights(&html, ["#a", "#t"])
    };
    let first = "<tr><td id=a rowspan=9><td height=10>";
    let rows = "<tbody style='display:contents'><tr><td height=10>";
    // The rows on both sides of the edge of a `display: contents` box are in the same group,
    // here the last of the table.
    assert_eq!(
        table(&format!("<tbody style='display:contents'>{first}{rows}")),
        [25., 35.]
    );
    // The rows after a row group are not in it.
    assert_eq!(table(&format!("<tbody>{first}{rows}")), [10., 35.]);
}

#[test]
fn a_cell_that_spans_only_its_own_row_fixes_its_height() {
    // The row with the 10px cell gets none of the spare height, also if the cell would span
    // more rows than its row group has.
    for span in [1, 2, 0] {
        let html = format!(
            "<table height=100 style='border-spacing:0'><tr><td id=a rowspan={span} height=10>\
             <tbody><tr><td id=b></table>"
        );
        assert_eq!(heights(&html, ["#a", "#b"]), [10., 90.], "{span}");
    }
    // A cell of two rows fixes neither.
    let html = "<table height=100 style='border-spacing:0'><tr><td id=a rowspan=2 height=10>\
                <td id=b><tr><td id=c></table>";
    assert_eq!(heights(html, ["#a", "#b", "#c"]), [100., 50., 50.]);
}

/// The horizontal position and the width of each cell of `rows`, which are lists of cells written
/// as `width` or `width:attributes`.
#[track_caller]
fn assert_cells(groups: &[&[&[&str]]], expected: &[[f32; 2]]) {
    let mut count = 0;
    let mut html = String::new();
    for rows in groups {
        html += "<tbody>";
        for row in *rows {
            html += "<tr>";
            for cell in *row {
                let (width, attributes) = cell.split_once(':').unwrap_or((cell, ""));
                html += &format!(
                    "<td id=c{count} {attributes}><div style='width:{width}px;height:9px'></div>"
                );
                count += 1;
            }
        }
    }
    let harness = Harness::from_html(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} td {{ padding: 0 }}</style>\
         <table style='border-spacing:0'>{html}</table>"
    ));
    let cells: Vec<[f32; 2]> = (0..count)
        .map(|index| harness.layout_rect(&format!("#c{index}")))
        .map(|rect| [rect.x, rect.width])
        .collect();
    assert_eq!(cells, expected, "{html}");
}

#[test]
fn cells_below_a_rowspan_are_in_the_next_free_column() {
    // https://html.spec.whatwg.org/multipage/tables.html#forming-a-table, steps 9 to 15
    for span in ["20:rowspan=2", "20:rowspan=0", "20:rowspan=9"] {
        assert_cells(
            &[&[&[span, "20"], &["100"]]],
            &[[0., 20.], [20., 100.], [20., 100.]],
        );
    }
    // Only the rows that the cell spans are taken.
    assert_cells(
        &[&[&["20:rowspan=2", "20"], &["100"], &["40", "30"]]],
        &[[0., 40.], [40., 100.], [40., 100.], [0., 40.], [40., 100.]],
    );
    let rows: &[&[&str]] = &[&["20:rowspan=3", "20"], &["100"], &["90"], &["40"]];
    let columns = [[0., 40.], [40., 100.], [40., 100.], [40., 100.], [0., 40.]];
    assert_cells(&[rows], &columns);
    // A row without cells is a row as well.
    let rows: &[&[&str]] = &[&["20:rowspan=3", "20"], &[], &["90"], &["40"]];
    assert_cells(&[rows], &[[0., 40.], [40., 90.], [40., 90.], [0., 40.]]);
    // The span ends with the row group.
    assert_cells(
        &[&[&["20:rowspan=3", "20"], &["100"]], &[&["40"]]],
        &[[0., 40.], [40., 100.], [40., 100.], [0., 40.]],
    );
    // Several spans in a row
    assert_cells(
        &[&[
            &["10:rowspan=2", "10", "10:rowspan=3", "10"],
            &["50", "70"],
            &["30", "20", "80"],
        ]],
        &[
            [0., 30.],
            [30., 50.],
            [80., 10.],
            [90., 80.],
            [30., 50.],
            [90., 80.],
            [0., 30.],
            [30., 50.],
            [90., 80.],
        ],
    );
    // A cell that spans both ways takes all of its columns.
    assert_cells(
        &[&[
            &["20:rowspan=2 colspan=2", "10"],
            &["60"],
            &["15", "25", "35"],
        ]],
        &[
            [0., 40.],
            [40., 60.],
            [40., 60.],
            [0., 15.],
            [15., 25.],
            [40., 60.],
        ],
    );
}

#[test]
fn a_colspan_can_reach_into_a_rowspan() {
    // Only the first column of a cell has to be free. The cells overlap (HTML, "forming a
    // table", steps 11 to 14), and the longer span goes on below.
    assert_cells(
        &[&[
            &["20", "30:rowspan=3", "10"],
            &["40:colspan=2", "15"],
            &["20", "25"],
        ]],
        &[
            [0., 20.],
            [20., 30.],
            [50., 25.],
            [0., 50.],
            [50., 25.],
            [0., 20.],
            [50., 25.],
        ],
    );
}

/// In a narrow container the columns take their min-content widths. Those that a spanning cell adds
/// to them follow the rules for a wide table: columns keep to their own width first. The numbers
/// are Chrome's.
#[test]
fn unbreakable_spanning_cell_respects_the_widths_of_its_columns() {
    let content = |min, rest| {
        format!(
            r#"<div style="float:left;width:{min}px;height:5px"></div><div style="float:left;width:{rest}px;height:5px"></div>"#
        )
    };
    for (width, span, expected) in [
        ("65px", 80, [40.0, 40.0]),
        ("65px", 120, [65.0, 55.0]),
        ("65px", 300, [65.0, 235.0]),
        ("20%", 90, [20.0, 70.0]),
        ("20%", 150, [30.0, 120.0]),
        ("auto", 100, [36.0, 64.0]),
    ] {
        let (a, b) = (content(20, 20), content(40, 30));
        let html = format!(
            r#"<div style="width:10px"><table cellpadding="0" cellspacing="0">
            <tr><td id="a" style="width:{width}">{a}</td><td id="b">{b}</td></tr>
            <tr><td colspan="2"><div style="width:{span}px;height:5px"></div></td></tr></table></div>"#
        );
        assert_eq!(widths(&html, ["#a", "#b"]), expected, "{width}, {span}");
    }
}
