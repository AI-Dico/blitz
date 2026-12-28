//! Sizing keywords in `min-width`, `max-width`, `min-height` and `max-height`
//! (css-sizing-3 §3.1, css-sizing-4 §3).

use blitz_dom::{QualName, local_name, ns};
use blitz_test_harness::Harness;

/// `.words` is 50px wide at its min-content and 100px at its max-content width
const STYLE: &str = "<style>
    body { margin: 0 }
    .words { font-size: 0 }
    .words::before, .words::after { content: ''; display: inline-block; width: 50px; height: 10px }
    .block { width: 60px; height: 40px }
    table { border-spacing: 0 }
    td { padding: 0 }
</style>";
const WORDS: &str = " ";

fn page(html: &str) -> Harness<blitz_html::HtmlDocument> {
    Harness::from_html(&format!("<!DOCTYPE html>{STYLE}<body>{html}"))
}

fn width(html: &str) -> f32 {
    page(html).layout_rect("#t").width
}

fn height(html: &str) -> f32 {
    page(html).layout_rect("#t").height
}

/// Each case is the declarations of `#t` and its width
#[track_caller]
fn check_widths(before: &str, tag: &str, content: &str, after: &str, cases: &[(&str, f32)]) {
    let wrong: Vec<_> = cases
        .iter()
        .map(|&(css, wanted)| {
            let html = format!(
                r#"{before}<{tag} id="t" class="words" style="{css}">{content}</{tag}>{after}"#
            );
            (css, wanted, width(&html))
        })
        .filter(|(_, wanted, got)| wanted != got)
        .collect();
    assert!(wrong.is_empty(), "(css, wanted, got): {wrong:?}");
}

const WIDTHS: &[(&str, f32)] = &[
    ("width:10px;min-width:min-content", 50.0),
    ("width:10px;min-width:max-content", 100.0),
    ("width:10px;min-width:fit-content", 80.0),
    ("width:10px;min-width:stretch", 80.0),
    ("width:10px;min-width:-webkit-fill-available", 80.0),
    ("width:300px;max-width:min-content", 50.0),
    ("width:300px;max-width:max-content", 100.0),
    ("width:300px;max-width:fit-content", 80.0),
    ("width:300px;max-width:stretch", 80.0),
    ("max-width:min-content", 50.0),
    // The minimum wins, whichever of the two is a keyword
    ("width:300px;min-width:max-content;max-width:20px", 100.0),
    ("width:10px;min-width:70px;max-width:min-content", 70.0),
    (
        "width:10px;min-width:max-content;max-width:min-content",
        100.0,
    ),
    // The keywords are for the content box, plus the edges
    (
        "width:10px;min-width:max-content;padding:0 5px;border:1px solid",
        112.0,
    ),
    (
        "width:10px;min-width:max-content;padding:0 5px;box-sizing:border-box",
        110.0,
    ),
    (
        "width:10px;min-width:stretch;padding:0 5px;margin:0 10px",
        60.0,
    ),
    // Not supported: as if it was not there
    ("width:10px;min-width:fit-content(70px)", 10.0),
];

