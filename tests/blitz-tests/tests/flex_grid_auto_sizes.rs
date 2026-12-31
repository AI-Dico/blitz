//! Automatic sizes of flex and grid containers and their items: flex base sizes, gaps, aspect
//! ratios, auto margins, tables and form controls. The expected boxes are those of Chrome.

use blitz_dom::{QualName, ns};
use blitz_test_harness::Harness;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

fn page(body: &str) -> Harness {
    Harness::from_html(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0; line-height: 0 }}</style>{body}"
    ))
}

/// Check the boxes (x, y, width, height) of the elements with these ids
#[track_caller]
fn check(body: &str, expected: &[(&str, [f32; 4])]) {
    let harness = page(body);
    let actual: Vec<_> = expected
        .iter()
        .map(|&(id, _)| {
            let rect = harness.layout_rect(&format!("#{id}"));
            (id, [rect.x, rect.y, rect.width, rect.height])
        })
        .collect();
    assert_eq!(actual, expected);
}

fn set_style(harness: &mut Harness, selector: &str, style: &str) {
    let node = harness.node(selector);
    let name = QualName::new(None, ns!(), "style".into());
    harness.base_mut().mutate().set_attribute(node, name, style);
    harness.pump();
}

#[test]
fn flex_base_size_ignores_the_limits_of_the_item() {
    check(
        r#"<div style="display:flex;width:300px">
            <div id="a" style="min-width:0;max-width:100px"><div style="width:300px;height:50px"></div></div>
            <div id="b" style="min-width:0"><div style="width:300px;height:50px"></div></div>
        </div>
        <div style="width:350px"><div id="c" style="display:inline-flex;vertical-align:top">
            <div style="max-width:200px"><div style="width:300px;height:20px"></div></div>
            <div style="min-width:50px"></div>
        </div></div>"#,
        &[
            ("a", [0., 0., 100., 50.]),
            ("b", [100., 0., 200., 50.]),
            ("c", [0., 50., 250., 20.]),
        ],
    );
}

#[test]
fn container_length_is_that_of_the_hypothetical_item_sizes() {
    check(
        r#"<div id="a" style="display:flex;flex-direction:column">
            <div id="a1" style="flex:1 1 0;height:200px"><div style="height:50px"></div></div>
            <div id="a2" style="flex:0 0 20px;min-height:0;height:200px"><div style="height:50px"></div></div>
        </div>
        <div style="display:flex;flex-direction:column">
            <div id="b" style="display:flex;flex-flow:column wrap;flex:1 0 0px;height:500px">
                <div id="b1" style="flex:1 0 0px;width:100px"><div style="height:50px"></div></div>
                <div id="b2" style="flex:1 0 0px;width:100px"><div style="height:50px"></div></div>
            </div>
        </div>
        <div style="width:40px"><div id="c" style="display:inline-flex;vertical-align:top">
            <div style="width:40px;height:10px"></div>
            <div style="width:20px;margin-left:-40px"></div>
            <div style="width:20px"></div>
        </div></div>"#,
        &[
            ("a", [0., 0., 800., 70.]),
            ("a1", [0., 0., 800., 50.]),
            ("a2", [0., 50., 800., 20.]),
            ("b", [0., 70., 800., 100.]),
            ("b1", [0., 70., 100., 50.]),
            ("b2", [0., 120., 100., 50.]),
            ("c", [0., 170., 40., 10.]),
        ],
    );
}

#[test]
fn shrink_to_fit_width_of_several_columns() {
    let columns = |id: &str, style: &str| {
        let items = r#"<div style="width:50px;height:30px"></div>"#.repeat(3);
        format!(
            r#"<div id="{id}" style="display:flex;flex-flow:column wrap;{style}">{items}</div>"#
        )
    };
    check(
        &[
            r#"<div style="width:80px">"#,
            &columns("a", "float:left;height:60px"),
            r#"</div><div style="clear:both;width:min-content">"#,
            &columns("b", "height:60px"),
            r#"</div><div style="width:max-content;height:60px">"#,
            &columns("c", "max-height:100%"),
            "</div>",
        ]
        .concat(),
        &[
            ("a", [0., 0., 80., 60.]),
            ("b", [0., 60., 50., 60.]),
            ("c", [0., 120., 100., 60.]),
        ],
    );
}

