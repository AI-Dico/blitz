//! Sizing keywords in `min-width`, `max-width`, `min-height` and `max-height` of flex and grid items
//! (css-flexbox-1 §4.5 and §9, css-grid-1 §6 and §11). The sizes are those that Chrome gives.

use blitz_dom::{QualName, local_name, ns};
use blitz_test_harness::Harness;

/// `.words` is 50px wide and 20px tall at its min-content width, and 100px wide and 10px tall at its
/// max-content width
const STYLE: &str = "<style>
    body { margin: 0 }
    .words { font-size: 0; line-height: 0 }
    .words::before, .words::after { content: ''; display: inline-block; width: 50px; height: 10px }
    .block { width: 60px; height: 40px }
    .none > * { flex: none }
    table { border-spacing: 0 }
    td { padding: 0 }
</style>";

fn page(html: &str) -> Harness<blitz_html::HtmlDocument> {
    Harness::from_html(&format!("<!DOCTYPE html>{STYLE}<body>{html}"))
}

/// The wrong sizes among the elements with a `size` attribute, which is the wanted width and height
fn wrong_sizes(html: &str) -> Vec<String> {
    let harness = page(html);
    let elements = harness.query_all("[size]");
    assert!(!elements.is_empty(), "{html}");
    let mut wrong = Vec::new();
    for (index, id) in elements.into_iter().enumerate() {
        let rect = harness.layout_rect_of(id);
        let base = harness.base();
        let node = base.get_node(id).unwrap();
        let wanted = node.attr(local_name!("size")).unwrap().to_string();
        let got = format!("{} {}", rect.width, rect.height);
        if wanted != got {
            wrong.push(format!("#{index} is {got}, not {wanted}, in {html}"));
        }
    }
    wrong
}

