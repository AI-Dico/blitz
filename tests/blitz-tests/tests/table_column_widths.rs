//! Column widths of auto-layout tables, as Chromium gives them (CSS Tables 3
//! width distribution).
//!
//! Cells hold inline-block boxes of fixed sizes, with `font-size: 0` so that
//! the spaces between them take no width, so the results do not depend on
//! fonts.

use blitz_test_harness::Harness;

/// The border-box widths of the cells with the given ids.
fn widths(table: &str, cells: &[&str]) -> Vec<f32> {
    let harness = Harness::from_html(&format!(
        "<html><head><style>body {{ margin: 0 }} table {{ border-spacing: 0 }} \
         td {{ padding: 0; font-size: 0 }}</style></head><body>{table}</body></html>"
    ));
    cells
        .iter()
        .map(|id| harness.layout_rect(&format!("#{id}")).width)
        .collect()
}

/// `count` inline-block boxes `width` px wide.
fn boxes(count: usize, width: u32) -> String {
    format!("<div style='display:inline-block;width:{width}px;height:10px'></div> ").repeat(count)
}

#[track_caller]
fn assert_close(actual: &[f32], expected: &[f32]) {
    let close = actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(a, e)| (a - e).abs() < 0.5);
    assert!(close, "widths {actual:?}, expected {expected:?}");
}

#[test]
fn columns_grow_from_min_to_max_content_by_the_same_fraction() {
    // Min/max-content widths 50/100 and 40/400 in a 300px table: the 210px
    // above the min-content widths go 50 : 360, as in Chromium (75.6 and
    // 224.4). Sharing space equally, as grid tracks do, gave 100 and 200.
    let widths = widths(
        &format!(
            "<table width=300><tr><td id=a>{}</td><td id=b>{}</td></tr></table>",
            boxes(2, 50),
            boxes(10, 40)
        ),
        &["a", "b"],
    );
    assert_close(&widths, &[75.6, 224.4]);
}

#[test]
fn spare_width_goes_to_columns_in_proportion_to_their_content() {
    // A 400px table whose content is narrower: each column grows in
    // proportion to its max-content width (here 1 : 3).
    let widths = widths(
        &format!(
            "<table width=400><tr><td id=a>{}</td><td id=b>{}</td></tr></table>",
            boxes(1, 30),
            boxes(1, 90)
        ),
        &["a", "b"],
    );
    assert_close(&widths, &[100.0, 300.0]);
}

#[test]
fn percentage_widths_on_cells_are_honoured() {
    let widths = widths(
        &format!(
            "<table width=400><tr><td id=a width='25%'>{}</td><td id=b>{}</td>\
             <td id=c width='10%'>{}</td></tr></table>",
            boxes(1, 10),
            boxes(20, 40),
            boxes(1, 10)
        ),
        &["a", "b", "c"],
    );
    assert_close(&widths, &[100.0, 260.0, 40.0]);
}

#[test]
fn auto_width_table_is_as_wide_as_its_content() {
    let widths = widths(
        &format!(
            "<table><tr><td id=a>{}</td><td id=b>{}</td></tr></table>",
            boxes(1, 30),
            boxes(1, 90)
        ),
        &["a", "b"],
    );
    assert_close(&widths, &[30.0, 90.0]);
}

#[test]
fn table_narrower_than_its_content_is_widened() {
    // `width=100` with a 150px box: the table is as wide as its columns'
    // min-content widths, and the box does not overflow its cell.
    let widths = widths(
        &format!(
            "<table width=100><tr><td id=a>{}</td><td id=b>{}</td></tr></table>",
            boxes(1, 150),
            boxes(1, 20)
        ),
        &["a", "b"],
    );
    assert_close(&widths, &[150.0, 20.0]);
}

#[test]
fn fixed_width_cells_of_a_nested_table_shrink_to_fit_their_column() {
    // A cell's `width` sets its column's width but not its min-content
    // width, so the nested table shrinks to the 40% column.
    let widths = widths(
        "<table width=400><tr><td id=a width='40%'>\
         <table><tr><td style='width:300px'></td></tr></table></td>\
         <td id=b width='60%'></td></tr></table>",
        &["a", "b"],
    );
    assert_close(&widths, &[160.0, 240.0]);
}

