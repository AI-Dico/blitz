//! The size of the table box itself, compared with the sizes browsers give it.

use blitz_test_harness::Harness;

/// The width and height of `#t`, and where the block after it starts.
fn table(css: &str, inside: &str) -> [f32; 3] {
    let harness = Harness::from_html(&format!(
        "<!DOCTYPE html><style>td {{ padding: 0 }}</style><body style='margin:0'>\
         <table id=t style='border-spacing:0;{css}'>{inside}</table><div id=after></div>"
    ));
    let rect = harness.layout_rect("#t");
    [rect.width, rect.height, harness.layout_rect("#after").y]
}

#[test]
fn a_table_with_collapsed_borders_has_no_padding() {
    // CSS2/tables/collapsing-border-model-011 to -014
    for inside in ["", "<tr><td></td></tr>"] {
        for sizing in ["content-box", "border-box"] {
            let css = format!("box-sizing:{sizing};width:100px;height:100px;padding:20px");
            let collapsed = format!("border-collapse:collapse;{css}");
            assert_eq!(table(&collapsed, inside), [100.; 3], "{collapsed} {inside}");
            // The separated borders model has padding, also in a table that inherits nothing.
            let edge = if sizing == "content-box" { 140. } else { 100. };
            assert_eq!(table(&css, inside), [edge; 3], "{css} {inside}");
        }
    }
    // `border-collapse` is inherited, but the cells keep their padding.
    let cell = "<tr><td style='padding:5px'><div style='width:20px;height:10px'></div></td></tr>";
    let size = table("border-collapse:collapse;padding:20px", cell);
    assert_eq!(size, [30., 20., 20.]);
}

#[test]
fn a_table_is_never_shorter_than_its_rows() {
    // css-tables/max-height-table; CSS 2.1 17.5.3: the height of a table is a minimum
    let rows = "<tr><td><div style='width:20px;height:50px'></div></td></tr>";
    for (css, height) in [
        ("height:10px", 50.),
        ("max-height:0", 50.),
        ("max-height:10%", 50.),
        ("height:200px;max-height:10px", 50.),
        (
            "height:10px;border:3px solid;padding:2px;box-sizing:content-box",
            60.,
        ),
        ("height:10px;padding:5px;box-sizing:border-box", 60.),
        // A height or a minimum that leaves room for the rows is kept.
        ("height:80px", 80.),
        ("height:200px;max-height:80px", 80.),
        ("max-height:10px;min-height:70px", 70.),
        (
            "max-height:10px;min-height:70px;padding:5px;box-sizing:content-box",
            80.,
        ),
        (
            "height:10px;min-height:30px;padding:5px;box-sizing:border-box",
            60.,
        ),
    ] {
        let [_, table, after] = table(css, rows);
        assert_eq!([table, after], [height; 2], "{css}");
    }
}

#[test]
fn a_table_grows_with_its_rows_in_other_containers() {
    let rows = "<tr><td id=cell><div style='width:20px;height:50px'></div></td></tr>";
    for container in [
        "float:left",
        "position:absolute",
        "display:grid",
        "display:flex",
    ] {
        let harness = Harness::from_html(&format!(
            "<!DOCTYPE html><style>td {{ padding: 0 }}</style><div id=container style='{container}'>\
             <table id=t style='border-spacing:0;height:10px'><caption>{CAPTION}</caption>{rows}\
             </table></div>"
        ));
        let height = |id| harness.layout_rect(id).height;
        assert_eq!(height("#cell"), 50., "{container}");
        // The box of the table itself leaves out the caption.
        assert_eq!(
            [height("#t"), height("#container")],
            [50., 57.],
            "{container}"
        );
    }
}

const CAPTION: &str = "<div style='height:7px'></div>";

/// The top and the height of `#t`, the height of the container, and the top of the item after the
/// table. The rows are 50px high.
fn item(container: &str, css: &str) -> [f32; 4] {
    let harness = Harness::from_html(&format!(
        "<!DOCTYPE html><style>td {{ padding: 0 }}</style><body style='margin:0'>\
         <div id=container style='{container}'>\
         <table id=t style='border-spacing:0;box-sizing:border-box;{css}'>\
         <tr><td><div style='width:20px;height:50px'></div></table>\
         <div id=after style='width:9px;height:7px;flex-shrink:0'></div></div>"
    ));
    let table = harness.layout_rect("#t");
    let height = harness.layout_rect("#container").height;
    [
        table.y,
        table.height,
        height,
        harness.layout_rect("#after").y,
    ]
}