#[test]
fn percentages_in_gaps() {
    let item = |id: &str| format!(r#"<div id="{id}" style="width:20px;height:20px"></div>"#);
    check(
        &[
            // An automatic height leaves only the length
            r#"<div style="display:flex;flex-direction:column;gap:calc(10px + 10%)">"#,
            &(item("x") + &item("a")),
            r#"</div><div style="display:flex;flex-direction:column;gap:10%;min-height:100px">"#,
            &(item("x") + &item("b")),
            r#"</div><div style="display:flex;flex-direction:column;gap:10%;height:100px">"#,
            &(item("x") + &item("c")),
            // An automatic width is known when the items are placed
            r#"</div><div id="d" style="float:left;display:flex;gap:calc(10px + 10%)">"#,
            &(item("x") + &item("e")),
            r#"</div><div id="f" style="float:left;clear:both;display:grid;gap:calc(20px + 5%);
                grid-template:90px 90px/90px 90px"><i></i><i id="g"></i><i id="h"></i></div>"#,
        ]
        .concat(),
        &[
            ("a", [0., 30., 20., 20.]),
            ("b", [0., 70., 20., 20.]),
            ("c", [0., 180., 20., 20.]),
            ("d", [0., 250., 50., 20.]),
            ("e", [33., 250., 17., 20.]),
            ("f", [0., 270., 200., 200.]),
            ("g", [120., 270., 90., 90.]),
            ("h", [0., 390., 90., 90.]),
        ],
    );
}

#[test]
fn percentage_gaps_of_an_item_that_grows() {
    // Its height only is definite if that of the container is
    let page = |id: &str, container: &str, item: &str| {
        format!(
            r#"<div style="display:flex;flex-direction:column;{container}"><div style="flex:1 1 auto;display:flex;{item}">
                <div style="flex:none;width:20px;height:20px"></div>
                <div id="{id}" style="flex:none;width:20px;height:20px"></div></div></div>"#
        )
    };
    let column = "flex-direction:column;row-gap:10%";
    let lines = "flex-wrap:wrap;width:20px;row-gap:10%;align-content:start";
    check(
        &[
            page("a", "min-height:200px", column),
            page("b", "height:200px", column),
            page("c", "min-height:200px", lines),
        ]
        .concat(),
        &[
            ("a", [0., 20., 20., 20.]),
            ("b", [0., 240., 20., 20.]),
            ("c", [0., 420., 20., 20.]),
        ],
    );
}

#[test]
fn percentages_in_the_edges_of_items_of_a_shrink_to_fit_container() {
    check(
        r#"<div id="a" style="float:left;display:flex">
            <div id="b" style="margin-left:10%;width:50px;height:10px"></div>
            <div id="c" style="flex:none;padding:10%"></div>
        </div>"#,
        &[
            ("a", [0., 0., 50., 10.]),
            ("b", [5., 0., 35., 10.]),
            ("c", [40., 0., 10., 10.]),
        ],
    );
}

#[test]
fn ratio_of_a_container() {
    check(
        r#"<div style="width:200px">
            <div id="a" style="display:flex;aspect-ratio:4"><div id="a1"></div></div>
            <div id="b" style="display:grid;aspect-ratio:4"><div id="b1"></div></div>
            <div id="c" style="display:flex;aspect-ratio:4;padding:10px"><div id="c1"></div></div>
            <div id="d" style="display:flex;aspect-ratio:4"><div style="width:10px;height:80px"></div></div>
            <div id="e" style="display:grid;aspect-ratio:4;min-height:0"><div style="height:80px"></div></div>
            <div id="g" style="display:grid;aspect-ratio:4;max-height:40px"></div>
            <div id="h" style="display:flex;aspect-ratio:4;width:200px;max-height:40px"></div>
            <div id="i" style="display:grid;width:100px;aspect-ratio:2;max-width:50px"><div style="height:80px"></div></div>
            <div id="j" style="aspect-ratio:4;padding:10px"><div style="height:80px"></div></div>
        </div>
        <div id="n" style="display:flex;max-width:50px;aspect-ratio:2;height:auto"><div style="height:30px"></div></div>
        <div id="k" style="float:left;display:flex;aspect-ratio:1"><div style="width:30px;height:10px"></div></div>
        <div id="l" style="float:left;display:grid;aspect-ratio:1;min-height:60px;
            grid-template-columns:repeat(auto-fill,50px)"></div>
        <div id="m" style="float:left;aspect-ratio:1"><div style="width:30px;height:10px"></div></div>"#,
        &[
            ("a", [0., 0., 200., 50.]),
            ("a1", [0., 0., 0., 50.]),
            ("b", [0., 50., 200., 50.]),
            ("b1", [0., 50., 200., 50.]),
            ("c", [0., 100., 200., 65.]),
            ("c1", [10., 110., 0., 45.]),
            ("d", [0., 165., 200., 80.]),
            ("e", [0., 245., 200., 50.]),
            ("g", [0., 295., 160., 40.]),
            ("h", [0., 335., 200., 40.]),
            ("i", [0., 375., 50., 80.]),
            ("j", [0., 455., 200., 100.]),
            ("n", [0., 555., 50., 30.]),
            ("k", [0., 585., 30., 30.]),
            ("l", [30., 585., 100., 100.]),
            ("m", [130., 585., 30., 30.]),
        ],
    );
}

#[test]
fn ratio_applies_to_the_width_after_its_limits() {
    let container = |id: &str, display: &str, style: &str| {
        format!(
            r#"<div id="{id}" style="display:{display};max-width:50px;aspect-ratio:2;{style}"></div>"#
        )
    };
    check(
        &[
            container("a", "flex", "min-width:100px"),
            container("b", "grid", "min-width:100px"),
            container("c", "block", "min-width:100px"),
            // The limit of the width is none for a height that is set
            container("d", "flex", "height:80px"),
            container("e", "grid", "height:80px"),
            container("g", "block", "height:80px"),
        ]
        .concat(),
        &[
            ("a", [0., 0., 100., 50.]),
            ("b", [0., 50., 100., 50.]),
            ("c", [0., 100., 100., 50.]),
            ("d", [0., 150., 50., 80.]),
            ("e", [0., 230., 50., 80.]),
            ("g", [0., 310., 50., 80.]),
        ],
    );
}

/// css-sizing-4 §4: a limit only is transferred through the ratio to an axis that has no size of its own
#[test]
fn limits_are_not_transferred_to_an_axis_with_a_size() {
    let boxes = [
        ("width:40px;height:40px;max-width:50px", [80., 40.]),
        ("height:40px;max-width:50px", [90., 40.]),
        ("height:20px;min-width:120px", [160., 20.]),
        ("width:100px;max-height:30px", [140., 30.]),
        ("width:20px;min-height:40px", [60., 40.]),
        ("width:90px;max-height:20px", [130., 20.]),
        ("width:40px;height:40px;max-height:20px", [80., 20.]),
        (
            "width:calc(20px + 10%);height:40px;max-width:30px",
            [70., 40.],
        ),
        (
            "box-sizing:border-box;height:20px;min-width:120px",
            [120., 20.],
        ),
        (
            "box-sizing:border-box;width:100px;max-height:30px",
            [100., 30.],
        ),
    ];
    let mut wrong = Vec::new();
    for container in [
        "display:flex;align-items:start",
        "display:flex;flex-direction:column;align-items:start",
        "display:grid;place-items:start",
        "display:block",
        "display:flex;flex-direction:column;align-items:start;aspect-ratio:1/9",
    ] {
        for item in [
            "",
            "display:flex;",
            "display:grid;",
            "position:absolute;",
            "float:left;",
            "columns:2;",
            "display:inline-block;",
            "display:inline-block;columns:2;",
        ] {
            for (content, (style, size)) in ["", "<b></b>"]
                .into_iter()
                .flat_map(|c| boxes.map(|b| (c, b)))
            {
                let html = format!(
                    r#"<div id="p" style="position:relative;width:200px;{container}"><div id="i"
                        style="flex:none;padding:0 20px;aspect-ratio:2;{item}{style}">{content}</div></div>"#
                );
                let harness = page(&html);
                let rect = harness.layout_rect("#i");
                // The container is measured with the same size
                let is_measured = container == "display:block" && !item.contains(':')
                    || container.contains("place") && item.is_empty();
                let height = harness.layout_rect("#p").height;
                if [rect.width, rect.height] != size || (is_measured && height != size[1]) {
                    wrong.push(format!(
                        "{} {} in {height}: {html}",
                        rect.width, rect.height
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Browsers let a percentage height count that resolves against the height from the ratio
#[test]
fn percentage_children_of_a_block_with_a_ratio() {
    check(
        r#"<div style="width:100px;aspect-ratio:1"><div id="a" style="height:200%"></div></div>
        <div id="b" style="height:10px"></div>
        <div style="width:100px;aspect-ratio:1"><div id="c" style="height:50%"><div style="height:130px"></div></div></div>
        <div id="d" style="height:10px"></div>"#,
        &[
            ("a", [0., 0., 100., 200.]),
            ("b", [0., 200., 800., 10.]),
            ("c", [0., 210., 100., 50.]),
            ("d", [0., 310., 800., 10.]),
        ],
    );
}

#[test]
fn content_only_limits_the_height_from_a_ratio_if_it_can_overflow() {
    let ratio = |id: &str, style: &str| {
        format!(
            r#"<div id="{id}" style="aspect-ratio:4;{style}"><div style="width:10px;height:80px"></div></div>"#
        )
    };
    check(
        &[
            r#"<div style="width:200px">"#,
            &ratio("a", "display:flex;overflow:hidden"),
            &ratio("b", "display:grid;overflow:hidden"),
            &ratio("c", "overflow:hidden"),
            &ratio("d", "min-height:0"),
            &ratio("e", "width:160px"),
            &ratio("f", "display:flex;width:160px"),
            // Measured before it is laid out
            r#"<div style="display:flex"><div id="g" style="width:160px">"#,
            &ratio("h", "display:flow-root"),
            "</div></div></div>",
        ]
        .concat(),
        &[
            ("a", [0., 0., 200., 50.]),
            ("b", [0., 50., 200., 50.]),
            ("c", [0., 100., 200., 50.]),
            ("d", [0., 150., 200., 50.]),
            ("e", [0., 200., 160., 80.]),
            ("f", [0., 280., 160., 80.]),
            ("g", [0., 360., 160., 80.]),
            ("h", [0., 360., 160., 80.]),
        ],
    );
}

#[test]
fn width_of_a_column_item_with_a_ratio() {
    check(
        r#"<style>.w { display: inline-block; width: 30px }</style>
        <div style="display:flex;flex-direction:column;width:200px;height:100px">
            <div id="a" style="flex:0 0 20px;min-height:0;aspect-ratio:1;align-self:start">
                <div style="width:30px;height:10px"></div>
            </div>
            <div id="b" style="flex:0 0 40px;aspect-ratio:1;align-self:start"><div id="b1" style="height:50%"></div></div>
            <div id="d" style="flex:none;height:20px;aspect-ratio:1;align-self:start"><i class="w"></i><i class="w"></i></div>
        </div>
        <div style="float:left;height:1px;display:flex;flex-direction:column">
            <div id="c" style="min-width:25px;aspect-ratio:1"><div style="height:90px"></div></div>
        </div>"#,
        &[
            ("a", [0., 0., 20., 20.]),
            ("b", [0., 20., 40., 40.]),
            ("b1", [0., 20., 40., 20.]),
            ("d", [0., 60., 30., 20.]),
            ("c", [0., 100., 25., 90.]),
        ],
    );
    check(
        r#"<div style="display:flex;width:200px">
            <div id="a" style="flex:0 0 40px;aspect-ratio:1;align-self:start"><div id="a1" style="height:50%"></div></div>
            <div id="b" style="flex:0 0 40px;aspect-ratio:1;align-self:start;min-height:0">
                <div style="height:60px"></div>
            </div>
        </div>"#,
        &[
            ("a", [0., 0., 40., 40.]),
            ("a1", [0., 0., 40., 20.]),
            ("b", [40., 0., 40., 40.]),
        ],
    );
}

#[test]
fn ratio_of_a_flex_item() {
    let content = |size: &str| format!(r#"<div style="{size}"></div>"#);
    check(
        &[
            r#"<div style="display:flex;width:200px"><div id="a" style="aspect-ratio:2">"#,
            &content("width:30px;height:30px"),
            // The items of the second container shrink to 200px
            r#"</div></div><div style="display:flex;width:200px"><div id="b" style="aspect-ratio:1;width:60px">"#,
            &content("width:20px;height:80px"),
            r#"</div><div id="c" style="aspect-ratio:1;height:50px">"#,
            &content("width:80px;height:10px"),
            r#"</div><div style="flex:0 0 70px"></div></div>
            <div style="display:flex;width:0;height:100px"><div id="d" style="aspect-ratio:1/2">"#,
            &content("width:100px"),
            r#"</div></div><div style="display:flex;width:1px"><div id="e"
                style="aspect-ratio:8;height:25px;padding:15px 0 0 10px;box-sizing:border-box">"#,
            r#"</div></div><div style="display:flex;flex-direction:column;width:200px;height:50px">
                <div id="g" style="flex:1;aspect-ratio:1;align-self:center"></div>
            </div><div style="display:flex;flex-direction:column;float:left">
                <div id="h" style="min-height:40px;aspect-ratio:1/2;padding:0 10px"></div>
            </div><div style="display:flex;flex-direction:column;float:left">
                <div id="i" style="aspect-ratio:1"><div style="width:30px;height:10px"></div></div>
            </div>"#,
        ]
        .concat(),
        &[
            ("a", [0., 0., 30., 30.]),
            ("b", [0., 30., 50., 80.]),
            ("c", [50., 30., 80., 50.]),
            ("d", [0., 110., 100., 100.]),
            ("e", [0., 210., 200., 25.]),
            ("g", [75., 235., 50., 50.]),
            ("h", [0., 285., 40., 40.]),
            ("i", [40., 285., 30., 30.]),
        ],
    );
}

#[test]
fn auto_margins_of_an_item_that_does_not_fit() {
    check(
        r#"<div style="display:flex;height:50px;margin:50px 0">
            <div id="a" style="width:40px;height:80px;margin-top:auto"></div>
            <div id="b" style="width:40px;height:80px;margin:auto 0"></div>
        </div>
        <div style="display:flex;flex-direction:column;width:20px;margin-left:100px">
            <div id="c" style="flex:none;width:40px;height:10px;margin-left:auto"></div>
        </div>
        <div style="display:flex;flex-direction:column;width:20px;margin-left:100px;direction:rtl">
            <div id="d" style="flex:none;width:40px;height:10px;margin-right:auto"></div>
        </div>
        <div style="display:grid;grid-template:50px 50px/50px 50px;margin-left:100px">
            <div id="e" style="width:100px;height:100px;margin-left:auto;margin-top:auto;place-self:unsafe end"></div>
        </div>
        <div style="display:grid;grid-template:50px/50px;width:50px;margin-left:100px;direction:rtl">
            <div id="g" style="width:100px;margin-left:auto;justify-self:center"></div>
            <div id="h" style="width:20px;margin-left:auto;justify-self:end"></div>
        </div>"#,
        &[
            ("a", [0., 50., 40., 80.]),
            ("b", [40., 50., 40., 80.]),
            ("c", [100., 150., 40., 10.]),
            ("d", [80., 160., 40., 10.]),
            ("e", [100., 170., 100., 100.]),
            ("g", [50., 270., 100., 50.]),
            ("h", [130., 320., 20., 0.]),
        ],
    );
}

#[test]
fn space_between_overflows_at_the_flex_end_side() {
    let html = |style: &str| {
        format!(
            r#"<div style="display:flex;width:10px;height:10px;margin-left:50px;{style}">
                <div id="a" style="flex:none;width:20px;height:20px"></div>
            </div>"#
        )
    };
    let row = "justify-content:space-between;flex-direction:row-reverse";
    check(&html(row), &[("a", [40., 0., 20., 20.])]);
    let row = "justify-content:space-around;flex-direction:row-reverse";
    check(&html(row), &[("a", [50., 0., 20., 20.])]);
    let lines = "margin-top:30px;align-content:space-between;flex-wrap:wrap-reverse";
    check(&html(lines), &[("a", [50., 20., 20., 20.])]);
}

#[test]
fn tables_are_not_smaller_than_their_content() {
    let table = |id: &str, style: &str| {
        format!(
            r#"<div style="display:flex;width:50px"><div id="{id}" style="display:table;{style}">
                <div style="width:100px;height:20px"></div>
            </div></div>"#
        )
    };
    check(
        &[
            table("a", "min-width:0;border:10px solid"),
            table("b", "min-width:30px;padding:10px"),
            table("c", "width:20px"),
        ]
        .concat(),
        &[
            ("a", [0., 0., 120., 40.]),
            ("b", [0., 40., 120., 40.]),
            ("c", [0., 80., 100., 20.]),
        ],
    );
}

#[test]
fn width_of_a_table_is_not_its_minimum() {
    // The columns are 50px to 100px wide
    let table = |id: &str, container: u32, style: &str, caption: &str| {
        format!(
            r#"<div style="display:flex;width:{container}px;height:20px"><table id="{id}" style="{style}">{caption}
                <tr><td><i></i> <i></i></td></tr></table><b style="flex:none;width:5px"></b></div>"#
        )
    };
    let caption = r#"<caption style="width:60px"></caption>"#;
    check(
        &[
            "<style>table { border-spacing: 0; font-size: 0 } td { padding: 0 }
            i { display: inline-block; width: 50px; height: 10px }</style>",
            &table("a", 80, "width:300px", ""),
            &table("b", 80, "width:300px;max-width:stretch", ""),
            &table("c", 30, "width:300px;max-width:stretch", ""),
            &table("d", 80, "width:300px;max-width:20px", ""),
            &table("e", 30, "width:60px;max-width:stretch", ""),
            &table("g", 80, "width:300px;max-width:stretch;flex:none", ""),
            &table("h", 80, "width:300px;flex-basis:0", ""),
            &table("k", 30, "width:300px", caption),
        ]
        .concat(),
        &[
            ("a", [0., 0., 75., 20.]),
            ("b", [0., 20., 75., 20.]),
            ("c", [0., 40., 50., 20.]),
            ("d", [0., 60., 50., 20.]),
            ("e", [0., 80., 50., 20.]),
            ("g", [0., 100., 80., 20.]),
            ("h", [0., 120., 50., 20.]),
            ("k", [0., 140., 60., 20.]),
        ],
    );
}

#[test]
fn checkboxes_and_radio_buttons_stretch() {
    check(
        r#"<style>input { margin: 0 }</style>
        <div style="display:flex;width:50px;height:50px"><input id="a" type="checkbox" style="width:100%"></div>
        <div style="display:flex;flex-direction:column;width:50px;height:50px">
            <input id="b" type="radio" style="height:100%">
        </div>
        <div style="display:grid;width:50px;height:50px"><input id="c" type="radio"></div>
        <div style="display:flex;width:50px;height:50px;align-items:center"><input id="d" type="radio"></div>
        <input id="e" type="checkbox" style="display:block">
        <div style="width:50px"><input id="g" type="checkbox" style="display:block;width:30px"></div>"#,
        &[
            ("a", [0., 0., 50., 50.]),
            ("b", [0., 50., 50., 50.]),
            ("c", [0., 100., 50., 50.]),
            // From here on the sizes are ours: Chrome has 13px instead of 18px and 20px
            ("d", [0., 166., 18., 18.]),
            ("e", [0., 200., 20., 20.]),
            ("g", [0., 220., 30., 20.]),
        ],
    );
}

/// Text on both sides of something without a box is one item (css-flexbox-1 §4)
#[test]
fn nothing_without_a_box_splits_a_text_item() {
    let x_of_b = |container: &str, text: &str| {
        page(&format!(
            r#"<style>body {{ font: 20px/20px monospace }} s {{ display: none }}</style>
            <div style="width:400px;{container}">{text}<b id="b">e</b></div>"#
        ))
        .layout_rect("#b")
        .x
    };
    let flex = "display:flex";
    let grid = "display:grid;grid-template-columns:auto auto auto;justify-content:start";
    for container in [flex, grid] {
        let wanted = x_of_b(container, "ab cd");
        for text in [
            "ab <s>x</s>cd",
            "ab<s>x</s> cd",
            "ab<s>x</s> <s>x</s>cd",
            "ab<!-- x --> <!-- x -->cd",
            r#"<span style="display:contents">ab<s>x</s> <s>x</s>cd</span>"#,
        ] {
            assert_eq!(x_of_b(container, text), wanted, "{container} {text}");
        }
        assert_eq!(x_of_b(container, "ab<s>x</s> "), x_of_b(container, "ab"));
        assert_eq!(x_of_b(container, "<s>x</s> "), 0.0);
    }

    let html = |display: &str| {
        format!(
            r#"<style>body {{ font: 20px/20px monospace }}</style>
            <div style="display:flex">ab <i id="i" style="{display}">x</i>cd<b id="b">e</b></div>"#
        )
    };
    let mut harness = page(&html("display:none"));
    for display in ["display:block", "display:none", "display:inline"] {
        set_style(&mut harness, "#i", display);
        let fresh = page(&html(display));
        for id in ["#i", "#b"] {
            assert_eq!(
                harness.layout_rect(id).x,
                fresh.layout_rect(id).x,
                "{display}"
            );
            assert_eq!(
                harness.layout_rect(id).width,
                fresh.layout_rect(id).width,
                "{display}"
            );
        }
    }
}

/// Script-driven WPT tests: dynamic-stretch-change, dynamic-grid-within-flexbox, flexbox-dyn-resize-001,
/// order-dynamic, grid-with-content-dynamic-display-001, table-grid-item-dynamic-002 and chrome-bug-001
#[test]
fn style_changes_of_items_and_containers() {
    let changes: &[(&str, &str, &str, &[(&str, [f32; 4])])] = &[
        (
            r#"<div id="t" style="display:flex;width:100px;height:200px"><div id="a" style="display:flex;flex-grow:1;min-height:100px"><div id="b" style="flex:1"></div></div></div>"#,
            "#t",
            "display:flex;width:100px;height:200px;align-items:start",
            &[("a", [0., 0., 100., 100.]), ("b", [0., 0., 100., 100.])],
        ),
        (
            r#"<div id="t" style="display:flex;width:100px;height:200px"><div id="a" style="display:grid;flex-grow:1;min-height:100px"><div id="b"></div></div></div>"#,
            "#t",
            "display:flex;width:100px;height:200px;align-items:start",
            &[("a", [0., 0., 100., 100.]), ("b", [0., 0., 100., 100.])],
        ),
        (
            r#"<div style="display:flex;width:100px"><div id="t"><p></p><p></p></div><div id="a"><p></p><p></p></div></div>"#,
            "#t",
            "flex:0 0 85px",
            &[("t", [0., 0., 85., 20.]), ("a", [85., 0., 15., 20.])],
        ),
        (
            r#"<div style="display:flex"><div id="t" style="width:20px;height:20px"></div><div id="a" style="width:30px;height:20px"></div></div>"#,
            "#t",
            "width:20px;height:20px;order:1",
            &[("t", [30., 0., 20., 20.]), ("a", [0., 0., 30., 20.])],
        ),
        (
            r#"<div style="display:grid;width:100px;grid-template-rows:auto auto"><div id="a"><div><div id="t" style="display:none;height:70px"></div></div></div><div id="b" style="height:10px"></div></div>"#,
            "#t",
            "display:block;height:70px",
            &[
                ("a", [0., 0., 100., 70.]),
                ("t", [0., 0., 100., 70.]),
                ("b", [0., 70., 100., 10.]),
            ],
        ),
        (
            r#"<div id="a" style="display:grid"><table id="t" style="min-height:500px;border-spacing:0"><tr><td style="padding:0"><div style="width:50px;height:20px"></div></td></tr></table></div>"#,
            "#t",
            "min-height:100px;border-spacing:0",
            &[("a", [0., 0., 800., 100.])],
        ),
        (
            r#"<div id="t" style="display:grid;grid-template-columns:repeat(auto-fit,50px);position:relative;top:10px"><div id="a" style="width:100px;height:100px"></div></div>"#,
            "#t",
            "display:grid;grid-template-columns:repeat(auto-fit,50px);position:relative;top:0",
            &[("a", [0., 0., 100., 100.])],
        ),
    ];
    let css = "<style>p { display: inline-block; width: 10px; height: 10px; margin: 0 }</style>";
    for (body, selector, style, expected) in changes {
        let mut harness = page(&format!("{css}{body}"));
        set_style(&mut harness, selector, style);
        for (id, wanted) in *expected {
            let rect = harness.layout_rect(&format!("#{id}"));
            assert_eq!(
                [rect.x, rect.y, rect.width, rect.height],
                *wanted,
                "#{id} in {body}"
            );
        }
    }
}

/// The keywords of an input's `type` are ASCII case-insensitive
#[test]
fn input_types_ignore_the_case() {
    let html = |kinds: [&str; 5]| {
        let [checkbox, radio, hidden, submit, password] = kinds;
        format!(
            r#"<div style="display:flex;height:50px"><input id="a" type="{checkbox}"><input id="b" type="{radio}" checked></div>
            <div style="display:flex;align-items:center;height:40px"><input id="c" type="{checkbox}" style="margin:0"></div>
            <input id="d" type="{checkbox}"><input id="e" type="{radio}">
            <div style="font:16px/20px monospace">a<input type="{hidden}">b<i id="g" style="display:inline-block;width:5px"></i></div>
            <input id="h" type="{submit}" value="xx"><input id="i" type="{password}">"#
        )
    };
    let mut upper = page(&html(["CHECKBOX", "Radio", "HIDDEN", "SUBMIT", "PassWord"]));
    let mut lower = page(&html(["checkbox", "radio", "hidden", "submit", "password"]));
    for id in ["#a", "#b", "#c", "#d", "#e", "#g", "#h", "#i"] {
        let [upper, lower] = [&upper, &lower].map(|harness| {
            let rect = harness.layout_rect(id);
            [rect.x, rect.y, rect.width, rect.height]
        });
        assert_eq!(upper, lower, "{id}");
        assert!(id == "#g" || lower[2] * lower[3] > 0.0, "{id} {lower:?}");
    }
    for harness in [&mut upper, &mut lower] {
        let checked = |harness: &Harness| {
            ["#c", "#b"].map(|id| {
                let node = harness.node(id);
                let doc = harness.base();
                let element = doc.get_node(node).unwrap().element_data().unwrap();
                element.checkbox_input_checked()
            })
        };
        assert_eq!(checked(harness), [Some(false), Some(true)]);
        harness.click("#c");
        assert_eq!(checked(harness), [Some(true), Some(true)]);
    }
}

/// An element without a box does not split a run of table parts (CSS 2.1 §17.2.1)
#[test]
fn hidden_siblings_of_inline_table_parts() {
    let style = "<style>b { display: table-cell; width: 20px; height: 20px; padding: 0 }
        em { display: inline-block; width: 10px; height: 10px } s { display: none }</style>";
    let boxes = |harness: &Harness| {
        ["#a", "#b", "#c"].map(|id| {
            let rect = harness.layout_rect(id);
            [rect.x, rect.y, rect.width, rect.height]
        })
    };
    let html = |gap: &str| {
        format!(r#"{style}<span><b id="a"></b>{gap}<b id="b"></b><em id="c"></em></span>"#)
    };
    for gap in [
        "<i hidden></i>",
        "<s></s> <s></s>",
        " <!-- x --><s><u>x</u></s> ",
        r#"<input type="hidden">"#,
        r#"<input type="HIDDEN">"#,
        "<br hidden>",
        "<img hidden>",
    ] {
        let harness = page(&html(gap));
        let wanted = [
            [0., 0., 20., 20.],
            [20., 0., 20., 20.],
            [40., 10., 10., 10.],
        ];
        assert_eq!(boxes(&harness), wanted, "{gap}");
    }
    // Hidden elements at the end of the run
    let harness = page(&format!(
        r#"{style}<span><s></s><b id="a"></b><b id="b"></b><s></s> <s></s><em id="c"></em></span>"#
    ));
    assert_eq!(boxes(&harness)[1][0], 20.0);

    let mut harness = page(&html(r#"<i id="i" style="display:none">x</i>"#));
    for display in [
        "display:inline",
        "display:none",
        "display:table-cell",
        "display:none",
    ] {
        set_style(&mut harness, "#i", display);
        let fresh = page(&html(&format!(r#"<i id="i" style="{display}">x</i>"#)));
        assert_eq!(boxes(&harness), boxes(&fresh), "{display}");
    }
}

/// A small generator, so that the documents are the same in every run
struct Random(u32);
impl Random {
    fn pick<'a>(&mut self, options: &[&'a str]) -> &'a str {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        options[(self.0 >> 16) as usize % options.len()]
    }
}

fn random_style(random: &mut Random) -> String {
    [
        random.pick(&[
            "",
            "",
            "display:flex;",
            "display:flex;",
            "display:grid;",
            "display:inline-flex;",
        ]),
        random.pick(&[
            "",
            "",
            "flex-direction:column;",
            "flex-direction:row-reverse;",
        ]),
        random.pick(&["", "", "", "flex-wrap:wrap;"]),
        random.pick(&["", "", "", "visibility:collapse;", "visibility:visible;"]),
        random.pick(&["", "", "aspect-ratio:2;", "aspect-ratio:1/2;"]),
        random.pick(&[
            "",
            "",
            "width:50%;",
            "width:40px;",
            "max-width:70px;",
            "min-width:30px;",
        ]),
        random.pick(&[
            "",
            "",
            "height:50%;",
            "height:40px;",
            "max-height:30px;",
            "min-height:30px;",
        ]),
        random.pick(&[
            "",
            "",
            "padding:5%;",
            "padding:3px;box-sizing:border-box;",
            "margin:auto;",
        ]),
        random.pick(&["", "", "flex:1;", "flex:none;", "flex:0 1 30px;"]),
        random.pick(&["", "", "gap:10%;", "gap:calc(3px + 5%);"]),
        random.pick(&[
            "",
            "",
            "",
            "align-items:center;",
            "align-items:baseline;",
            "direction:rtl;",
        ]),
    ]
    .concat()
}

#[test]
fn a_change_gives_the_layout_of_a_fresh_document() {
    const COUNT: usize = 9;
    let html = |styles: &[String]| {
        // 0 [1 [2 3 [4]] 5 [6 7] 8]
        let mut html = String::new();
        for (index, style) in styles.iter().enumerate() {
            write!(html, r#"<div id="n{index}" style="{style}">"#).unwrap();
            if [2, 4, 7, 8].contains(&index) {
                html += r#"<div style="width:25px;height:15px"></div>"#;
            }
            html += &"</div>".repeat([0, 0, 1, 0, 3, 0, 1, 2, 2][index]);
        }
        html
    };
    let boxes = |harness: &Harness| -> Vec<[f32; 4]> {
        (0..COUNT)
            .map(|index| {
                let rect = harness.layout_rect(&format!("#n{index}"));
                [rect.x, rect.y, rect.width, rect.height]
            })
            .collect()
    };
    let mut random = Random(1);
    for _ in 0..60 {
        let mut styles: Vec<String> = (0..COUNT).map(|_| random_style(&mut random)).collect();
        let mut harness = page(&html(&styles));
        for step in 0..6 {
            let index = random.pick(&["0", "1", "2", "3", "4", "5", "6", "7", "8"]);
            let style = random_style(&mut random);
            set_style(&mut harness, &format!("#n{index}"), &style);
            styles[index.parse::<usize>().unwrap()] = style;
            let width = if step < 3 { 800 } else { 300 };
            harness.set_viewport_size(width, 600);
            harness.pump();
            let mut fresh = page(&html(&styles));
            fresh.set_viewport_size(width, 600);
            fresh.pump();
            assert_eq!(boxes(&harness), boxes(&fresh), "{}", html(&styles));
        }
    }
}

#[test]
fn nested_containers_stay_fast() {
    for (outer, inner) in [
        ("display:flex;aspect-ratio:2", ""),
        ("display:grid;aspect-ratio:2", ""),
        ("aspect-ratio:2", ""),
        ("display:flex;aspect-ratio:2;float:left", ""),
        ("display:flex", "aspect-ratio:2"),
        ("display:flex;flex-direction:column", "aspect-ratio:2"),
        (
            "display:flex;flex-direction:column;align-items:center",
            "aspect-ratio:2",
        ),
        ("display:flex;flex-flow:column wrap;float:left", ""),
        ("display:inline-flex", "padding:1%"),
        (
            "display:flex;flex-direction:column;align-items:start",
            "margin:1%",
        ),
        ("display:flex;gap:calc(1px + 1%)", "flex:1;max-width:90%"),
        ("display:grid;gap:calc(1px + 1%)", "margin:auto"),
        ("display:flex", "display:table;min-width:0"),
    ] {
        let mut html = String::new();
        for _ in 0..25 {
            write!(html, r#"<div style="{outer}"><i></i><div style="{inner}">"#).unwrap();
        }
        html += r#"<div style="width:10px;height:10px"></div>"#;
        let start = Instant::now();
        page(&html);
        let time = start.elapsed();
        println!("{outer:?} {inner:?} {time:?}");
        assert!(time < Duration::from_secs(5), "{outer} {inner}: {time:?}");
    }
}