#[test]
fn percentage_columns_widen_an_auto_width_table() {
    // A table without a width is wide enough for each percentage column to
    // hold its max-content width at its share (as in Chromium): 30px at 60%
    // and 40px at 40% want 50px and 100px, so the table is 100px wide.
    // Before, it was the content's 70px.
    let widths = widths(
        &format!(
            "<table><tr><td id=a width='60%'>{}</td><td id=b width='40%'>{}</td></tr></table>",
            boxes(1, 30),
            boxes(1, 40)
        ),
        &["a", "b"],
    );
    assert_close(&widths, &[60.0, 40.0]);
}

#[test]
fn percentages_past_100_are_cut_before_widening_the_table() {
    // 60% + 60%: the second column gets the 40% left, so 40px wants 100px.
    let widths = widths(
        &format!(
            "<table><tr><td id=a width='60%'>{}</td><td id=b width='60%'>{}</td></tr></table>",
            boxes(1, 30),
            boxes(1, 40)
        ),
        &["a", "b"],
    );
    assert_close(&widths, &[60.0, 40.0]);
}

#[test]
fn other_columns_widen_the_table_into_the_percentage_left() {
    // 50% + auto: the auto column's 40px fills the 50% left, so 80px.
    let widths = widths(
        &format!(
            "<table><tr><td id=a width='50%'>{}</td><td id=b>{}</td></tr></table>",
            boxes(1, 20),
            boxes(1, 40)
        ),
        &["a", "b"],
    );
    assert_close(&widths, &[40.0, 40.0]);
}

#[test]
fn a_table_as_wide_as_its_content_does_not_fill_its_container() {
    // `min-content` and `max-content` do not depend on the 300px offered. The first
    // table is the reference of css/css-flexbox/table-as-item-percent-width-cell-001.html;
    // in the last ones each column holds its max-content width (60px) at its share.
    let table = |width: &str, share: u32, count: usize| {
        let cell = |id: &str| {
            format!(
                "<td id={id} style='width:{share}%'>{}</td>",
                boxes(count, 30)
            )
        };
        format!(
            "<div style='width:300px'><table style='width:{width}'><tr>{}{}</tr></table></div>",
            cell("a"),
            cell("b")
        )
    };
    assert_close(
        &widths(&table("min-content", 100, 1), &["a", "b"]),
        &[30.0, 30.0],
    );
    assert_close(
        &widths(&table("min-content", 25, 2), &["a", "b"]),
        &[30.0, 30.0],
    );
    assert_close(
        &widths(&table("max-content", 25, 2), &["a", "b"]),
        &[120.0, 120.0],
    );
    // 60 / 0.15 in total: wider than the container.
    assert_close(
        &widths(&table("max-content", 15, 2), &["a", "b"]),
        &[200.0, 200.0],
    );
    // `fit-content` is what `auto` is.
    assert_close(
        &widths(&table("fit-content", 15, 2), &["a", "b"]),
        &[150.0, 150.0],
    );
}

#[test]
fn a_flex_container_measures_a_table_past_its_width_keyword() {
    // Min- and max-content widths 30 and 60. A flex container asks for the content's size
    // for a `flex-basis` of its own and for the automatic minimum size.
    let table = |container: u32, style: &str| {
        format!(
            "<div style='display:flex;width:{container}px'><table style='{style}'>\
             <tr><td id=a>{}</td></tr></table></div>",
            boxes(2, 30)
        )
    };
    let basis = "width:min-content;flex:0 0 max-content;min-width:0";
    assert_close(&widths(&table(300, basis), &["a"]), &[60.0]);
    let basis = "width:max-content;flex:0 0 min-content";
    assert_close(&widths(&table(300, basis), &["a"]), &[30.0]);
    assert_close(
        &widths(&table(40, "width:max-content;flex:0 1 auto"), &["a"]),
        &[40.0],
    );
    assert_close(
        &widths(&table(20, "width:max-content;flex:0 1 auto"), &["a"]),
        &[30.0],
    );
    assert_close(&widths(&table(300, "width:min-content"), &["a"]), &[30.0]);
    assert_close(&widths(&table(300, "width:max-content"), &["a"]), &[60.0]);
}