#[test]
fn width_limits_of_blocks() {
    for dir in ["ltr", "rtl"] {
        let before = format!(r#"<div dir="{dir}" style="width:80px">"#);
        check_widths(&before, "div", WORDS, "</div>", WIDTHS);
    }
}

#[test]
fn width_limits_of_floats() {
    for (float, dir) in [("left", "ltr"), ("right", "rtl")] {
        // One float among blocks, and one in the inline content
        for next in ["<p></p>", "x"] {
            let style = format!("<style>#t{{float:{float}}}</style>");
            let before = format!(r#"{style}<div dir="{dir}" style="width:80px">"#);
            check_widths(&before, "div", WORDS, &format!("{next}</div>"), WIDTHS);
        }
    }
}

#[test]
fn width_limits_of_inline_blocks() {
    let before = r#"<style>#t{display:inline-block}</style><div style="width:80px">x"#;
    check_widths(before, "div", WORDS, "</div>", WIDTHS);
}

#[test]
fn width_limits_of_absolutely_positioned_boxes() {
    let before = r#"<style>#t{position:absolute}</style>
        <div style="width:80px;height:50px;position:relative">"#;
    check_widths(before, "div", WORDS, "</div>", WIDTHS);
}

#[test]
fn width_limits_of_flex_and_grid_containers() {
    for display in ["flex", "grid"] {
        let before = format!(r#"<style>#t{{display:{display}}}</style><div style="width:80px">"#);
        let content = r#"<div style="width:60px;height:5px;flex:none"></div>"#;
        let block = format!(
            "{before}<div id=t style=\"width:10px;min-width:max-content;max-width:20px\">{content}</div></div>"
        );
        assert_eq!(width(&block), 60.0, "{display}");
    }
}

#[test]
fn width_limits_of_tables() {
    let content = r#"<tr><td class="words"> </td></tr>"#;
    for dir in ["ltr", "rtl"] {
        let before = format!(r#"<div dir="{dir}" style="width:80px">"#);
        let cases = &[
            ("width:10px;min-width:max-content", 100.0),
            ("width:10px;min-width:fit-content", 80.0),
            ("width:10px;min-width:stretch", 80.0),
            ("min-width:max-content", 100.0),
            ("width:300px;max-width:max-content", 100.0),
            ("width:300px;max-width:min-content", 50.0),
            ("width:300px;max-width:fit-content", 80.0),
            ("width:300px;max-width:stretch", 80.0),
            ("max-width:min-content", 50.0),
            ("width:300px;min-width:max-content;max-width:20px", 100.0),
            ("width:10px;min-width:70px;max-width:min-content", 70.0),
            ("width:10px;min-width:max-content;border:5px solid", 110.0),
            (
                "width:10px;min-width:max-content;border:5px solid;box-sizing:content-box",
                110.0,
            ),
            ("float:left;width:10px;min-width:max-content", 100.0),
            ("position:absolute;width:10px;min-width:max-content", 100.0),
            (
                "position:absolute;width:10px;min-width:max-content;max-width:20px",
                100.0,
            ),
            ("position:absolute;width:300px;max-width:min-content", 50.0),
            ("table-layout:fixed;width:300px;max-width:stretch", 80.0),
        ];
        check_widths(&before, "table", content, "</div>", cases);
        // Whatever its width, a table is as wide as its columns need
        let cases = &[
            ("width:10px;max-width:max-content", 50.0),
            (
                "display:inline-table;width:10px;max-width:max-content",
                50.0,
            ),
            (
                "display:inline-table;width:10px;min-width:max-content",
                100.0,
            ),
            ("float:left;width:10px;max-width:max-content", 50.0),
            ("position:absolute;width:10px;max-width:max-content", 50.0),
        ];
        check_widths(&before, "table", content, "</div>", cases);
    }
}

#[test]
fn shrink_to_fit_parents_count_the_limits() {
    for (css, wanted) in [
        ("width:10px;min-width:max-content", 100.0),
        ("width:10px;min-width:min-content", 50.0),
        ("width:10px;min-width:fit-content", 80.0),
        ("width:300px;max-width:min-content", 50.0),
        ("width:300px;max-width:fit-content", 80.0),
        ("width:200px;min-width:min-content;max-width:20px", 50.0),
        // `stretch` depends on the width that is being computed, so it does not count
        ("width:10px;min-width:stretch", 10.0),
    ] {
        for (tag, content) in [
            ("div", r#"<div class="words" style="CSS"> </div>"#),
            (
                "table",
                r#"<table style="CSS"><tr><td class="words"> </td></tr></table>"#,
            ),
        ] {
            // A table is never narrower than its content
            let wanted = if tag == "table" {
                f32::max(wanted, 50.0)
            } else {
                wanted
            };
            for outer in ["float:left", "width:fit-content", "position:absolute"] {
                let html = format!(
                    r#"<div style="width:80px;position:relative"><div id="t" style="{outer}">{}</div></div>"#,
                    content.replace("CSS", css)
                );
                assert_eq!(width(&html), wanted, "{tag} {css} in {outer}");
            }
        }
    }
}

#[test]
fn height_limits() {
    let boxes = [
        ("block", "width:60px"),
        ("float", "float:left"),
        ("inline-block", "display:inline-block"),
        ("absolute", "position:absolute"),
        ("flex", "display:flex"),
        ("grid", "display:grid"),
    ];
    for (kind, box_css) in boxes {
        for (css, wanted) in [
            ("height:0;min-height:max-content", 40.0),
            ("height:0;min-height:min-content", 40.0),
            ("height:0;min-height:fit-content", 40.0),
            ("height:90px;max-height:max-content", 40.0),
            ("height:90px;max-height:min-content;padding:5px 0", 50.0),
            (
                "height:90px;max-height:min-content;padding:5px 0;box-sizing:border-box",
                50.0,
            ),
            ("height:0;min-height:stretch", 200.0),
            ("height:300px;max-height:-webkit-fill-available", 200.0),
            ("min-height:stretch", 200.0),
            (
                "min-height:stretch;margin:10px 0 5px;border:1px solid",
                185.0,
            ),
            // The minimum wins
            ("min-height:min-content;max-height:20px", 40.0),
            ("height:0;min-height:70px;max-height:min-content", 70.0),
            // The other axis has a keyword, but this one has not
            ("min-width:min-content;min-height:70px", 70.0),
            ("min-width:min-content;max-height:20px", 20.0),
        ] {
            let html = format!(
                r#"<div style="height:200px;width:100px;position:relative;border:1px solid">
                    <div id="t" style="{box_css};{css}"><div class="block"></div></div></div>"#
            );
            assert_eq!(height(&html), wanted, "{kind}: {css}");
        }
    }
}

#[test]
fn stretch_needs_a_definite_height() {
    for (css, wanted) in [
        ("height:10px;min-height:stretch", 10.0),
        ("height:90px;max-height:stretch", 90.0),
        ("min-height:stretch", 40.0),
    ] {
        let html =
            format!(r#"<div><div id="t" style="{css}"><div class="block"></div></div></div>"#);
        assert_eq!(height(&html), wanted, "{css}");
    }
}

#[test]
fn root_and_body_fill_the_viewport() {
    for doctype in ["<!DOCTYPE html>", ""] {
        let harness = Harness::from_html(&format!(
            "{doctype}<html style='height:100%'>
             <body style='margin:8px;min-height:100vh;min-height:-webkit-fill-available'>x"
        ));
        assert_eq!(harness.layout_rect("body").height, 584.0, "{doctype}");
        let harness = Harness::from_html(&format!(
            "{doctype}<html style='min-height:-webkit-fill-available'><body>x"
        ));
        assert_eq!(harness.layout_rect("html").height, 600.0, "{doctype}");
    }
}

#[test]
fn percentages_of_children_resolve_against_the_limited_size() {
    let html = r#"<div style="width:200px"><div id="t" style="width:10px;min-width:max-content;height:0;min-height:max-content">
        <div class="block"></div><div id="c" style="width:50%;height:50%"></div></div></div>"#;
    let harness = page(html);
    assert_eq!(harness.layout_rect("#t").width, 60.0);
    // 50% of 0
    assert_eq!(harness.layout_rect("#t").height, 40.0);
    assert_eq!(harness.layout_rect("#c").width, 30.0);
    assert_eq!(harness.layout_rect("#c").height, 0.0);

    // They are percentages of the specified height, whatever the content makes of it
    for (css, wanted) in [
        ("height:0;min-height:max-content", (0.0, 0.0)),
        ("height:200px;max-height:max-content", (200.0, 200.0)),
        ("height:20px;min-height:max-content", (20.0, 20.0)),
    ] {
        for box_css in ["", "float:left", "position:absolute"] {
            let harness = page(&format!(
                r#"<div id="t" style="{box_css};{css}"><div id="c" style="height:100%"></div></div>"#
            ));
            let heights = ["#t", "#c"].map(|id| harness.layout_rect(id).height);
            assert_eq!((heights[0], heights[1]), wanted, "{box_css} {css}");
        }
    }

    // A height that the limits leave alone is definite
    let html = r#"<div id="t" style="height:100px;min-height:max-content">
        <div class="block"></div><div id="c" style="height:50%"></div></div>"#;
    let harness = page(html);
    assert_eq!(harness.layout_rect("#t").height, 100.0);
    assert_eq!(harness.layout_rect("#c").height, 50.0);
}

/// The limits in the other axis, and the one that quirks mode gives the body, still count.
/// Vertical text is only laid out as such with the `writing-mode` feature of `blitz-dom`.
#[test]
fn other_limits_are_kept() {
    // In quirks mode the body fills the viewport
    let quirks = Harness::from_html("<body style='margin:8px;min-width:min-content'>x");
    assert_eq!(quirks.layout_rect("body").height, 584.0);

    let vertical = |css: &str| {
        page(&format!(
            r#"<div style="width:300px"><div id="t" style="writing-mode:vertical-rl;{css}">x</div></div>"#
        ))
        .layout_rect("#t")
    };
    assert_eq!(
        vertical("min-width:80px;min-height:min-content"),
        vertical("min-width:80px")
    );
}

#[test]
fn width_limits_of_multicol_containers() {
    let html = |css: &str| {
        format!(
            r#"<div style="width:80px"><div id="t" style="column-width:70px;column-gap:0;{css}">
                <div class="block"></div><div class="block"></div></div></div>"#
        )
    };
    let limited = width(&html("width:10px;min-width:max-content;max-width:20px"));
    assert_eq!(limited, width(&html("width:max-content")));
    assert!(limited >= 70.0);
}

/// Not done yet: replaced elements are as if the keywords were not there
#[test]
fn replaced_elements_ignore_the_keywords() {
    for (tag, attrs) in [("canvas", "width=30 height=20"), ("img", "")] {
        for box_css in ["", "display:block", "float:left", "position:absolute"] {
            for (css, plain) in [
                ("width:10px;min-width:max-content", "width:10px"),
                ("height:0;min-height:max-content", "height:0"),
                ("max-width:stretch;max-height:15px", "max-height:15px"),
            ] {
                let rect = |css: &str| {
                    let html = format!(
                        r#"<div style="width:20px;height:50px"><{tag} id="t" {attrs} style="{box_css};{css}"></{tag}></div>"#
                    );
                    page(&html).layout_rect("#t")
                };
                assert_eq!(rect(css), rect(plain), "{tag} {box_css}: {css}");
            }
        }
    }
}

/// The floats in a block do not count for its height, unless it is a formatting context
#[test]
fn content_height_leaves_out_floats() {
    let float = r#"<div class="block" style="float:left"></div>"#;
    for (css, wanted) in [("", 0.0), ("overflow:hidden", 40.0)] {
        let html =
            format!(r#"<div id="t" style="height:0;min-height:max-content;{css}">{float}</div>"#);
        assert_eq!(height(&html), wanted, "{css}");
        let html = format!(
            r#"<div id="t" style="height:90px;max-height:max-content;{css}">{float}</div>"#
        );
        assert_eq!(height(&html), wanted, "{css}");
    }
}

/// The margin of the last child stays inside a block that its limits make taller, also where the block
/// around it is measured
#[test]
fn margins_stay_inside_limited_blocks() {
    let html = |css: &str| {
        format!(
            r#"<div id="t" style="height:10px;min-height:max-content;{css}">
            <div style="min-height:stretch"><div style="height:4px;margin-bottom:7px"></div></div></div>"#
        )
    };
    assert_eq!(height(&html("")), 10.0);
    assert_eq!(height(&html("height:5px")), 5.0);
}

/// Beside a float, a formatting context goes below it if its limits make it too wide
#[test]
fn limits_count_beside_floats() {
    let html = r#"<div style="width:120px"><div style="float:left;width:40px;height:30px"></div>
        <div id="t" class="words" style="overflow:hidden;width:10px;min-width:WIDTH"> </div></div>"#;
    let y = |limit| page(&html.replace("WIDTH", limit)).layout_rect("#t").y;
    assert_eq!(y("min-content"), 0.0);
    assert_eq!(y("max-content"), 30.0);
}

#[test]
fn restyle_matches_a_fresh_document() {
    let styles = [
        "width:10px",
        "width:10px;min-width:max-content",
        "width:300px;max-width:min-content",
        "height:0;min-height:max-content",
        "height:90px;max-height:stretch",
        "min-height:stretch",
        "",
    ];
    let document = |tag: &str, content: &str, css: &str| {
        page(&format!(
            r#"<div style="width:80px;height:50px;position:relative"><div id="o" style="float:left">
            <{tag} id="t" style="{css}">{content}</{tag}></div><p id="n">x</p></div>"#
        ))
    };
    for (tag, content) in [
        ("div", r#"<div class="words"> </div>"#),
        ("table", r#"<tr><td class="words"> </td></tr>"#),
        ("span", "text"),
    ] {
        let mut harness = document(tag, content, styles[0]);
        for css in styles.iter().chain(styles.iter().rev()) {
            let id = harness.base().query_selector("#t").unwrap().unwrap();
            let name = QualName::new(None, ns!(), local_name!("style"));
            harness.base_mut().mutate().set_attribute(id, name, css);
            harness.pump();
            let fresh = document(tag, content, css);
            for id in ["#o", "#t", "#n"] {
                assert_eq!(
                    harness.layout_rect(id),
                    fresh.layout_rect(id),
                    "{tag} {id} {css}"
                );
            }
        }
    }
}

/// Two 60px boxes in a line, with a space that has no width
const LINES: &str = r#"<i style="display:inline-block;vertical-align:top;width:60px;height:20px"></i> <i style="display:inline-block;vertical-align:top;width:60px;height:20px"></i>"#;

/// css-sizing/stretch/bfc-next-to-float-2.html
#[test]
fn stretch_beside_a_float_fits_the_space_beside_it() {
    for (css, wanted) in [
        (
            "width:1000px;max-width:stretch;height:25px",
            (100.0, 0.0, 100.0),
        ),
        (
            "width:10px;min-width:stretch;height:25px",
            (100.0, 0.0, 100.0),
        ),
        // The height that decides which floats are beside it is limited as well
        (
            "width:80px;height:900px;max-height:max-content",
            (100.0, 0.0, 80.0),
        ),
        (
            "width:1000px;max-width:150px;min-width:min-content;height:25px",
            (0.0, 150.0, 150.0),
        ),
    ] {
        let html = format!(
            r#"<div style="width:200px"><div style="float:left;width:100px;height:75px"></div>
            <div style="float:right;clear:both;width:150px;height:75px"></div>
            <div id="t" style="display:flow-root;{css}"></div></div>"#
        );
        let rect = page(&html).layout_rect("#t");
        assert_eq!((rect.x, rect.y, rect.width), wanted, "{css}");
    }
}

#[test]
fn content_height_counts_the_lines_beside_a_float() {
    for (css, wanted) in [
        ("height:0;min-height:max-content", 40.0),
        ("height:200px;max-height:max-content", 40.0),
    ] {
        let html = format!(
            r#"<div style="width:120px;font-size:0"><div style="float:left;width:50px;height:100px"></div>
            <div><div id="t" style="{css}">{LINES}</div></div></div>"#
        );
        assert_eq!(height(&html), wanted, "{css}");
    }
}

/// css-sizing/aspect-ratio/block-aspect-ratio-033.html
#[test]
fn the_aspect_ratio_transfers_the_limited_size() {
    for box_css in [
        "",
        "float:left",
        "display:inline-block",
        "position:absolute",
    ] {
        for (css, wanted) in [
            (
                "width:300px;max-width:stretch;aspect-ratio:2/1",
                (100.0, 50.0),
            ),
            (
                "width:10px;min-width:stretch;aspect-ratio:2/1",
                (100.0, 50.0),
            ),
            (
                "height:300px;max-height:stretch;aspect-ratio:2/1",
                (400.0, 200.0),
            ),
            (
                "width:300px;max-width:stretch;height:30px;aspect-ratio:2/1",
                (100.0, 30.0),
            ),
            (
                "width:300px;max-width:stretch;max-height:20px;aspect-ratio:2/1",
                (40.0, 20.0),
            ),
        ] {
            let html = format!(
                r#"<div style="width:100px;height:200px;position:relative"><div id="t" style="{box_css};{css}"></div></div>"#
            );
            let rect = page(&html).layout_rect("#t");
            assert_eq!((rect.width, rect.height), wanted, "{box_css};{css}");
        }
    }
    // Text does not make a box with a height of its own as tall as the ratio does
    let html = r#"<div style="width:100px"><div id="t"
        style="width:300px;max-width:stretch;height:30px;aspect-ratio:2/1">x</div></div>"#;
    assert_eq!(height(html), 30.0);
    // The width can come from the insets
    let html = r#"<div style="width:100px;height:200px;position:relative"><div id="t"
        style="display:grid;position:absolute;inset:0;max-width:stretch;aspect-ratio:2/1"></div></div>"#;
    assert_eq!(height(html), 50.0);
}

/// css-sizing/keyword-sizes-on-abspos.html
#[test]
fn content_height_is_that_in_the_limited_width() {
    for box_css in [
        "",
        "float:left",
        "display:inline-block",
        "position:absolute",
    ] {
        for height_css in ["height:max-content", "", "height:0;min-height:max-content"] {
            let html = format!(
                r#"<div style="position:relative;width:200px;height:100px"><div id="t"
                style="{box_css};width:200px;max-width:min-content;{height_css};font-size:0">{LINES}</div></div>"#
            );
            let rect = page(&html).layout_rect("#t");
            assert_eq!(
                (rect.width, rect.height),
                (60.0, 40.0),
                "{box_css};{height_css}"
            );
        }
    }
}

/// CSS 2.1 §10.5: percentages of an automatic height are `auto`
#[test]
fn an_automatic_height_stays_indefinite() {
    for child in ["display:inline-block;vertical-align:top", "display:block"] {
        for (css, wanted) in [
            ("min-height:stretch", (200.0, 0.0)),
            ("height:80px;min-height:stretch", (200.0, 100.0)),
            ("height:80px;max-height:stretch", (80.0, 40.0)),
        ] {
            let html = format!(
                r#"<div style="height:200px"><div id="t" style="{css};font-size:0">
                <span id="c" style="{child};width:20px;height:50%"></span></div></div>"#
            );
            let harness = page(&html);
            let heights = ["#t", "#c"].map(|id| harness.layout_rect(id).height);
            assert_eq!((heights[0], heights[1]), wanted, "{child} in {css}");
        }
    }
}

/// css-sizing/keyword-sizes-for-intrinsic-contributions.html, for boxes in a line
#[test]
fn stretch_does_not_widen_the_container_it_is_for() {
    for box_css in ["display:inline-block", "float:left"] {
        for (css, wanted) in [
            ("width:10px;min-width:stretch", (10.0, 10.0)),
            // The maximum does not count either, so the content is wider than the space
            ("width:300px;max-width:stretch", (300.0, 300.0)),
            ("width:300px;max-width:fit-content", (0.0, 0.0)),
        ] {
            let html = format!(
                r#"<div style="width:200px"><div id="o" style="width:fit-content;font-size:0">
                <span id="t" style="{box_css};{css};height:10px"></span></div></div>"#
            );
            let harness = page(&html);
            let widths = ["#o", "#t"].map(|id| harness.layout_rect(id).width);
            assert_eq!((widths[0], widths[1]), wanted, "{box_css};{css}");
        }
    }
}

/// The space on the line is that of the limited box
#[test]
fn lines_break_at_the_limited_width() {
    let html = r#"<div style="width:200px;font-size:0">
        <span style="display:inline-block;width:10px;min-width:stretch;height:10px"></span>
        <span id="t" style="display:inline-block;width:10px;height:10px"></span></div>"#;
    let rect = page(html).layout_rect("#t");
    assert_eq!((rect.x, rect.y), (0.0, 10.0));
}

/// css-tables/min-height-table.html
#[test]
fn height_limits_of_tables() {
    let row = r#"<tr id="r"><td style="padding:0"><div style="height:20px"></div></td></tr>"#;
    for (css, wanted) in [
        ("min-height:stretch", 200.0),
        ("min-height:stretch;margin:10px 0 5px", 185.0),
        ("height:100px;max-height:max-content", 20.0),
        ("height:0;min-height:max-content", 20.0),
        ("height:500px;max-height:stretch", 200.0),
        ("position:absolute;top:0;min-height:stretch", 200.0),
        ("float:left;min-height:stretch", 200.0),
        ("display:inline-table;min-height:stretch", 200.0),
    ] {
        let html = format!(
            r#"<div style="height:200px;position:relative;border:1px solid"><table id="t" style="{css}">{row}</table></div>"#
        );
        assert_eq!(height(&html), wanted, "{css}");
    }
    let html = format!(r#"<div><table id="t" style="min-height:stretch">{row}</table></div>"#);
    assert_eq!(height(&html), 20.0);
}

/// Quirks §3.5: a percentage height is one of a more distant ancestor, but its limits still apply
#[test]
fn percentage_heights_in_quirks_mode_are_limited() {
    for (css, wanted) in [
        ("max-height:max-content", 40.0),
        ("max-height:30px;min-height:max-content", 40.0),
        ("min-height:max-content", 200.0),
        ("max-height:50px;min-width:max-content", 50.0),
        ("max-width:max-content", 200.0),
    ] {
        let harness = Harness::from_html(&format!(
            r#"{STYLE}<main style="display:block;height:200px"><section>
            <div id="t" style="height:100%;{css}"><div class="block"></div></div></section></main>"#
        ));
        assert_eq!(harness.layout_rect("#t").height, wanted, "{css}");
    }
}

/// The box is laid out to measure it, but its content must keep its place in the columns
#[test]
fn measured_columns_keep_their_place() {
    let html = |sibling: &str| {
        format!(
            r#"<div id="t" style="width:200px;columns:2;column-gap:0;height:0;min-height:max-content;margin-top:1px">
            <div style="height:40px"></div><div id="c" style="height:40px"></div></div>
            <div id="s" style="height:{sibling}"></div>"#
        )
    };
    let mut harness = page(&html("10px"));
    let fresh = harness.layout_rect("#c");
    assert_eq!((fresh.x, fresh.y), (100.0, 1.0));
    let id = harness.base().query_selector("#s").unwrap().unwrap();
    let name = QualName::new(None, ns!(), local_name!("style"));
    harness
        .base_mut()
        .mutate()
        .set_attribute(id, name, "height:20px");
    harness.pump();
    assert_eq!(harness.layout_rect("#c"), fresh);
}

/// Measuring each level again for each level around it would take forever
#[test]
fn nested_limits_take_polynomial_time() {
    let float = r#"<div style="float:left;width:10px;height:10px"></div>"#;
    let inline = r#"<span style="display:inline-block;width:10px;height:10px"></span>"#;
    for css in [
        "width:10px;min-width:max-content;max-width:min-content",
        "max-width:fit-content;min-width:min-content",
        "min-width:stretch;max-width:max-content",
        "height:0;min-height:max-content;width:10px;min-width:fit-content",
        "height:10px;min-height:max-content",
        "height:90px;max-height:max-content",
        "min-height:20px;max-height:max-content",
        "min-height:min-content;max-height:5px",
        "min-height:stretch;max-height:50px",
        "min-height:stretch",
        "height:50px;min-height:stretch;max-height:max-content",
        "float:left;width:10px;min-width:max-content;height:0;min-height:max-content",
        "float:left;min-width:stretch;max-width:max-content",
        "display:inline-block;width:10px;min-width:max-content;height:0;min-height:max-content",
        "display:inline-block;width:10px;min-width:stretch;min-height:stretch",
        "position:absolute;width:10px;min-width:max-content;height:0;min-height:max-content",
        "overflow:hidden;min-height:stretch;height:0;max-width:max-content",
        "overflow:hidden;width:10px;min-width:min-content;height:0;min-height:max-content",
        "columns:2;height:0;min-height:max-content",
        // Two boxes per level
        "height:30px;min-height:max-content\"><div style=\"min-height:stretch",
        "height:30px;max-height:max-content\"><div style=\"max-height:stretch;min-height:1px",
        "width:300px;max-width:max-content;aspect-ratio:2/1",
    ] {
        for content in ["", float, inline] {
            let open = format!(r#"<div style="{css}">{content}"#).repeat(20);
            let start = std::time::Instant::now();
            let harness = page(&format!(
                r#"<div style="height:100px">{open}<div id="t" class="block"></div>{}</div>"#,
                "</div>".repeat(20)
            ));
            assert_eq!(harness.layout_rect("#t").width, 60.0);
            assert!(
                start.elapsed().as_secs() < 5,
                "{css} with {content}: {:?}",
                start.elapsed()
            );
        }
    }
    let open = r#"<table style="width:10px;min-width:max-content"><tr><td>"#.repeat(10);
    let start = std::time::Instant::now();
    page(&format!(r#"{open}<div id="t" class="block"></div>"#));
    assert!(
        start.elapsed().as_secs() < 5,
        "tables: {:?}",
        start.elapsed()
    );
}

/// Not done yet: the size of flex and grid items is as if the keywords were not there
#[test]
fn flex_and_grid_items_ignore_the_keywords() {
    for outer in [
        "display:flex",
        "display:flex;flex-direction:column",
        "display:grid",
        "display:flex;height:70px;align-items:start",
        "display:grid;height:70px;align-items:start",
    ] {
        for (css, plain) in [
            ("width:10px;min-width:max-content", "width:10px"),
            ("height:0;min-height:max-content", "height:0"),
            ("width:300px;max-width:min-content", "width:300px"),
            ("min-width:min-content;max-width:30px", "max-width:30px"),
            ("height:90px;max-height:stretch", "height:90px"),
            ("min-height:stretch", ""),
        ] {
            let table = r#"<tr><td class="words"> </td></tr>"#;
            for (tag, content) in [("div", r#"<div class="words"> </div>"#), ("table", table)] {
                let rect = |css: &str| {
                    let other = r#"<div class="block"></div>"#;
                    let html = format!(
                        r#"<div style="{outer};width:80px"><{tag} id="t" style="{css}">{content}</{tag}>{other}</div>"#
                    );
                    page(&html).layout_rect("#t")
                };
                assert_eq!(rect(css), rect(plain), "{tag} in {outer}: {css}");
            }
        }
    }
}
