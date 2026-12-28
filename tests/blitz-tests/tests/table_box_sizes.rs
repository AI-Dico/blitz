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
