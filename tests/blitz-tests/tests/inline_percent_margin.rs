//! Percentage margins of boxes in inline content are fractions of the width of the block that
//! holds them, on all four sides, and count as zero while that width is still being found
//! (CSS2 §8.3, css-sizing-3 §5.2.1).

use blitz_test_harness::Harness;

const STYLE: &str = "<style>
    body { margin: 0; font-size: 0; line-height: 0; }
    i { display: inline-block; vertical-align: top; width: 20px; height: 20px; }
</style>";

fn harness(html: &str) -> Harness {
    Harness::from_html(&format!("<!DOCTYPE html>{STYLE}{html}"))
}

#[test]
fn horizontal_margin_is_a_fraction_of_the_container_width() {
    let harness =
        harness(r#"<div style="width:200px"><i style="margin-right:10%"></i><i id="b"></i></div>"#);
    assert_eq!(harness.layout_rect("#b").x, 40.0);
}

#[test]
fn vertical_margin_is_a_fraction_of_the_container_width() {
    let harness = harness(
        r#"<div style="height:300px"><div style="width:200px;height:50px">
            <i id="a" style="margin-top:10%"></i><br><i id="b"></i>
        </div></div>"#,
    );
    assert_eq!(harness.layout_rect("#a").y, 20.0);
    assert_eq!(harness.layout_rect("#b").y, 40.0);
}

#[test]
fn float_margins_are_fractions_of_the_container_width() {
    let harness = harness(
        r#"<div style="height:300px"><div style="width:200px;height:50px"><i></i>
            <i id="a" style="float:left;margin:10% 10% 0 0"></i><i id="b" style="float:left"></i>
        </div></div>"#,
    );
    assert_eq!(harness.layout_rect("#a").y, 20.0);
    assert_eq!(harness.layout_rect("#b").x, 40.0);
}

#[test]
fn intrinsic_width_leaves_out_percentage_margins() {
    let harness = harness(
        r#"<i id="box" style="width:auto;height:auto"><i style="margin-right:-100%"></i></i>
        <i id="max" style="width:max-content;height:auto">
            <i></i><i style="float:left;margin-right:-100%"></i>
        </i>
        <i id="min" style="width:min-content;height:auto">
            <i></i><i style="float:left;width:30px;margin-right:50%"></i>
        </i>"#,
    );
    assert_eq!(harness.layout_rect("#box").width, 20.0);
    assert_eq!(harness.layout_rect("#max").width, 40.0);
    assert_eq!(harness.layout_rect("#min").width, 30.0);
}

#[test]
fn intrinsic_width_is_the_basis_once_it_is_known() {
    let harness = harness(
        r#"<div id="outer" style="float:left">
            <i id="a" style="width:50px;margin-left:10%"></i><i id="b" style="width:50px"></i>
        </div>"#,
    );
    assert_eq!(harness.layout_rect("#outer").width, 100.0);
    assert_eq!(harness.layout_rect("#a").x, 10.0);
    // The margin leaves too little room for the second box
    assert_eq!(harness.layout_rect("#b").y, 20.0);
}

#[test]
fn nested_shrink_to_fit_boxes_are_laid_out_in_reasonable_time() {
    // Two full layouts of a box per level would take 2^50 of them for the innermost one, or 2^25
    // if they only happen in every other level
    for style in ["", "float:left;"] {
        for (width, margin) in [("auto", "0"), ("auto", "1%"), ("min-content", "1%")] {
            let open = [width, "auto"].map(|width| {
                format!(
                    r#"<i style="{style}width:{width};height:auto;margin-right:{margin}"><i></i>"#
                )
            });
            let open = open.concat().repeat(25);
            let html = format!("{open}<i id=\"box\"></i>{}", "</i>".repeat(50));
            assert_eq!(harness(&html).layout_rect("#box").width, 20.0);
        }
    }
}

#[test]
fn box_with_percentage_margin_fits_into_the_final_width() {
    // The intrinsic width is 100px. With a margin of 20px, 80px are left for the inner box.
    for style in ["", "float:left;"] {
        for width in ["auto", "max-content"] {
            let content = r#"<i style="width:50px"></i><i style="width:50px"></i>"#;
            let harness = harness(&format!(
                r#"<div style="width:400px"><i id="outer" style="width:{width};height:auto"><b></b>
                    <i id="inner" style="{style}width:auto;height:auto;margin-left:20%">{content}</i>
                </i></div>"#
            ));
            assert_eq!(harness.layout_rect("#outer").width, 100.0);
            let inner = harness.layout_rect("#inner");
            assert_eq!((inner.x, inner.width, inner.height), (20.0, 80.0, 40.0));
        }
    }
}