#[test]
fn a_caption_widens_a_table_as_wide_as_its_content() {
    for width in ["auto", "min-content", "max-content", "fit-content"] {
        let table = format!(
            "<table id=t style='width:{width}'><caption style='font-size:0'>{}</caption>\
             <tr><td>{}</td></tr></table>",
            boxes(1, 90),
            boxes(1, 30)
        );
        assert_close(&widths(&table, &["t"]), &[90.0]);
    }
}

/// The widths of the cells of a fixed-layout table with cells of the widths `css`, which have
/// more content than fits.
fn fixed<const N: usize>(table: &str, css: [&str; N]) -> Vec<f32> {
    let ids = &["a", "b", "c"][..N];
    let cell =
        |(id, css): (&&str, &&str)| format!("<td id={id} style='{css}'>{}</td>", boxes(1, 500));
    let cells: String = ids.iter().zip(&css).map(cell).collect();
    let table = format!("<table style='table-layout:fixed;{table}'><tr>{cells}</tr></table>");
    widths(&table, ids)
}

#[test]
fn fixed_columns_share_the_width_that_no_column_asks_for() {
    // css-tables/fixed-layout-excess-width-distribution-001
    let columns = ["width:20px", "width:10px", "width:10%"];
    assert_close(&fixed("width:300px", columns), &[180., 90., 30.]);
    let columns = ["width:20px", "width:10px", "width:30px"];
    for table in [
        "width:300px",
        "width:100%;max-width:300px",
        "width:60px;min-width:300px",
        "width:320px;border-spacing:5px",
    ] {
        assert_close(&fixed(table, columns), &[100., 50., 150.]);
    }
    // Without other columns, those with percentages share it.
    assert_close(
        &fixed("width:300px", ["width:10%", "width:20%"]),
        &[100., 200.],
    );
    // A column without a width takes all of it.
    let columns = ["width:20px", "width:10%", ""];
    assert_close(&fixed("width:300px", columns), &[20., 30., 250.]);
    // `<col>` elements count as well.
    let cols = "<table style='table-layout:fixed;width:300px'><col width=20><col width=40>\
                <tr><td id=a></td><td id=b></td></tr></table>";
    assert_close(&widths(cols, &["a", "b"]), &[100., 200.]);
}

#[test]
fn a_fixed_table_is_as_wide_as_its_columns() {
    // CSS 2.1 17.5.2.1: the greater of its width and the sum of its columns
    let columns = ["width:100px", "width:50px"];
    for table in ["width:90px", "width:300px;max-width:90px"] {
        assert_close(&fixed(table, columns), &[100., 50.]);
        let page = format!(
            "<div id=around style='float:left'><table id=t style='table-layout:fixed;{table}'>\
             <tr><td style='width:100px'></td><td style='width:50px'></td></tr></table></div>"
        );
        assert_close(&widths(&page, &["t"]), &[150.]);
    }
    // A table that is as wide as its content or a part of a box that is as wide as the table is
    // measured in the same way.
    for page in [
        "<table id=t style='table-layout:fixed;width:min-content'>",
        "<div style='float:left'><table id=t style='table-layout:fixed;width:100%'>",
    ] {
        let page = format!(
            "{page}<tr><td style='width:100px'></td><td style='width:50px'></td></tr></table>"
        );
        assert_close(&widths(&page, &["t"]), &[150.]);
    }
}

#[test]
fn fixed_columns_with_percentages() {
    // css-tables/tentative/table-width-redistribution-fixed and -fixed-padding, the widths of
    // the tables without their spacing. The padding of a cell comes on top of its percentage.
    for (width, padding, css, expected) in [
        (100, 0, ["50%", "30%", "20%"], [50., 30., 20.]),
        (100, 0, ["25%", "15%", "10%"], [50., 30., 20.]),
        (100, 0, ["200%", "300%", "500%"], [20., 30., 50.]),
        // Fixed widths come first, percentages take the rest.
        (100, 0, ["20%", "60%", "60px"], [10., 30., 60.]),
        (136, 6, ["50%", "30%", "20%"], [63., 42., 31.]),
        (136, 6, ["25%", "15%", "10%"], [60., 43., 33.]),
        (130, 6, ["20%", "60%", "60px"], [17.2, 40.8, 72.]),
        // A width of 0 does not grow if there are other columns.
        (100, 0, ["0", "20%", "30%"], [0., 40., 60.]),
        (100, 0, ["0", "20px", "30px"], [0., 40., 60.]),
        (90, 0, ["0", "0", "0"], [30.; 3]),
    ] {
        let cells = css.map(|width| format!("width:{width};padding:{padding}px"));
        let cells = [&*cells[0], &*cells[1], &*cells[2]];
        assert_close(&fixed(&format!("width:{width}px"), cells), &expected);
    }
}