#[test]
fn a_table_as_an_item_is_never_shorter_than_its_rows() {
    // CSS 2.1 17.5.3, for the height that a flex or grid container gives a table as well
    let column = "display:flex;flex-direction:column";
    for (container, css, expected) in [
        ("display:flex", "height:10px", [0., 50., 50., 0.]),
        ("display:flex", "height:10px;flex:1", [0., 50., 50., 0.]),
        (
            "display:flex",
            "height:10px;padding:5px;box-sizing:content-box",
            [0., 60., 60., 0.],
        ),
        ("display:grid", "height:10px", [0., 50., 57., 50.]),
        (column, "height:10px", [0., 50., 57., 50.]),
        (column, "height:10px;flex:1", [0., 50., 57., 50.]),
        (
            "display:flex;height:100px;align-items:center",
            "height:10px",
            [25., 50., 100., 47.],
        ),
        // A height that leaves room for the rows is kept.
        ("display:flex", "height:80px", [0., 80., 80., 0.]),
        ("display:grid", "height:80px", [0., 80., 87., 80.]),
        (column, "height:80px", [0., 80., 87., 80.]),
        (column, "height:80px;max-height:60px", [0., 60., 67., 60.]),
        // It can shrink down to the rows, and does not count for `flex-basis: content`.
        (
            "display:flex;flex-direction:column;height:77px",
            "height:80px",
            [0., 70., 77., 70.],
        ),
        (
            "display:flex;flex-direction:column;height:20px",
            "height:80px",
            [0., 50., 20., 50.],
        ),
        (
            column,
            "height:80px;flex-basis:content",
            [0., 50., 57., 50.],
        ),
        // The container sets the height.
        ("display:flex;height:30px", "", [0., 50., 30., 0.]),
        ("display:flex;height:80px", "", [0., 80., 80., 0.]),
        ("display:flex;height:80px", "height:10%", [0., 50., 80., 0.]),
        (
            "display:flex;flex-direction:column;height:200px",
            "height:10%",
            [0., 50., 200., 50.],
        ),
        (column, "height:10%", [0., 50., 57., 50.]),
        (
            "display:flex;position:relative",
            "position:absolute;inset:0;height:80px",
            [0., 80., 7., 0.],
        ),
    ] {
        assert_eq!(item(container, css), expected, "{container} / {css}");
    }
}

#[test]
fn an_item_is_aligned_with_its_caption() {
    let harness = Harness::from_html(&format!(
        "<!DOCTYPE html><body style='margin:0'>\
         <div style='display:flex;height:100px;align-items:center'>\
         <table id=t style='border-spacing:0;height:50%'><caption>{CAPTION}</caption><tr><td></table>"
    ));
    let rect = harness.layout_rect("#t");
    // 57px in the middle of 100px, below the caption, in whole pixels
    assert_eq!([rect.y, rect.height], [29., 50.]);
}

#[test]
fn a_table_without_cells_has_no_spacing() {
    // css-tables/tentative/table-minmax "Empty table sizes", baseline-table, element-sizing
    let sizes = |css: &str, inside: &str| {
        let [width, height, after] = table(&format!("border-spacing:10px;{css}"), inside);
        assert_eq!(height, after);
        [width, height]
    };
    for inside in [
        "",
        "<tbody></tbody>",
        "<thead></thead><tbody></tbody>",
        "<tbody><tr></tr></tbody>",
        "<tr></tr><tr></tr>",
        "<col><tr></tr>",
    ] {
        assert_eq!(sizes("", inside), [0.; 2], "{inside}");
        assert_eq!(sizes("padding:10px", inside), [20.; 2], "{inside}");
        assert_eq!(
            sizes("width:50px;height:60px", inside),
            [50., 60.],
            "{inside}"
        );
    }
    // There is spacing around rows with a height of their own, but none beside them.
    let rows = "<tr style='height:20px'></tr><tr></tr>";
    assert_eq!(sizes("", rows), [0., 50.]);
    // Empty cells are cells, and columns with a width are columns.
    assert_eq!(sizes("", "<tr><td></td></tr>"), [20.; 2]);
    assert_eq!(sizes("", "<col width=30><tr></tr>"), [50., 20.]);
    assert_eq!(sizes("", "<col width=30><tbody></tbody>"), [50., 0.]);

    // The spacing goes when the last row does.
    let mut harness = Harness::from_html(
        "<!DOCTYPE html><style>td { padding: 0 }</style>\
         <table id=t style='border-spacing:10px'><tbody id=b><tr><td></td></tr></tbody></table>",
    );
    assert_eq!(harness.layout_rect("#t").height, 20.);
    let body = harness.node("#b");
    harness.base_mut().mutate().set_inner_html(body, "");
    harness.pump();
    assert_eq!(harness.layout_rect("#t").height, 0.);
    assert_eq!(harness.layout_rect("#t").width, 0.);
}
