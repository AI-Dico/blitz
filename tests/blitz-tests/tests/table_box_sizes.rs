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