#[track_caller]
fn check(pages: &[&str]) {
    let wrong: Vec<_> = pages.iter().flat_map(|html| wrong_sizes(html)).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Each case is the style of an item and its size in each of the containers
#[track_caller]
fn check_containers(containers: &[(&str, &str)], cases: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (css, sizes) in cases {
        for (&(before, after), size) in containers.iter().zip(sizes.split(", ")) {
            wrong.extend(wrong_sizes(&format!(
                r#"{before}<div size="{size}" class="words" style="{css}"> </div>{after}"#
            )));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const DEFINITE_CONTAINERS: &[(&str, &str)] = &[
    (
        "<div class='none' style='display:flex;width:80px;height:60px'>",
        "</div>",
    ),
    (
        "<div style='display:flex;width:80px;height:60px'>",
        "</div>",
    ),
    (
        "<div style='display:flex;flex-direction:column;width:80px;height:60px'>",
        "</div>",
    ),
    (
        "<div style='display:flex;flex-direction:column;width:80px;height:60px;align-items:start'>",
        "</div>",
    ),
    (
        "<div style='display:grid;width:80px;height:60px'>",
        "</div>",
    ),
    (
        "<div style='display:grid;width:80px;height:60px;place-items:start'>",
        "</div>",
    ),
];
const DEFINITE: &[(&str, &str)] = &[
    (
        "width:10px;min-width:min-content",
        "50 60, 50 60, 50 20, 50 20, 50 60, 50 20",
    ),
    (
        "width:10px;min-width:max-content",
        "100 60, 100 60, 100 10, 100 10, 100 60, 100 10",
    ),
    (
        "width:10px;min-width:fit-content",
        "80 60, 80 60, 80 20, 80 20, 80 60, 80 20",
    ),
    (
        "width:10px;min-width:stretch",
        "80 60, 80 60, 80 20, 80 20, 80 60, 80 20",
    ),
    (
        "width:300px;max-width:min-content",
        "50 60, 50 60, 50 20, 50 20, 50 60, 50 20",
    ),
    (
        "width:300px;max-width:max-content",
        "100 60, 80 60, 100 10, 100 10, 100 60, 100 10",
    ),
    (
        "width:300px;max-width:fit-content",
        "80 60, 80 60, 80 20, 80 20, 80 60, 80 20",
    ),
    (
        "width:300px;max-width:stretch",
        "80 60, 80 60, 80 20, 80 20, 300 60, 300 10",
    ),
    (
        "max-width:min-content",
        "50 60, 50 60, 50 20, 50 20, 50 60, 50 20",
    ),
    (
        "min-width:max-content;max-width:20px",
        "100 60, 100 60, 100 10, 100 10, 100 60, 100 10",
    ),
    (
        "width:10px;min-width:70px;max-width:min-content",
        "70 60, 70 60, 70 20, 70 20, 70 60, 70 20",
    ),
    (
        "width:10px;min-width:max-content;max-width:min-content",
        "100 60, 100 60, 100 10, 100 10, 100 60, 100 10",
    ),
    (
        "width:10px;min-width:max-content;padding:0 5px;border:1px solid",
        "112 60, 112 60, 112 12, 112 12, 112 60, 112 12",
    ),
    (
        "width:10px;min-width:max-content;padding:0 5px;box-sizing:border-box",
        "110 60, 110 60, 110 10, 110 10, 110 60, 110 10",
    ),
    (
        "width:10px;min-width:stretch;padding:0 5px;margin:0 10px",
        "60 60, 60 60, 60 20, 60 20, 60 60, 60 20",
    ),
    (
        "height:0;min-height:min-content",
        "100 10, 80 20, 80 20, 80 20, 80 20, 80 20",
    ),
    (
        "height:0;min-height:max-content",
        "100 10, 80 20, 80 20, 80 20, 80 20, 80 20",
    ),
    (
        "height:0;min-height:fit-content",
        "100 10, 80 20, 80 20, 80 20, 80 20, 80 20",
    ),
    (
        "height:0;min-height:stretch",
        "100 60, 80 60, 80 60, 80 60, 80 60, 80 60",
    ),
    (
        "height:300px;max-height:min-content",
        "100 10, 80 20, 80 20, 80 20, 80 20, 80 20",
    ),
    (
        "height:300px;max-height:fit-content",
        "100 10, 80 20, 80 20, 80 20, 80 20, 80 20",
    ),
    (
        "height:300px;max-height:stretch",
        "100 60, 80 60, 80 60, 80 60, 80 300, 80 300",
    ),
    (
        "height:0;min-height:max-content;max-height:5px",
        "100 10, 80 20, 80 20, 80 20, 80 20, 80 20",
    ),
    (
        "min-height:max-content;max-height:5px",
        "100 10, 80 20, 80 20, 80 20, 80 20, 80 20",
    ),
    (
        "height:0;min-height:30px;max-height:max-content",
        "100 30, 80 30, 80 30, 80 30, 80 30, 80 30",
    ),
    (
        "height:0;min-height:stretch;margin:5px 0;padding:2px 0",
        "100 50, 80 50, 80 50, 80 50, 80 50, 80 50",
    ),
    (
        "max-height:min-content",
        "100 10, 80 20, 80 20, 80 20, 80 20, 80 20",
    ),
    (
        "min-height:stretch",
        "100 60, 80 60, 80 60, 80 60, 80 60, 80 60",
    ),
    (
        "width:60px;height:0;min-height:max-content",
        "60 20, 60 20, 60 20, 60 20, 60 20, 60 20",
    ),
];

#[test]
fn items_in_a_definite_container() {
    check_containers(DEFINITE_CONTAINERS, DEFINITE);
}

const INDEFINITE_CONTAINERS: &[(&str, &str)] = &[
    (
        "<div class='none' style='display:flex;width:80px;align-items:start'>",
        "<div class='block'></div></div>",
    ),
    (
        "<div class='none' style='display:flex;width:80px'>",
        "<div class='block'></div></div>",
    ),
    (
        "<div style='display:flex;flex-direction:column;width:80px'>",
        "<div class='block'></div></div>",
    ),
    (
        "<div style='display:grid;width:80px'>",
        "<div class='block'></div></div>",
    ),
];
const INDEFINITE: &[(&str, &str)] = &[
    (
        "height:0;min-height:min-content",
        "100 10, 100 10, 80 20, 80 20",
    ),
    (
        "height:0;min-height:max-content",
        "100 10, 100 10, 80 20, 80 20",
    ),
    (
        "height:0;min-height:fit-content",
        "100 10, 100 10, 80 20, 80 20",
    ),
    ("height:0;min-height:stretch", "100 40, 100 40, 80 0, 80 0"),
    (
        "height:300px;max-height:min-content",
        "100 10, 100 10, 80 20, 80 20",
    ),
    (
        "height:300px;max-height:fit-content",
        "100 10, 100 10, 80 20, 80 20",
    ),
    (
        "height:300px;max-height:stretch",
        "100 300, 100 300, 80 300, 80 300",
    ),
    (
        "height:0;min-height:max-content;max-height:5px",
        "100 10, 100 10, 80 20, 80 20",
    ),
    (
        "min-height:max-content;max-height:5px",
        "100 10, 100 10, 80 20, 80 20",
    ),
    (
        "height:0;min-height:30px;max-height:max-content",
        "100 30, 100 30, 80 30, 80 30",
    ),
    (
        "height:0;min-height:stretch;margin:5px 0;padding:2px 0",
        "100 30, 100 30, 80 4, 80 4",
    ),
    ("max-height:min-content", "100 10, 100 10, 80 20, 80 20"),
    ("min-height:stretch", "100 40, 100 40, 80 20, 80 20"),
    (
        "width:60px;height:0;min-height:max-content",
        "60 20, 60 20, 60 20, 60 20",
    ),
];

#[test]
fn items_in_a_container_of_automatic_height() {
    check_containers(INDEFINITE_CONTAINERS, INDEFINITE);
}

#[test]
fn flex_layout() {
    check(&[
        r#"<div size="110 40" style="display:inline-flex"><div size="50 40" class="words" style="max-width:min-content"> </div><div class="block"></div></div>"#,
        r#"<div size="100 10" style="display:inline-flex"><div size="100 10" class="words" style="width:0;min-width:max-content"> </div></div>"#,
        r#"<div size="100 40" style="display:inline-flex;flex-direction:column"><div size="100 10" class="words" style="width:0;min-width:max-content"> </div><div size="50 20" class="words" style="width:300px;max-width:min-content"> </div><div size="100 10" style="width:0;height:10px;min-width:stretch"></div></div>"#,
        r#"<div style="display:flex;width:300px"><div size="50 20" class="words" style="flex:1;max-width:min-content"> </div><div size="250 20" class="words" style="flex:1"> </div></div>"#,
        r#"<div style="display:flex;width:300px;flex-direction:row-reverse"><div size="50 20" class="words" style="flex:1;max-width:min-content"> </div><div size="250 20" class="words" style="flex:1"> </div></div>"#,
        r#"<div style="display:flex;width:100px"><div size="100 10" class="words" style="flex:1 1 200px;min-width:max-content"> </div><div size="0 10" style="flex:1 1 200px;min-width:0"></div></div>"#,
        r#"<div style="display:flex;flex-direction:column;height:100px;width:60px"><div size="60 20" class="words" style="flex:1 1 0px;max-height:min-content"> </div><div size="60 80" style="flex:1 1 0px"></div></div>"#,
        r#"<div style="display:flex;flex-direction:column-reverse;height:30px;width:60px"><div size="60 20" class="words" style="flex:1 1 100px;min-height:min-content"> </div><div size="60 10" style="flex:1 1 100px;min-height:0"></div></div>"#,
        r#"<div style="display:flex;flex-direction:column;height:30px;width:60px"><div size="60 20" class="words" style="flex:1 1 100px;min-height:min-content;overflow:hidden"> </div><div size="60 10" style="flex:1 1 100px;min-height:0"></div></div>"#,
        r#"<div size="120 30" style="display:flex;flex-wrap:wrap;width:120px"><div size="100 10" class="words" style="width:10px;min-width:max-content"> </div><div size="50 20" class="words" style="width:200px;max-width:min-content"> </div><div size="50 20" class="words" style="width:200px;max-width:min-content"> </div></div>"#,
        r#"<div style="display:flex;flex-wrap:wrap;width:100px;height:300px;align-content:start"><div size="60 300" style="width:60px;height:0;min-height:stretch"></div><div size="40 50" style="width:40px;height:50px"></div><div size="60 300" style="width:60px;height:500px;max-height:stretch"></div></div>"#,
        r#"<div size="100 130" style="display:flex;flex-wrap:wrap;width:100px"><div size="60 50" style="width:60px;height:0;min-height:stretch"></div><div size="40 50" style="width:40px;height:50px"></div><div size="60 80" style="width:60px;height:80px;max-height:stretch"></div></div>"#,
        r#"<div style="display:flex;height:300px"><div size="50 200" style="width:50px;height:100px;min-height:min-content"><div size="50 50" style="height:50%"></div><div style="height:150px"></div></div></div>"#,
        r#"<div style="display:flex;height:300px"><div size="50 70" style="width:50px;height:100px;max-height:min-content"><div size="50 50" style="height:50%"></div><div style="height:20px"></div></div></div>"#,
        r#"<div style="display:flex;height:300px"><div size="50 290" style="width:50px;height:0;min-height:stretch;margin:5px"><div size="50 145" style="height:50%"></div></div></div>"#,
        r#"<div style="display:flex;flex-direction:column;height:300px"><div size="50 150" style="height:100px;min-height:min-content;width:50px"><div size="50 75" style="height:50%"></div><div style="height:150px"></div></div></div>"#,
        r#"<div style="display:flex;flex-direction:column;height:300px"><div size="50 20" style="height:100px;max-height:min-content;width:50px"><div size="50 10" style="height:50%"></div><div style="height:20px"></div></div></div>"#,
        r#"<div style="display:flex;flex-direction:column"><div size="50 150" style="height:100px;min-height:min-content;width:50px"><div size="50 75" style="height:50%"></div><div style="height:150px"></div></div></div>"#,
        r#"<div style="display:flex;flex-direction:column"><div size="50 20" style="height:100px;max-height:min-content;width:50px"><div size="50 10" style="height:50%"></div><div style="height:20px"></div></div></div>"#,
        r#"<div style="display:flex;flex-direction:column;height:300px"><div size="50 300" style="min-height:stretch;width:50px"><div size="50 150" style="height:50%"></div></div></div>"#,
        r#"<div style="display:flex;width:200px"><div size="50 20" class="words" style="width:200px;max-width:min-content;margin:0 auto"> </div></div>"#,
        r#"<div style="display:flex;width:300px;align-items:start"><div size="100 50" class="words" style="width:200px;max-width:max-content;aspect-ratio:2/1"> </div></div>"#,
        r#"<div style="display:flex;width:300px;height:80px;align-items:start"><div size="80 80" style="height:0;min-height:stretch;aspect-ratio:1/1"></div></div>"#,
        r#"<div style="display:flex;width:300px;height:80px;align-items:start"><div size="80 80" style="height:200px;max-height:stretch;aspect-ratio:1/1"></div></div>"#,
        r#"<div style="display:flex;width:300px;flex-direction:column;align-items:start"><div size="100 50" class="words" style="width:200px;max-width:max-content;aspect-ratio:2/1"> </div></div>"#,
        r#"<div style="display:flex;width:80px"><div size="50 10" style="display:flex;width:300px;max-width:min-content"><div size="100 10" class="words" style="flex:none"> </div></div></div>"#,
        r#"<div style="display:flex;width:80px;align-items:start"><div size="80 20" style="display:grid;height:0;min-height:max-content"><div size="80 20" class="words"> </div></div></div>"#,
    ]);
}

#[test]
fn more_flex_layout() {
    check(&[
        r#"<div dir="rtl" style="display:flex;width:80px"><div size="100 10" class="words" style="width:10px;min-width:max-content;flex:none"> </div></div>"#,
        r#"<div style="display:flex;height:80px"><div size="20 80" style="height:0;min-height:stretch;width:20px;align-self:center"></div><div size="20 40" style="height:0;min-height:50%;width:20px;align-self:center"></div></div>"#,
        r#"<div size="800 50" style="display:flex;max-height:50px"><div size="20 50" style="height:0;min-height:stretch;width:20px"></div><div size="20 200" style="height:200px;width:20px"></div><div size="20 50" style="height:200px;width:20px;max-height:stretch"></div></div>"#,
        r#"<div style="display:flex;flex-direction:column;border:solid cyan;min-height:100px;width:200px"><div size="200 0" style="min-height:stretch;flex-basis:0" class="words"> </div></div>"#,
        r#"<div style="width:200px;display:flex"><div size="100 10" style="display:flex;flex-direction:column;min-width:0;max-width:max-content;width:300px"><div size="100 10" class="words"> </div></div></div>"#,
        r#"<div style="display:flex;width:300px"><div size="120 40" style="display:flex;flex-wrap:wrap;max-width:max-content;flex:1"><div class="block"></div><div class="block"></div></div></div>"#,
        r#"<div style="display:flex;width:300px"><div size="60 80" style="display:flex;flex-wrap:wrap;width:0;min-width:min-content"><div class="block"></div><div class="block"></div></div></div>"#,
        r#"<div style="display:flex;flex-direction:column;width:300px"><div size="300 40" style="flex-basis:0;min-height:max-content;display:grid"><div style="overflow:hidden"><div class="block"></div></div></div></div>"#,
        r#"<div style="display:flex;width:300px"><div size="160 10" style="width:100px;box-sizing:border-box;padding:0 10%;min-width:max-content"><div class="words"> </div></div></div>"#,
    ]);
}

#[test]
fn limits_next_to_other_sizes() {
    check(&[
        r#"<div style="display:grid;width:100px;height:200px"><div size="100 50" style="width:10px;min-width:stretch;aspect-ratio:2/1"></div></div>"#,
        r#"<div style="display:grid;width:100px;height:200px"><div size="100 200" style="width:10px;min-width:stretch;aspect-ratio:2/1;align-self:stretch"></div></div>"#,
        r#"<div style="display:flex;flex-direction:column;width:110px"><div size="110 20" class="words" style="padding:0 10%;height:0;min-height:min-content"> </div></div>"#,
        r#"<div style="display:flex;flex-direction:column;width:80px"><div size="80 40" style="min-height:min-content;max-height:5px"><div class="block"></div></div><div size="60 40" style="display:flex;min-width:max-content;max-width:20px;width:0"><div class="block" style="flex:none"></div></div></div>"#,
        r#"<div style="display:flex;width:300px"><div size="150 10" style="flex:1 1 auto;min-width:120px;max-height:max-content;font-size:0"><i style="display:inline-block;width:60px;height:10px"></i></div><div size="150 40" style="flex:1 1 auto"><div class="block"></div></div></div>"#,
        r#"<div style="width:300px"><div size="160 10" class="words" style="width:10px;padding:0 10%;min-width:max-content"> </div></div>"#,
        r#"<div style="width:110px"><div size="110 20" class="words" style="width:10px;padding:0 10%;min-width:fit-content"> </div></div>"#,
        r#"<div style="display:flex;width:110px"><div size="110 20" class="words" style="width:10px;padding:0 10%;min-width:fit-content"> </div></div>"#,
        r#"<div style="display:grid;width:110px"><div size="110 20" class="words" style="width:10px;padding:0 10%;min-width:fit-content"> </div></div>"#,
        r#"<div style="display:flex;flex-wrap:wrap;width:200px;height:100px"><div size="20 150" style="width:20px;height:0;min-height:stretch"></div><div size="20 150" style="width:20px;height:150px"></div></div>"#,
        r#"<div style="display:flex;width:300px;align-items:start"><div size="80 80" class="words" style="width:10px;min-width:min-content;min-height:80px;aspect-ratio:1/1"> </div></div>"#,
        r#"<div style="display:grid;width:300px;align-items:start"><div size="100 50" class="words" style="width:200px;max-width:max-content;aspect-ratio:2/1;align-self:stretch"> </div></div>"#,
        r#"<div size="100 50" style="display:inline-grid;grid-template-rows:auto"><div size="100 50" class="words" style="width:200px;max-width:max-content;aspect-ratio:2/1"> </div></div>"#,
        r#"<div size="110 10" style="display:inline-grid"><div size="100 10" class="words" style="width:200px;min-width:max-content;max-width:50px;margin:0 5px"> </div></div>"#,
        r##"<style>.flexbox{display:flex}.column{flex-direction:column}.flex-one{flex:1}.container{height:80px}.inner{width:400px;flex:1}.container .flexbox{min-height:min-content}.container > .flexbox{min-height:0}#container2 .flexbox > *{flex-basis:0}#container2 .column > *{flex-basis:auto}</style><div class="container"><div class="flexbox column" style="height:100%"><div class="flexbox flex-one"><div class="flexbox column"><div class="flexbox column flex-one"><div class="inner" size="400 80"></div></div></div></div></div></div><div id="container2" class="container"><div class="flexbox column" style="height:100%"><div class="flexbox flex-one"><div class="flexbox column"><div class="flexbox column flex-one"><div class="inner" size="400 80"></div></div></div></div></div></div>"##,
    ]);
}

#[test]
fn grid_layout() {
    check(&[
        r#"<div size="300 10" style="display:grid;width:300px;grid-template-columns:auto 1fr"><div size="100 10" class="words" style="width:10px;min-width:max-content"> </div><div size="200 10"></div></div>"#,
        r#"<div style="display:grid;width:300px;grid-template-columns:min-content 1fr"><div size="100 10" class="words" style="width:10px;min-width:max-content"> </div><div size="200 10"></div></div>"#,
        r#"<div style="display:grid;width:300px;grid-template-columns:min-content 1fr"><div size="100 10" class="words" style="min-width:max-content"> </div><div size="200 10"></div></div>"#,
        r#"<div style="display:grid;width:300px;grid-template-columns:max-content 1fr"><div size="50 20" class="words" style="max-width:min-content"> </div><div size="250 20"></div></div>"#,
        r#"<div style="display:grid;width:300px;grid-template-columns:max-content 1fr"><div size="100 10" class="words" style="width:200px;max-width:max-content"> </div><div size="200 10"></div></div>"#,
        r#"<div style="display:grid;width:70px;grid-template-columns:auto auto"><div size="100 20" class="words" style="min-width:max-content"> </div><div size="50 20" class="words"> </div></div>"#,
        r#"<div style="display:grid;width:70px;grid-template-columns:auto auto"><div size="10 20" class="words" style="max-width:min-content;min-width:0"> </div><div size="60 20" class="words"> </div></div>"#,
        r#"<div style="display:grid;width:70px;grid-template-columns:auto auto"><div size="50 20" class="words" style="overflow:hidden;min-width:min-content"> </div><div size="50 20" class="words"> </div></div>"#,
        r#"<div style="display:grid;width:70px;grid-template-columns:auto auto"><div size="50 20" class="words" style="min-width:fit-content"> </div><div size="50 20" class="words"> </div></div>"#,
        r#"<div style="display:grid;width:70px;grid-template-columns:auto auto"><div size="10 20" class="words" style="min-width:stretch"> </div><div size="60 20" class="words"> </div></div>"#,
        r#"<div style="display:grid;width:300px;grid-template-columns:auto auto 1fr"><div size="100 10" class="words" style="grid-column:span 2;width:0;min-width:max-content"> </div><div></div><div size="50 0"></div><div size="50 0"></div><div size="200 0"></div></div>"#,
        r#"<div style="display:grid;width:300px;grid-template-columns:min-content max-content 1fr"><div size="100 10" class="words" style="grid-column:span 2;width:200px;max-width:max-content"> </div><div></div><div size="50 0"></div><div size="50 0"></div><div size="200 0"></div></div>"#,
        r#"<div style="display:grid;width:300px;grid-template-columns:minmax(0,1fr) minmax(0,1fr)"><div size="150 20" class="words" style="min-width:max-content"> </div><div size="50 20" class="words" style="max-width:min-content"> </div></div>"#,
        r#"<div style="display:grid;width:300px;grid-template-columns:1fr 1fr"><div size="100 10" class="words" style="width:0;min-width:max-content"> </div><div size="150 10"></div></div>"#,
        r#"<div size="150 20" style="display:inline-grid;grid-template-columns:auto auto"><div size="100 20" class="words" style="width:0;min-width:max-content"> </div><div size="50 20" class="words" style="width:300px;max-width:min-content"> </div></div>"#,
        r#"<div size="200 20" style="display:inline-grid;grid-template-columns:1fr 1fr"><div size="100 20" class="words" style="width:0;min-width:max-content"> </div><div size="50 20" class="words" style="width:300px;max-width:min-content"> </div></div>"#,
        r#"<div size="60 60" style="display:grid;width:60px;grid-template-rows:auto 20px"><div size="60 20" class="words" style="height:0;min-height:min-content"> </div><div size="60 20" style="height:0;min-height:stretch"></div><div size="60 20" class="words" style="height:300px;max-height:max-content"> </div></div>"#,
        r#"<div size="120 20" style="display:grid;width:120px;grid-template-rows:auto auto;grid-template-columns:60px 60px"><div size="60 20" class="words" style="grid-row:span 2;height:0;min-height:min-content"> </div><div size="60 10"></div><div size="60 10"></div></div>"#,
        r#"<div style="display:grid;height:300px;grid-template-rows:300px"><div size="50 200" style="width:50px;height:100px;min-height:min-content"><div size="50 50" style="height:50%"></div><div style="height:150px"></div></div></div>"#,
        r#"<div style="display:grid;height:300px;grid-template-rows:300px"><div size="50 70" style="width:50px;height:100px;max-height:min-content"><div size="50 50" style="height:50%"></div><div style="height:20px"></div></div></div>"#,
        r#"<div style="display:grid;height:300px;grid-template-rows:300px"><div size="50 290" style="width:50px;height:0;min-height:stretch;margin:5px"><div size="50 145" style="height:50%"></div></div></div>"#,
        r#"<div style="display:grid;width:200px"><div size="50 20" class="words" style="width:200px;max-width:min-content;margin:0 auto"> </div></div>"#,
        r#"<div style="display:grid;width:300px;align-items:start"><div size="100 50" class="words" style="width:200px;max-width:max-content;aspect-ratio:2/1"> </div></div>"#,
        r#"<div style="display:grid;width:300px;align-items:start"><div size="100 100" class="words" style="max-width:max-content;aspect-ratio:1/1"> </div></div>"#,
        r#"<div style="display:grid;width:300px;grid:80px/300px;align-items:start"><div size="80 80" style="height:0;min-height:stretch;aspect-ratio:1/1"></div></div>"#,
        r#"<div style="display:grid;grid:80px/300px;place-items:start"><div size="80 80" style="height:200px;max-height:stretch;aspect-ratio:1/1"></div></div>"#,
        r#"<div size="100 100" style="display:inline-grid"><div size="100 100" style="display:grid;grid-row:span 2;min-width:min-content;grid-auto-flow:column;grid-template-rows:subgrid"><div style="height:50px;width:100px"></div><div style="height:50px;width:100px"></div></div></div>"#,
        r#"<div size="300 20" style="display:grid;width:300px;grid-template-columns:auto auto 1fr"><div size="150 20" style="display:grid;grid-column:span 2;grid-template-columns:subgrid"><div size="100 20" class="words" style="width:0;min-width:max-content"> </div><div size="50 20" class="words" style="width:200px;max-width:min-content"> </div></div><div size="150 20"></div></div>"#,
        r#"<div size="300 100" style="display:grid;width:300px;height:100px;justify-items:start;grid-template-columns:200px;grid-template-rows:auto auto"><div size="100 100" style="display:grid;grid-row:span 2;width:0;min-width:max-content;grid-template-rows:subgrid"><div size="100 35" class="words"> </div><div size="60 40" class="block"> </div></div></div>"#,
        r#"<div size="300 60" style="display:grid;width:300px;justify-items:start;grid-template-columns:200px;grid-template-rows:auto auto"><div size="60 60" style="display:grid;grid-row:span 2;width:200px;max-width:min-content;grid-template-rows:subgrid"><div size="60 20" class="words"> </div><div size="60 40" class="block"> </div></div></div>"#,
        r#"<div size="300 40" style="display:grid;width:300px;grid-template-columns:auto 1fr"><div size="300 40" style="display:grid;grid-column:span 2;height:0;min-height:max-content;grid-template-columns:subgrid"><div size="100 40" class="words"> </div><div size="60 40" class="block"> </div></div></div>"#,
        r#"<div style="display:grid;width:80px"><div size="50 10" style="display:flex;width:300px;max-width:min-content"><div size="100 10" class="words" style="flex:none"> </div></div></div>"#,
        r#"<div dir="rtl" style="display:grid;width:80px"><div size="100 10" class="words" style="width:10px;min-width:max-content"> </div></div>"#,
    ]);
}

#[test]
fn tables() {
    check(&[
        r#"<div style="display:flex;width:80px"><table size="70 20" style="width:300px;max-width:fit-content(70px);flex:none"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:grid;width:80px"><table size="70 20" style="width:10px;min-width:fit-content(70px)"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px"><table size="100 10" style="width:10px;min-width:max-content;flex:none"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px"><table size="50 20" style="width:300px;max-width:min-content;flex:none"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px"><table size="100 10" style="width:300px;max-width:max-content;flex:none"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px"><table size="50 20" style="max-width:min-content"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px"><table size="80 20" style="min-width:stretch"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px"><table size="80 20" style="width:300px;max-width:stretch;flex:none"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px;height:70px;align-items:start"><table size="80 20" style="height:0;min-height:max-content"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px;height:70px;align-items:start"><table size="80 90" style="height:90px;max-height:max-content"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px;height:70px;align-items:start"><table size="80 70" style="height:90px;max-height:stretch"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;width:80px;height:70px;align-items:start"><table size="80 70" style="min-height:stretch"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;flex-direction:column;width:80px;height:70px"><table size="80 70" style="min-height:stretch"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:flex;flex-direction:column;width:80px"><table size="100 10" style="width:10px;min-width:max-content"><tr><td class="words"> </td></tr></table><table size="50 20" style="width:300px;max-width:min-content"><tr><td class="words"> </td></tr></table><table size="80 20" style="width:300px;max-width:stretch"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:grid;width:80px"><table size="100 10" style="width:10px;min-width:max-content"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:grid;width:80px"><table size="50 20" style="width:300px;max-width:min-content"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:grid;width:80px"><table size="50 20" style="max-width:min-content"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:grid;width:80px;grid:70px/80px;place-items:start"><table size="80 70" style="min-width:stretch;min-height:stretch"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:grid;width:80px;grid:70px/80px;place-items:start"><table size="80 90" style="height:90px;max-height:max-content"><tr><td class="words"> </td></tr></table></div>"#,
        r#"<div style="display:grid;width:80px;grid:70px/80px;place-items:start"><table size="80 20" style="height:0;min-height:max-content"><tr><td class="words"> </td></tr></table></div>"#,
    ]);
}

/// css-sizing/fit-content-length-percentage-007.html to -016.html, and the same in flex and grid
/// containers. An argument with a percentage of an unknown width is the initial value.
#[test]
fn fit_content_functions() {
    let boxes = |width: f32| {
        format!(r#"<i style="display:inline-block;width:{width}px;height:10px"></i>"#).repeat(2)
    };
    let container = |outer: &str, size: &str, css: &str, content: &str| {
        wrong_sizes(&format!(
            r#"<div style="font-size:0;line-height:0;{outer}"><div size="{size}" style="{css}">{content}</div></div>"#
        ))
    };
    let mut wrong = Vec::new();
    for display in [
        "",
        "display:flex;align-items:start;",
        "display:grid;align-items:start;",
    ] {
        for (css, content, size) in [
            ("width:10px;min-width:fit-content(100px)", 60.0, "100 20"),
            ("width:10px;min-width:fit-content(50%)", 60.0, "100 20"),
            ("width:200px;max-width:fit-content(100px)", 60.0, "100 20"),
            ("width:200px;max-width:fit-content(50%)", 60.0, "100 20"),
            (
                "width:10px;min-width:fit-content(calc(100% - 100px))",
                60.0,
                "100 20",
            ),
            (
                "height:0;min-height:fit-content(5px);width:100px",
                60.0,
                "100 20",
            ),
        ] {
            let outer = format!("{display}width:200px");
            wrong.extend(container(&outer, size, css, &boxes(content)));
        }
        for width in ["min-content", "max-content"] {
            for (css, content) in [
                ("width:50px;min-width:fit-content(100px)", 60.0),
                ("width:50px;min-width:fit-content(50%)", 100.0),
                ("width:200px;max-width:fit-content(100px)", 60.0),
            ] {
                let html = format!(
                    r#"<div size="100 20" style="font-size:0;line-height:0;{display}width:{width}"><div style="{css}">{}</div></div>"#,
                    boxes(content)
                );
                wrong.extend(wrong_sizes(&html));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Items of grid lanes, for which there is no other browser yet: a keyword is the length that it stands for
#[test]
fn grid_lanes() {
    let rects = |outer: &str, css: &str| {
        let words = r#"<div class="words"> </div>"#;
        let harness = page(&format!(
            r#"<div id="c" style="display:grid-lanes;{outer}"><div id="t" class="words" style="{css}"> </div>{words}{words}{words}</div>"#
        ));
        ["#c", "#t", "#t + div", "#t + div + div"].map(|selector| harness.layout_rect(selector))
    };
    for outer in [
        "width:300px;grid-template-columns:auto auto",
        "width:120px;grid-template-columns:auto auto",
        "width:300px;grid-template-columns:min-content 1fr",
        "display:inline-grid-lanes;grid-template-columns:auto auto",
        "width:300px;grid-template-columns:100px 100px;align-items:start",
        "height:100px;grid-template-rows:auto auto;justify-content:start",
        "height:100px;grid-template-rows:20px 1fr;align-items:start",
    ] {
        for (css, plain) in [
            ("width:0;min-width:max-content", "width:0;min-width:100px"),
            (
                "width:300px;max-width:min-content",
                "width:300px;max-width:50px",
            ),
            ("min-width:max-content;max-width:10px", "width:100px"),
            (
                "width:100px;height:0;min-height:max-content",
                "width:100px;height:0;min-height:10px",
            ),
            (
                "width:50px;height:90px;max-height:min-content",
                "width:50px;height:20px",
            ),
        ] {
            assert_eq!(rects(outer, css), rects(outer, plain), "{css} in {outer}");
        }
    }
    // The width of a horizontal stacking axis is known only after a first pass
    let outer = "width:max-content;height:100px;grid-template-rows:20px 20px";
    let (css, plain) = ("width:0;min-width:stretch", "width:0;min-width:100%");
    assert_eq!(rects(outer, css), rects(outer, plain));
}

/// Each change must lay the page out like a fresh document
#[test]
fn changes_match_a_fresh_document() {
    let name = |name| QualName::new(None, ns!(), name);
    let html = |outer: &str, item: &str, content: &str| {
        format!(
            r#"<div id="outer" style="{outer}"><div id="t" style="{item}"><div id="c" style="{content}"></div><div id="p" style="height:50%"></div></div><div id="next" class="words"> </div></div>"#
        )
    };
    let ids = ["#outer", "#t", "#c", "#p", "#next"];
    let limits = [
        "width:0;min-width:max-content",
        "width:300px;max-width:min-content",
        "height:0;min-height:min-content",
        "height:300px;max-height:max-content;min-width:fit-content",
        "height:0;min-height:stretch",
        "max-height:stretch;height:300px;max-width:stretch",
        "min-width:fit-content(70px);width:0",
        "",
    ];
    let contents = ["width:60px;height:20px", "width:90px;height:45px"];
    for display in [
        "display:flex",
        "display:flex;align-items:start",
        "display:flex;flex-wrap:wrap",
        "display:flex;flex-direction:column",
        "display:grid",
        "display:grid;grid-template-columns:auto 1fr;place-items:start",
    ] {
        let outers =
            ["width:200px;height:100px", "width:80px"].map(|css| format!("{display};{css}"));
        let state = |step: usize| {
            let (outer, content) = (&outers[step / 2 % 2], contents[step / 4 % 2]);
            (outer, limits[step * 3 % limits.len()], content)
        };
        let (outer, item, content) = state(0);
        let mut harness = page(&html(outer, item, content));
        for step in 1..24 {
            let (outer, item, content) = state(step);
            for (id, css) in [("#outer", outer.as_str()), ("#t", item), ("#c", content)] {
                let node = harness.node(id);
                harness
                    .base_mut()
                    .mutate()
                    .set_attribute(node, name(local_name!("style")), css);
            }
            harness.pump();
            let fresh = page(&html(outer, item, content));
            for id in ids {
                assert_eq!(
                    harness.layout_rect(id),
                    fresh.layout_rect(id),
                    "{id} after step {step}: {item} in {outer}"
                );
            }
        }
    }
}

/// Laying each level out twice for each level around it would take forever
/// A percentage resolves against the height that an item has anyway, also if its content is as high
#[test]
fn content_as_high_as_the_item_leaves_the_height_definite() {
    let item = |style: &str, size: &str| {
        format!(
            "<div style='width:50px;min-height:min-content;{style}'><p size='50 {size}' \
             style='margin:0;height:50%'></p><div style='height:100px'></div></div>"
        )
    };
    for (container, style, size) in [
        ("display:flex;height:100px", "", "50"),
        ("display:flex;height:100px", "height:stretch", "50"),
        ("display:flex;height:150px", "", "75"),
        ("display:flex;align-items:start", "height:100px", "50"),
        ("display:grid", "height:100px", "50"),
        ("display:block", "height:100px", "50"),
        ("display:block", "height:80px", "40"),
    ] {
        check(&[&format!(
            "<div style='{container}'>{}</div>",
            item(style, size)
        )]);
    }
}

/// The height of the content is that at the limited width
#[test]
fn keyword_heights_of_grid_items_with_limited_widths() {
    for height in ["max-content", "min-content", "fit-content"] {
        for (style, size) in [
            ("width:100px;max-width:min-content", "50 20"),
            ("width:20px;min-width:max-content", "100 10"),
            ("width:100px;max-width:min-content;aspect-ratio:1", "50 50"),
            ("width:20px;min-width:max-content;aspect-ratio:1", "100 100"),
        ] {
            for container in ["display:grid;grid:100px/200px", "display:block"] {
                check(&[&format!(
                    "<div style='{container}'><div class=words size='{size}' \
                     style='height:{height};{style}'></div></div>"
                )]);
            }
        }
    }
}

#[test]
fn baselines_of_grid_items_with_limits() {
    for (first, second, tops) in [
        (
            "height:60px;min-width:max-content",
            "height:20px",
            [0.0, 40.0],
        ),
        (
            "height:60px;max-width:min-content",
            "height:20px;min-width:min-content",
            [0.0, 40.0],
        ),
        (
            "height:20px;min-height:30px;max-width:max-content",
            "height:60px",
            [30.0, 0.0],
        ),
        (
            "height:60px;max-height:50px;max-width:stretch",
            "height:20px",
            [0.0, 30.0],
        ),
    ] {
        let harness = page(&format!(
            "<div style='display:grid;grid:100px/100px 100px;align-items:baseline'>\
             <div id=a style='width:30px;{first}'></div><div id=b style='width:30px;{second}'></div></div>"
        ));
        let y = ["#a", "#b"].map(|selector| harness.layout_rect(selector).y);
        assert_eq!(y, tops, "{first}, {second}");
    }
}

#[test]
fn nested_items_take_polynomial_time() {
    let mut slowest = (std::time::Duration::ZERO, String::new());
    for display in [
        "display:flex",
        "display:flex;align-items:baseline",
        "display:flex;flex-direction:column",
        "display:flex;flex-direction:column;align-items:start",
        "display:flex;flex-wrap:wrap",
        "display:grid",
        "display:grid;place-items:start",
        "display:grid;grid-template-columns:auto auto;align-items:baseline",
        "display:grid;grid-row:span 2;grid-template-rows:subgrid;justify-items:start",
        "display:grid-lanes;grid-template-columns:auto",
    ] {
        for css in [
            "width:10px;min-width:max-content;max-width:min-content",
            "min-width:fit-content;max-width:max-content",
            "height:0;min-height:max-content",
            "height:0;min-height:min-content;width:0;min-width:fit-content",
            "height:90px;max-height:max-content;width:90px;max-width:max-content",
            "min-height:stretch;min-width:stretch;max-width:max-content",
            "min-width:fit-content(50%);max-height:max-content",
            "min-width:fit-content;max-width:max-content;max-height:70px",
            "width:90px;height:90px;min-width:min-content;min-height:min-content;max-width:stretch;max-height:stretch",
            "width:min-content;height:min-content;min-width:max-content;min-height:max-content;max-width:stretch",
            "height:0;min-width:fit-content;min-height:min-content;max-width:min-content",
            "min-width:fit-content(50%);max-height:min-content",
        ] {
            let open =
                format!(r#"<div style="{display};{css}"><i style="width:10px;height:10px"></i>"#);
            // Fail before the exponential time gets out of hand
            for depth in [10, 13, 16, 19, 22, 25] {
                let start = std::time::Instant::now();
                let harness = page(&format!(
                    r#"<div style="width:200px;height:100px">{}<div id="t" class="block"></div>"#,
                    open.repeat(depth)
                ));
                let elapsed = start.elapsed();
                assert_eq!(harness.layout_rect("#t").width, 60.0, "{display};{css}");
                assert!(elapsed.as_secs() < 5, "{display};{css}: {elapsed:?}");
                if elapsed > slowest.0 {
                    slowest = (elapsed, format!("{display};{css}"));
                }
            }
        }
    }
    println!("25 nested items took at most {slowest:?}");

    for display in [
        "display:flex",
        "display:flex;flex-wrap:wrap",
        "display:grid",
    ] {
        let item = r#"<div class="block" style="width:0;min-width:max-content;height:0;min-height:max-content"><i style="display:block;width:60px;height:40px"></i></div>"#;
        let start = std::time::Instant::now();
        page(&format!(
            r#"<div style="{display};width:300px">{}</div>"#,
            item.repeat(20_000)
        ));
        let elapsed = start.elapsed();
        println!("20000 items in {display} took {elapsed:?}");
        assert!(elapsed.as_secs() < 30, "{display}: {elapsed:?}");
    }
}

/// The physical limits of a box in an orthogonal flow, whose `width` is its block size. Vertical writing modes are a
/// feature of blitz-dom: run this with `--features blitz-dom/writing-mode`.
#[test]
fn vertical_writing_mode() {
    let probe =
        page(r#"<div id="t" style="writing-mode:vertical-rl"><div class="block"></div></div>"#);
    if probe.layout_rect("#t").width != 60.0 {
        return;
    }
    check(&[
        r#"<div style="width:200px;height:100px"><div size="200 40" style="writing-mode:vertical-rl;min-width:stretch"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="150 40" style="writing-mode:vertical-rl;min-width:150px"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="60 100" style="writing-mode:vertical-rl;min-height:stretch"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="200 40" style="writing-mode:vertical-rl;min-width:stretch;width:10px"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="200 20" style="writing-mode:vertical-rl;max-width:stretch"><div style="width:300px;height:20px"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="200 20" style="writing-mode:vertical-rl;max-width:stretch;width:300px"><div style="width:300px;height:20px"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="30 100" style="writing-mode:vertical-rl;max-height:stretch;height:300px"><div style="width:30px;height:20px"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="190 40" style="writing-mode:vertical-rl;min-width:stretch;margin:5px"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="60 40" style="writing-mode:vertical-rl;min-width:max-content"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="60 40" style="writing-mode:vertical-rl;max-width:min-content"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="60 40" style="writing-mode:vertical-rl;max-width:150px"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="200 40" style="writing-mode:vertical-rl;min-width:100%"><div class="block"></div></div></div>"#,
        r#"<div style="writing-mode:vertical-rl;width:200px;height:100px"><div size="200 100" style="min-width:stretch;width:10px"><div class="block"></div></div></div>"#,
        r#"<div style="writing-mode:vertical-rl;width:200px;height:100px"><div size="60 100" style="min-height:stretch;height:10px"><div class="block"></div></div></div>"#,
        r#"<div style="writing-mode:vertical-rl;width:200px;height:100px"><div size="60 100" style="writing-mode:horizontal-tb;min-height:stretch"><div class="block"></div></div></div>"#,
        r#"<div style="writing-mode:vertical-rl;width:200px;height:100px"><div size="200 40" style="writing-mode:horizontal-tb;min-width:stretch"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="200 40" style="float:left;writing-mode:vertical-rl;min-width:stretch"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px"><div size="200 40" style="display:inline-block;writing-mode:vertical-rl;min-width:stretch"><div class="block"></div></div></div>"#,
        r#"<div style="width:200px;height:100px;position:relative"><div size="200 40" style="position:absolute;writing-mode:vertical-rl;min-width:stretch"><div class="block"></div></div></div>"#,
        r#"<div style="display:flex;width:200px;height:100px"><div size="200 100" style="writing-mode:vertical-rl;min-width:stretch"><div class="block"></div></div></div>"#,
        r#"<div style="display:flex;width:200px;height:100px"><div size="60 100" style="writing-mode:vertical-rl;width:0;min-width:max-content"><div class="block"></div></div></div>"#,
        r#"<div style="display:flex;width:200px;height:100px;align-items:start"><div size="60 40" style="writing-mode:vertical-rl;height:0;min-height:max-content"><div class="block"></div></div></div>"#,
        r#"<div style="display:grid;width:200px;height:100px"><div size="60 40" style="writing-mode:vertical-rl;width:0;min-width:max-content;align-self:start"><div class="block"></div></div></div>"#,
        r#"<div style="display:grid;width:200px;height:100px"><div size="200 100" style="writing-mode:vertical-rl;min-width:stretch;justify-self:start"><div class="block"></div></div></div>"#,
    ]);

    for outer in ["", "display:flex;", "display:grid;"] {
        for css in [
            "min-width:stretch",
            "width:10px;min-width:max-content;max-width:stretch",
            "height:0;min-height:max-content;min-width:stretch",
        ] {
            let pair = format!(
                r#"<div style="{outer}writing-mode:vertical-rl;{css}"><div style="{outer}writing-mode:horizontal-tb;{css}">"#
            );
            // Fail before the exponential time gets out of hand
            for pairs in [5, 7, 9, 11, 13] {
                let start = std::time::Instant::now();
                page(&format!(
                    r#"<div style="width:200px;height:100px">{}<div class="block"></div>"#,
                    pair.repeat(pairs)
                ));
                let elapsed = start.elapsed();
                assert!(elapsed.as_secs() < 5, "{pairs} of {pair}: {elapsed:?}");
            }
        }
    }
}