#[test]
fn a_first_row_cell_of_a_fixed_table_gives_its_width_to_all_of_its_columns() {
    // CSS 2.1 17.5.2.1; css-tables/tentative/table-width-redistribution-fixed and
    // -fixed-padding, "Colspan header cells"
    let cells = |padding: u32, first: &[&str]| {
        let ids = ["a", "b", "c", "d", "e"];
        let row = ids.map(|id| format!("<td id={id} style='padding:0'></td>"));
        let first = first.iter().map(|cell| {
            let (span, css) = cell.split_once(' ').unwrap_or((cell, ""));
            format!("<td colspan={span} style='padding:{padding}px;{css}'></td>")
        });
        let first: String = first.collect();
        format!("<tr>{first}</tr><tr>{}</tr>", row.concat())
    };
    let columns = |table: &str, rows: &str| {
        let table = format!("<table style='table-layout:fixed;{table}'>{rows}</table>");
        widths(&table, &["a", "b", "c", "d"])
    };
    let spaced = |width: u32| format!("border-spacing:8px;width:{width}px");

    for (table, padding, first, expected) in [
        (
            "width:600px",
            0,
            &["2 width:100px", "2 width:200px", "1 width:0"][..],
            [100., 100., 200., 200.],
        ),
        // The spacing between the columns is a part of the width, and the padding comes on top.
        (
            &spaced(648),
            0,
            &["2 width:108px", "2 width:208px", "1 width:0"],
            [100., 100., 200., 200.],
        ),
        (
            &spaced(348),
            6,
            &["2 width:96px", "2 width:196px", "1 width:0"],
            [50., 50., 100., 100.],
        ),
        // A width that has no room for more than the spacing
        (
            &spaced(148),
            0,
            &["2 width:4px", "2 width:108px", "1 width:0"],
            [0., 0., 50., 50.],
        ),
        // The padding does not come on top of a percentage that is divided.
        (
            &spaced(448),
            0,
            &["2 width:40%", "2 width:20%", "1 width:40%"],
            [80., 80., 40., 40.],
        ),
        (
            &spaced(448),
            6,
            &[
                "2 width:40%",
                "2 width:20%",
                "1 width:40%;box-sizing:border-box",
            ],
            [80., 80., 40., 40.],
        ),
        // Cells after the spanning ones, and spans without a width of their own
        (
            "width:300px",
            0,
            &["3 width:90px", "1 width:60px", "1 width:150px"],
            [30., 30., 30., 60.],
        ),
        (
            "width:300px",
            0,
            &["2", "1 width:60px", "2 width:120px"],
            [60., 60., 60., 60.],
        ),
        (
            "width:500px",
            0,
            &["2 width:calc(10px + 10%)", "3"],
            [100.; 4],
        ),
    ] {
        let mut actual = columns(table, &cells(padding, first));
        actual.truncate(4);
        assert_close(&actual, &expected);
    }
    // A column with a calc() width is left to the grid, and the rest is as before.
    let rows = cells(0, &["2 width:4px", "1 width:calc(10px + 10%)", "2"]);
    assert_close(&columns(&spaced(156), &rows), &[0., 0., 24., 42.]);
    // Only the first row counts.
    let rows = "<tr><td id=a><td id=b><tr><td style='width:10px'><td>";
    let table = format!("<table style='table-layout:fixed;width:300px'>{rows}</table>");
    assert_close(&widths(&table, &["a", "b"]), &[150.; 2]);
    // The widths of `<col>` elements win.
    let rows = format!("<col width=50>{}", cells(0, &["2 width:200px", "3"]));
    assert_close(&columns("width:450px", &rows), &[50., 100., 100., 100.]);
    // Collapsed borders are between the columns like spacing.
    let rows = cells(0, &["2 width:104px", "2 width:204px", "1 width:10px"]);
    let rows = rows.replace("padding:0px", "border:4px solid;padding:0px");
    let table = "border-collapse:collapse;width:334px";
    assert_close(&columns(table, &rows), &[50., 50., 100., 100.]);
}

