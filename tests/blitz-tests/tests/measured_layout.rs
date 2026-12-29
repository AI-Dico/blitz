//! A box is measured before it is laid out. Both have to give it the same size, and nested boxes
//! must not be measured, or laid out in full, over and over again for each level around them.

use blitz_test_harness::Harness;

const STYLE: &str = "<!DOCTYPE html><style>
    body { margin: 0 }
    * { border-spacing: 0 }
    .line { display: inline-block; width: 50px; height: 20px }
    .float { float: left; width: 10px; height: 10px }
</style><body>";

fn height(html: &str) -> f32 {
    Harness::from_html(&format!("{STYLE}{html}"))
        .layout_rect("#t")
        .height
}

/// `content` is as tall in a table cell, which is measured more than once, as in a block
#[track_caller]
fn check_measured(content: &str) {
    let block = height(&format!(
        r#"<div id="t" style="float:left">{content}</div>"#
    ));
    let cell = height(&format!(
        r#"<table><tr><td id="t" style="padding:0">{content}</table>"#
    ));
    assert_eq!(cell, block, "{content}");
}

#[test]
fn cached_measurements_keep_the_baselines() {
    // Without its baseline a box sits on the line, which then is taller by its descent
    for css in ["", "height:15px", "height:15px;aspect-ratio:2"] {
        for display in ["inline-block", "inline-table", "inline-flex", "inline-grid"] {
            let html = format!(r#"<div style="display:{display};{css}"><div>x</div></div>"#);
            check_measured(&html);
            check_measured(&format!("<div>{html}</div>"));
            check_measured(&format!(r#"<div style="float:left">{html}</div>"#));
        }
    }
}

#[test]
fn known_height_does_not_hide_floats_and_margins() {
    check_measured(
        r#"<div style="height:15px"><div class="float" style="height:45px"></div></div>"#,
    );
    check_measured(
        r#"<div style="height:15px">x<div class="float" style="height:45px"></div></div>"#,
    );
    check_measured(r#"<div style="height:15px"><div style="margin-top:-8px"></div></div>"#);
    // Only a keyword for the height has the content measured before
    check_measured(
        r#"<div style="height:15px;min-width:min-content"><div class="float" style="height:45px"></div></div>"#,
    );
}

#[test]
fn inline_block_is_aligned_by_its_last_line() {
    // The line is 20px tall if its boxes are aligned by their bottom edges. `.line` has no lines.
    let above = |content: &str| {
        let html = format!(
            r#"<div id="t"><span class="line"></span><div style="display:inline-block">{content}</div></div>"#
        );
        let harness = Harness::from_html(&format!("{STYLE}{html}"));
        let line = harness.layout_rect(".line");
        let content = harness.layout_rect("#t > div");
        line.y + line.height - content.y
    };
    let flex = r#"<div style="display:flex"><div style="height:31px"></div><div style="height:45px"></div></div>"#;
    let table = r#"<table><tr><td style="height:30px;padding:0">x</table>"#;
    // A flex container counts with its first baseline
    assert_eq!(above(flex), 31.0);
    // In columns the last line is as high as the first
    let columns = r#"<div>x</div><div>x</div>"#;
    let columns = above(&format!(r#"<div style="columns:2">{columns}</div>"#));
    assert_eq!(columns, above("x"));
    // Block-level tables do not count: the bottom edge does, or a line before them
    assert_eq!(above(table), 30.0);
    assert_eq!(above(&format!("<div>x</div>{table}")), above("x"));
    // but the last of the lines
    assert_eq!(
        above("<div>x</div><div>x</div><p></p>") - above("x"),
        height(r#"<div id="t">x</div>"#)
    );
}

#[test]
fn fixed_table_is_measured_with_its_percentage_columns() {
    check_measured(
        r#"<div style="float:left"><table style="width:max-content;table-layout:fixed">
            <tr><td style="width:40%">aa bbb cc</td><td></td></table></div>"#,
    );
}

#[test]
fn captioned_table_is_as_wide_as_its_columns() {
    let harness = Harness::from_html(&format!(
        r#"{STYLE}<table id="t" style="max-width:40px"><caption></caption>
            <tr><td style="padding:0"><div style="width:90px;height:1px"></div></table>"#
    ));
    assert_eq!(harness.layout_rect("#t").width, 90.0);
    let harness = Harness::from_html(&format!(
        r#"{STYLE}<table id="t" style="max-width:40px">
            <caption style="width:90px;height:10px"></caption></table>"#
    ));
    assert_eq!(harness.layout_rect("#t").width, 90.0);
}

#[test]
fn both_sizes_win_over_the_aspect_ratio() {
    let html = r#"<div id="t" style="width:100px;height:10px;aspect-ratio:1">x</div>"#;
    assert_eq!(height(html), 10.0);
}

#[test]
fn measured_columns_keep_the_layout_of_their_content() {
    // The columns are measured beside the first float, where they don't fit, and end up beside the
    // second one with the same width as before
    let html = |width: u32| {
        format!(
            r#"{STYLE}<div style="width:200px">
                <div id="f" style="float:left;width:{width}px;height:10px"></div>
                <div style="float:left;clear:left;width:80px;height:100px"></div>
                <div style="display:flow-root;columns:2;column-gap:0">
                    <div><div id="t" style="height:40px"></div></div>
                </div></div>"#
        )
    };
    let mut harness = Harness::from_html(&html(40));
    let float = harness.node("#f");
    harness.base_mut().mutate().set_attribute(
        float,
        blitz_dom::QualName::new(None, blitz_dom::ns!(), blitz_dom::local_name!("style")),
        "float:left;width:20px;height:10px",
    );
    harness.pump();
    let fresh = Harness::from_html(&html(20));
    assert_eq!(harness.layout_rect("#t"), fresh.layout_rect("#t"));
}

/// Each level doubled the time where a float, or a box beside floats, was laid out in full for
/// each measurement of the boxes around it
#[test]
fn nested_floats_take_polynomial_time() {
    let float = r#"<div class="float"></div>"#;
    // Each float is beside another part of the box
    let floats = r#"<div class="float" style="height:15px"></div>
        <div class="float" style="clear:left;width:20px;height:15px"></div>
        <div class="float" style="clear:left;width:30px;height:3000px"></div>"#;
    let table = "<table><tr><td>";
    for (open, close) in [
        (format!("{float}{table}"), "</table>"),
        (format!("{floats}{table}"), "</table>"),
        (format!("{float}<div>{table}"), "</table></div>"),
        (r#"<table style="float:left"><tr><td>"#.into(), "</table>"),
        (
            r#"<table style="float:right;width:40%"><tr><td>"#.into(),
            "</table>",
        ),
        (
            format!(r#"{floats}<div style="display:flow-root">"#),
            "</div>",
        ),
        (
            format!(r#"<div style="display:inline-block">{float}<div>"#),
            "</div></div>",
        ),
        (format!(r#"{float}<div style="height:10px">"#), "</div>"),
        // Its margin is not that of the content
        (format!(r#"{floats}<div style="display:flow-root;margin-bottom:1px">"#), "</div>"),
        // The content is measured for the keyword, and for the baselines
        (
            r#"<div style="display:inline-block"><div class="float"></div><div style="height:10px;min-height:max-content">"#.into(),
            "</div></div>",
        ),
        (
            r#"<div style="display:inline-grid;grid-template:30px / 100px"><div style="display:grid;grid-template-columns:subgrid"><div style="display:grid;grid-template:30px / 100px"><div style="display:grid;grid-template-columns:subgrid">"#.into(),
            "</div></div></div></div>",
        ),
    ] {
        let html = format!(
            r#"{STYLE}{}<div id="t" style="width:60px;height:40px"></div>{}"#,
            open.repeat(20),
            close.repeat(20)
        );
        let start = std::time::Instant::now();
        assert_eq!(Harness::from_html(&html).layout_rect("#t").width, 60.0);
        assert!(
            start.elapsed().as_secs() < 5,
            "{open}: {:?}",
            start.elapsed()
        );
    }
}