#[test]
fn a_cell_without_a_width_keeps_the_minimum_of_its_column() {
    let table = "<table><col style='min-width:80px'><tr><td id=a><td id=b></table>";
    assert_close(&widths(table, &["a", "b"]), &[80., 0.]);
}

#[test]
fn a_fixed_table_with_a_column_without_a_width_is_as_wide_as_the_others() {
    // CSS 2.1 17.5.2.1; css-tables/tentative/table-width-redistribution-fixed
    for (table, columns, expected) in [
        ("width:100px", ["width:150px", ""], [150., 0.]),
        // Percentages above 100% are scaled down, and fixed widths come before them.
        ("width:100px", ["width:150%", ""], [100., 0.]),
        ("width:100px", ["width:50%", ""], [50., 50.]),
        ("width:100px", ["", "width:50%;padding:0 6px"], [38., 62.]),
        (
            "width:300px;max-width:90px",
            ["width:100px", ""],
            [100., 0.],
        ),
        (
            "width:60px;min-width:300px",
            ["width:100px", ""],
            [100., 200.],
        ),
        ("width:300px", ["", ""], [150., 150.]),
    ] {
        assert_close(&fixed(table, columns), &expected);
    }
    for (width, columns, expected) in [
        (100, ["width:60%", "width:60px", ""], [40., 60., 0.]),
        (100, ["width:50%", "width:30px", ""], [50., 30., 20.]),
        (100, ["width:150%", "width:50%", ""], [75., 25., 0.]),
        // A width of 0 is a width as well.
        (100, ["width:0", "", ""], [0., 50., 50.]),
    ] {
        assert_close(&fixed(&format!("width:{width}px"), columns), &expected);
    }
    // "Colspan distribution": the cells of the first row alone give the columns their widths.
    let rows = "<tr><td id=a><td id=b style='width:50px'>\
                <tr><td id=c colspan=2 style='width:200px'><div style='width:200px'></div>";
    let table = "<table id=t style='table-layout:fixed;width:1px;border-spacing:8px'>";
    let actual = widths(&format!("{table}{rows}</table>"), &["a", "b", "c", "t"]);
    assert_close(&actual, &[0., 50., 58., 74.]);
    // A column that the first row does not reach has no width.
    let rows = "<tr><td style='width:150px'><tr><td id=a><td id=b>";
    let table = format!("<table id=t style='table-layout:fixed;width:100px'>{rows}</table>");
    assert_close(&widths(&table, &["t", "a", "b"]), &[150., 150., 0.]);
    // The table's box makes room, also in a box that is as wide as the table.
    for page in [
        "<table id=t style='table-layout:fixed;width:100px'>",
        "<div style='float:left' id=around><table id=t style='table-layout:fixed;width:100px'>",
    ] {
        let page = format!("{page}<tr><td style='width:150px'></td><td></td></tr></table>");
        assert_close(&widths(&page, &["t"]), &[150.]);
    }
}

#[test]
fn content_counts_for_a_fixed_table_without_a_definite_width() {
    // There is no width to share, so that a column without one is as wide as its content.
    let page = |width: &str| {
        format!(
            "<div style='float:left'><table id=t style='table-layout:fixed;width:{width}'>\
             <tr><td id=a style='width:100px'></td><td id=b>{}</td></tr></table></div>",
            boxes(1, 40)
        )
    };
    for width in ["100%", "max-content"] {
        assert_close(&widths(&page(width), &["t", "a", "b"]), &[140., 100., 40.]);
    }
    // Percentages are not content: the table is as wide as makes the other column its share.
    let columns = ["width:50%", "width:100px"];
    assert_close(&fixed("width:max-content", columns), &[100., 100.]);
}
