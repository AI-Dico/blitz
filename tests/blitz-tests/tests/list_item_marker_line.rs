//! The line that the marker of a list item makes. The expected boxes are those of Chrome.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{DocumentMutator, NodeId, QualName, local_name, ns};
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;

const STYLE: &str = "<!DOCTYPE html><style>\
    body { margin: 0 }\
    * { font: 16px/20px sans-serif }\
    ul, ol { margin: 0; padding: 0 0 0 40px }\
    .s { font: 10px/10px sans-serif }\
    </style>";

fn page(body: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{body}"))
}

/// The top and the height of each element with an id
fn boxes(page: &Harness) -> Vec<(String, f32, f32)> {
    let ids = page.query_all("[id]").into_iter().map(|node| {
        let doc = page.base();
        let element = doc.get_node(node).unwrap().element_data().unwrap();
        let id = element.attr(local_name!("id")).unwrap().to_string();
        let rect = page.layout_rect_of(node);
        (id, rect.y, rect.height)
    });
    ids.collect()
}

#[test]
fn boxes_around_a_marker() {
    let cases = [
        (
            "<ul><li id=a></li><li id=b> </li><li id=c><!-- --></li><li id=d>x</li></ul>",
            "a 0 20, b 20 20, c 40 20, d 60 20",
        ),
        (
            "<ul style='list-style:none'><li id=a></li><li id=b>x</li></ul>",
            "a 0 0, b 0 20",
        ),
        (
            "<ul style='list-style-type:\"\"'><li id=a></li><li id=b>x</li></ul>",
            "a 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d>x</div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d></div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 0, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d></div><div id=e>x</div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 0, e 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d style='height:10px'></div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 10, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d style='height:50px'></div></li><li id=b>x</li></ul>",
            "a 0 50, d 0 50, b 50 20",
        ),
        (
            "<ul><li id=a><div id=d style='height:50px'></div><p id=p style='margin:0'>x</p></li><li id=b>x</li></ul>",
            "a 0 70, d 0 50, p 50 20, b 70 20",
        ),
        (
            "<ul><li id=a><div id=d style='display:flex'><i>x</i></div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d style='display:flex'></div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 0, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d style='overflow:hidden'>x</div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d style='overflow:hidden'></div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 0, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d style='float:left'>x</div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d style='position:absolute'>x</div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><div id=f style='float:left'>f</div><div id=d>x</div></li><li id=b>x</li></ul>",
            "a 0 20, f 0 20, d 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><ul><li id=c>x</li></ul></li><li id=b>x</li></ul>",
            "a 0 20, c 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><ul id=u><li id=c></li></ul></li><li id=b>x</li></ul>",
            "a 0 20, u 0 20, c 0 20, b 20 20",
        ),
        (
            "<ul><li id=a><ul id=u style='list-style:none'><li id=c></li></ul></li><li id=b>x</li></ul>",
            "a 0 20, u 0 0, c 0 0, b 20 20",
        ),
        (
            "<ul><li id=a><ul style='margin:16px 0'><li id=c>x</li></ul></li><li id=b>x</li></ul>",
            "a 16 20, c 16 20, b 52 20",
        ),
        (
            "<ul><li id=a><p id=p style='margin:16px 0'>x</p></li><li id=b>x</li></ul>",
            "a 16 20, p 16 20, b 52 20",
        ),
        (
            "<ul><li id=a style='padding-top:5px'><p id=p style='margin:16px 0'>x</p></li><li id=b>x</li></ul>",
            "a 0 41, p 21 20, b 57 20",
        ),
        (
            "<ul><li id=a><p id=p style='margin:16px 0'></p></li><li id=b>x</li></ul>",
            "a 16 20, p 16 0, b 52 20",
        ),
        (
            "<ul><li id=a><p id=p style='margin:16px 0'></p><p id=q style='margin:0'>x</p></li><li id=b>x</li></ul>",
            "a 16 20, p 16 0, q 16 20, b 36 20",
        ),
        (
            "<div id=a style='display:list-item'></div><p id=p style='margin:0'>x</p>",
            "a 0 20, p 20 20",
        ),
        (
            "<div id=a style='display:flow-root list-item'></div><p id=p style='margin:0'>x</p>",
            "a 0 20, p 20 20",
        ),
        (
            "<ul><li id=a style='padding:3px 0'></li><li id=b>x</li></ul>",
            "a 0 26, b 26 20",
        ),
        (
            "<ul><li id=a style='height:0'></li><li id=b>x</li></ul>",
            "a 0 0, b 0 20",
        ),
        (
            "<ul><li id=a style='height:5px'></li><li id=b>x</li></ul>",
            "a 0 5, b 5 20",
        ),
        (
            "<ul><li id=a style='min-height:5px'></li><li id=b>x</li></ul>",
            "a 0 20, b 20 20",
        ),
        (
            "<ul><li id=a style='max-height:5px'></li><li id=b>x</li></ul>",
            "a 0 5, b 5 20",
        ),
        (
            "<ul><li id=a style='overflow:hidden'></li><li id=b>x</li></ul>",
            "a 0 20, b 20 20",
        ),
        (
            "<ul><li id=a style='margin:10px 0'></li><li id=b style='margin:10px 0'></li><li id=c>x</li></ul>",
            "a 10 20, b 40 20, c 70 20",
        ),
        (
            "<ul style='list-style:none'><li id=a style='margin:10px 0'></li><li id=b style='margin:10px 0'></li><li id=c>x</li></ul>",
            "a 10 0, b 10 0, c 10 20",
        ),
        (
            "<ul><li id=a style='line-height:50px'></li><li id=b>x</li></ul>",
            "a 0 50, b 50 20",
        ),
        (
            "<ul><li id=a style='line-height:0'></li><li id=b>x</li></ul>",
            "a 0 0, b 0 20",
        ),
        (
            "<ul style='display:flex;align-items:flex-start'><li id=a></li><li id=b>x</li></ul>",
            "a 0 20, b 0 20",
        ),
        (
            "<ul style='display:flex;align-items:baseline'><li id=a></li><li id=b style='line-height:40px'>x</li></ul>",
            "a 10 20, b 0 40",
        ),
        (
            "<ul style='display:grid;align-items:start'><li id=a></li><li id=b>x</li></ul>",
            "a 0 20, b 20 20",
        ),
        (
            "<ul dir=rtl><li id=a></li><li id=b>x</li></ul>",
            "a 0 20, b 20 20",
        ),
        (
            "<ul style='list-style-position:inside'><li id=a></li><li id=b>x</li><li id=c><div id=d>y</div></li><li id=e><div id=f></div></li></ul>",
            "a 0 20, b 20 20, c 40 40, d 60 20, e 80 20, f 100 0",
        ),
        (
            "<div id=w>x<ul id=u style='display:inline-block'><li id=a>y</li><li id=b></li></ul></div>",
            "w 0 40, u 0 40, a 0 20, b 20 20",
        ),
        (
            "<div id=w>x<ul id=u style='display:inline-block'><li id=a>y</li><li id=b><div style='height:30px'></div></li></ul></div>",
            "w 0 50, u 0 50, a 0 20, b 20 30",
        ),
        (
            "<ul><li id=a style='white-space:pre'></li><li id=b style='white-space:pre'> </li></ul>",
            "a 0 20, b 20 20",
        ),
        (
            "<ul><li id=a style='float:left'></li><li id=b style='float:left'>x</li></ul>",
            "a 0 20, b 0 20",
        ),
        (
            "<ul><li id=a style='position:absolute'></li><li id=b>x</li></ul>",
            "a 0 20, b 0 20",
        ),
        (
            "<ul><li id=a><div id=d style='display:flow-root'><p id=p style='margin:7px 0'>x</p></div></li><li id=b>x</li></ul>",
            "a 0 34, d 0 34, p 7 20, b 34 20",
        ),
        (
            "<div id=f style='float:left;width:60px;height:50px'></div><ul><li id=a></li><li id=b>x</li></ul>",
            "f 0 50, a 0 20, b 20 20",
        ),
        (
            "<div id=f style='float:left;width:60px;height:50px'></div><ul><li id=a style='clear:left'></li><li id=b>x</li></ul>",
            "f 0 50, a 50 20, b 70 20",
        ),
        (
            "<ul><li id=a><div id=d></div>text</li><li id=b>x</li></ul>",
            "a 0 20, d 0 0, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d style='margin-top:-10px'>x</div></li><li id=b>x</li></ul>",
            "a -10 20, d -10 20, b 10 20",
        ),
        (
            "<div id=w><ul id=u style='margin:16px 0'><li id=a style='margin:5px 0'></li></ul></div><p id=p style='margin:0'>x</p>",
            "w 16 20, u 16 20, a 16 20, p 52 20",
        ),
        (
            "<ul><li id=a><div id=d class=s>x</div></li><li id=b>x</li></ul>",
            "a 0 17, d 7 10, b 17 20",
        ),
        (
            "<ul><li id=a><div id=d class=s style='margin:16px 0'>x</div></li><li id=b>x</li></ul>",
            "a 16 17, d 23 10, b 49 20",
        ),
        (
            "<ul><li id=a><div id=d class=s>x</div><div id=e class=s>x</div></li><li id=b>x</li></ul>",
            "a 0 27, d 7 10, e 17 10, b 27 20",
        ),
        (
            "<ul><li id=a><div id=f class=s style='float:left'>f</div><div id=d class=s>x</div></li><li id=b>x</li></ul>",
            "a 0 17, f 0 10, d 7 10, b 17 20",
        ),
        (
            "<ul><li id=a><div id=d class=s>x</div><div id=g class=s style='position:absolute'>f</div></li><li id=b>x</li></ul>",
            "a 0 17, d 7 10, g 17 10, b 17 20",
        ),
        (
            "<ul><li id=b style='min-height:30px'><div id=e class=s>x</div></li></ul>",
            "b 0 30, e 7 10",
        ),
        (
            "<ul><li id=a style='height:12px'><div id=d class=s>x</div></li><li id=b>x</li></ul>",
            "a 0 12, d 7 10, b 12 20",
        ),
        (
            "<ul style='list-style:none'><li id=a><div id=d class=s>x</div></li><li id=b>x</li></ul>",
            "a 0 10, d 0 10, b 10 20",
        ),
        (
            "<ul><li id=a><ul id=u><li id=c class=s>x</li></ul></li><li id=b>x</li></ul>",
            "a 0 17, u 7 10, c 7 10, b 17 20",
        ),
        (
            "<ul><li id=a style='font-size:30px;line-height:40px'><ul id=u><li id=c><ul id=v><li id=w class=s>x</li></ul></li></ul></li><li id=b>x</li></ul>",
            "a 0 32, u 15 17, c 15 17, v 22 10, w 22 10, b 32 20",
        ),
        (
            "<ul><li id=a><div id=d class=s style='display:flex'><div class=s>x</div></div></li><li id=b>x</li></ul>",
            "a 0 17, d 7 10, b 17 20",
        ),
        (
            "<ul><li id=a>text<div id=d class=s>x</div></li><li id=b>x</li></ul>",
            "a 0 30, d 20 10, b 30 20",
        ),
        (
            "<ul><li id=a style='min-height:30px'><div id=d></div></li><li id=b style='padding:3px;border:1px solid'><div id=e></div></li></ul>",
            "a 0 30, d 0 0, b 30 20, e 34 0",
        ),
        (
            "<ul><li id=a style='margin:10px 0'><div id=d style='margin:14px 0'></div></li><li id=b>x</li></ul>",
            "a 14 20, d 14 0, b 48 20",
        ),
        (
            "<ul style='list-style:none'><li id=a style='min-height:20px'><p id=p style='margin:16px 0'></p></li><li id=b>x</li></ul>",
            "a 16 20, p 16 0, b 36 20",
        ),
        (
            "<ul><li id=a><div id=d style='font-size:30px;line-height:40px'>x</div></li><li id=b>x</li></ul>",
            "a 0 40, d 0 40, b 40 20",
        ),
        (
            "<ul style='list-style-position:inside'><li id=a>text<div id=d>x</div></li><li id=b><div id=f style='float:left'>f</div><div id=e>x</div></li><li id=c><div id=g style='position:absolute'>f</div><div id=h>x</div></li></ul>",
            "a 0 40, d 20 20, b 40 40, f 40 20, e 60 20, c 80 40, g 100 20, h 100 20",
        ),
        (
            "<ul style='list-style-position:inside'><li id=a><ul id=u><li id=c>x</li></ul></li></ul>",
            "a 0 40, u 20 20, c 20 20",
        ),
        (
            "<ul style='list-style-position:inside'><li id=a><div id=d style='margin:10px 0'>x</div></li><li id=b style='margin:5px 0'></li><li id=c>x</li></ul>",
            "a 0 50, d 30 20, b 60 20, c 85 20",
        ),
        (
            "<style>#a::before{content:'b';display:block}</style><ul style='list-style-position:inside'><li id=a>x</li></ul>",
            "a 0 60",
        ),
        (
            "<ul style='list-style-position:inside;display:flex'><li id=a></li><li id=b><div id=c>x</div></li></ul>",
            "a 0 40, b 0 40, c 20 20",
        ),
        (
            "<ul><li id=a style='contain:layout'><div id=d></div></li><li id=b>x</li></ul>",
            "a 0 20, d 0 0, b 20 20",
        ),
        (
            "<ul><li id=a><div id=d class=s style='overflow:hidden'>x</div></li><li id=b>x</li></ul>",
            "a 0 17, d 7 10, b 17 20",
        ),
        (
            "<ul><li id=a style='overflow:hidden'><div id=d></div></li><li id=b style='overflow:hidden'><div id=e class=s>x</div></li></ul>",
            "a 0 20, d 0 0, b 20 17, e 27 10",
        ),
        (
            "<div id=w><div id=f style='float:left;width:9px;height:9px'></div><ul><li id=a style='margin-bottom:30px'></li></ul><p id=p style='margin:0'>x</p></div>",
            "w 0 70, f 0 9, a 0 20, p 50 20",
        ),
        (
            "<div id=w><div id=f style='float:left;width:60px;height:50px'></div><ul><li id=a style='margin-bottom:30px'></li></ul><p id=p style='margin:0'><b id=b style='display:inline-block;width:780px'>x</b></p></div>",
            "w 0 70, f 0 50, a 0 20, p 50 20, b 50 20",
        ),
        (
            "<style>li::first-letter{font-size:40px;line-height:40px}</style><ul style='list-style-position:inside'><li id=a><div id=d>x</div></li></ul>",
            "a 0 60, d 20 40",
        ),
        (
            "<style>li::marker{font-size:40px;line-height:60px}</style><ol><li id=a class=s style='min-height:21px'><div id=d style='font:16px/20px sans-serif'>x</div></li><li id=b style='min-height:60px'><div>x</div></li><li id=c style='min-height:21px;padding:3px 0;box-sizing:border-box'><div>x</div></li></ol>",
            "a 0 49, d 29 20, b 49 60, c 109 55",
        ),
        (
            "<ul><li id=a style='min-height:12px;margin-bottom:5px'><div id=d class=s style='margin-bottom:9px'>x</div></li><li id=b>x</li></ul>",
            "a 0 17, d 7 10, b 26 20",
        ),
        // Not like Chrome, which ignores the limit, but by the specification
        (
            "<ul><li id=a style='max-height:7px'><div id=d></div></li></ul>",
            "a 0 7, d 0 0",
        ),
    ];
    let mut wrong = Vec::new();
    for (content, expected) in cases {
        let boxes = boxes(&page(content));
        let expected_boxes = expected.split(", ").map(|expected| {
            let mut parts = expected.split(' ');
            let id = parts.next().unwrap();
            let [y, height] = [0; 2].map(|_| parts.next().unwrap().parse::<f32>().unwrap());
            (id, y, height)
        });
        // The fonts do not have the same baselines
        let tolerance = if content.contains("class=s") {
            2.0
        } else {
            0.01
        };
        let is_same = boxes.len() == expected_boxes.clone().count()
            && boxes.iter().zip(expected_boxes).all(|(a, b)| {
                a.0 == b.0 && (a.1 - b.1).abs() <= tolerance && (a.2 - b.2).abs() <= tolerance
            });
        if !is_same {
            let boxes = boxes
                .iter()
                .map(|(id, y, height)| format!("{id} {y} {height}"));
            let boxes = boxes.collect::<Vec<_>>().join(", ");
            wrong.push(format!(
                "{content}\n  expected {expected}\n  actual   {boxes}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The marker and the boxes of everything in the page
fn state(page: &Harness) -> String {
    let mut state = String::new();
    for node in page.query_all("body *") {
        let rect = page.layout_rect_of(node);
        let doc = page.base();
        let element = doc.get_node(node).unwrap().element_data().unwrap();
        let marker = element.list_item_data.as_ref().map(|item| &item.marker);
        let name = &element.name.local;
        state.push_str(&format!("{name} {marker:?} {rect:?}\n"));
    }
    state
}

type Change = fn(&mut DocumentMutator<'_>, NodeId);

#[test]
fn a_change_gives_the_layout_of_a_new_document() {
    fn set(dom: &mut DocumentMutator<'_>, node: NodeId, name: &'static str, value: &str) {
        dom.set_attribute(node, QualName::new(None, ns!(), name.into()), value);
    }
    fn element(dom: &mut DocumentMutator<'_>, name: &'static str) -> NodeId {
        dom.create_element(QualName::new(None, ns!(html), name.into()), Vec::new())
    }
    // The change is to `#x`
    let changes: [(&str, Change, &str); 14] = [
        (
            "<ul><li id=x></li><li>b</li></ul>",
            |dom, x| {
                let text = dom.create_text_node("a");
                dom.append_children(x, &[text]);
            },
            "<ul><li id=x>a</li><li>b</li></ul>",
        ),
        (
            "<ul><li id=x></li><li>b</li></ul>",
            |dom, x| {
                let block = element(dom, "div");
                dom.append_children(x, &[block]);
            },
            "<ul><li id=x><div></div></li><li>b</li></ul>",
        ),
        (
            "<ul><li><div id=x>a</div></li><li>b</li></ul>",
            |dom, x| dom.remove_and_drop_node(x).map_or((), drop),
            "<ul><li></li><li>b</li></ul>",
        ),
        (
            "<ul><li><div id=x class=s>a</div></li><li>b</li></ul>",
            |dom, x| set(dom, x, "class", ""),
            "<ul><li><div id=x>a</div></li><li>b</li></ul>",
        ),
        (
            "<ul><li><div id=x>a</div></li><li>b</li></ul>",
            |dom, x| set(dom, x, "class", "s"),
            "<ul><li><div id=x class=s>a</div></li><li>b</li></ul>",
        ),
        (
            "<ul id=x><li></li><li><div></div></li><li>b</li></ul>",
            |dom, x| set(dom, x, "style", "list-style: none"),
            "<ul id=x style='list-style: none'><li></li><li><div></div></li><li>b</li></ul>",
        ),
        (
            "<ul id=x style='list-style: none'><li></li><li><div></div></li><li>b</li></ul>",
            |dom, x| set(dom, x, "style", ""),
            "<ul id=x><li></li><li><div></div></li><li>b</li></ul>",
        ),
        (
            "<ul id=x><li></li><li><div>a</div></li><li>b<div>c</div></li></ul>",
            |dom, x| set(dom, x, "style", "list-style-position: inside"),
            "<ul id=x style='list-style-position: inside'><li></li><li><div>a</div></li><li>b<div>c</div></li></ul>",
        ),
        (
            "<ul id=x style='list-style-position: inside'><li></li><li><div>a</div></li><li>b<div>c</div></li></ul>",
            |dom, x| set(dom, x, "style", ""),
            "<ul id=x><li></li><li><div>a</div></li><li>b<div>c</div></li></ul>",
        ),
        (
            "<ul style='list-style-position: inside'><li><div id=x>a</div></li></ul>",
            |dom, x| {
                let text = dom.create_text_node("b");
                dom.insert_nodes_before(x, &[text]);
            },
            "<ul style='list-style-position: inside'><li>b<div id=x>a</div></li></ul>",
        ),
        (
            "<ul><li id=x></li><li>b</li></ul>",
            |dom, x| set(dom, x, "style", "display: block"),
            "<ul><li id=x style='display: block'></li><li>b</li></ul>",
        ),
        (
            "<ul><div id=x></div><li>b</li></ul>",
            |dom, x| set(dom, x, "style", "display: list-item"),
            "<ul><div id=x style='display: list-item'></div><li>b</li></ul>",
        ),
        (
            "<ul><li id=x><div></div></li><li>b</li></ul>",
            |dom, x| set(dom, x, "style", "line-height: 50px"),
            "<ul><li id=x style='line-height: 50px'><div></div></li><li>b</li></ul>",
        ),
        (
            "<ol id=x><li><div class=s>a</div></li><li></li></ol>",
            |dom, x| set(dom, x, "start", "7"),
            "<ol id=x start=7><li><div class=s>a</div></li><li></li></ol>",
        ),
    ];
    for (content, change, expected) in changes {
        let mut page = page(content);
        let node = page.node("#x");
        change(&mut page.base_mut().mutate(), node);
        page.pump();
        let mut expected_page = self::page(expected);
        assert_eq!(state(&page), state(&expected_page), "{content}");
        assert!(
            picture(&mut page) == picture(&mut expected_page),
            "{content}"
        );
    }
}

fn picture(page: &mut Harness) -> Vec<u8> {
    let mut doc = page.base_mut();
    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 1.0, 300, 200, 0, 0),
        300,
        200,
    )
}

/// The marker is on the first line, whichever box that is in
#[test]
fn the_marker_is_at_the_baseline_of_the_first_line() {
    for (content, same) in [
        (
            "<ul><li><div style='line-height: 60px'>a</div></li></ul>",
            "<ul><li style='line-height: 60px'>a</li></ul>",
        ),
        (
            "<ul><li><div style='height: 30px'></div><div>a</div></li></ul>",
            "<ul style='padding-top: 30px'><li>a</li></ul>",
        ),
        (
            "<ol><li><div style='display: flex'><div style='line-height: 60px'>a</div></div></li></ol>",
            "<ol><li style='line-height: 60px'>a</li></ol>",
        ),
        (
            "<ul dir=rtl><li><div style='line-height: 60px'>a</div></li></ul>",
            "<ul dir=rtl><li style='line-height: 60px'>a</li></ul>",
        ),
        (
            "<ol style='list-style-position: inside'><li><div>a</div></li></ol>",
            "<ol style='list-style: none'><li>1. <div>a</div></li></ol>",
        ),
        (
            "<div><span style='display: inline list-item; list-style: decimal'>a</span></div>",
            "<div><span>1. a</span></div>",
        ),
        (
            "<div style='float: left; width: 60px; height: 20px'></div><ol><li>a</li></ol>",
            "<ol style='margin-left: 20px'><li>a</li></ol>",
        ),
        (
            "<div style='float: right; width: 560px; height: 20px'></div>\
             <ol dir=rtl style='padding: 0 40px 0 0'><li>a</li></ol>",
            "<ol dir=rtl style='margin-right: 560px; padding: 0'><li>a</li></ol>",
        ),
    ] {
        assert!(
            picture(&mut page(content)) == picture(&mut page(same)),
            "{content}"
        );
    }
}

#[test]
fn many_items_and_deep_ones_take_linear_time() {
    let start = std::time::Instant::now();
    page(&format!(
        "<ul>{}</ul>",
        "<li></li><li><div></div></li>".repeat(10_000)
    ));
    eprintln!("20000 items: {:?}", start.elapsed());
    let start = std::time::Instant::now();
    // Each item has a smaller font than the one around it, and there are floats next to them
    let float = "<div style='float: right; width: 9px; height: 9000px'></div>";
    page(&format!(
        "{float}{}a",
        "<ul><li style='font-size: 97%; line-height: 1.3'>".repeat(25)
    ));
    page(&format!(
        "{}a",
        "<ul style='display: flex'><li><div>".repeat(25)
    ));
    eprintln!("25 levels: {:?}", start.elapsed());
    let high = "<style>li::marker { font-size: 40px; line-height: 60px }</style>";
    let nested = "<ul><li style='min-height: 9px'><div>".repeat(25);
    page(&format!("{high}{float}{nested}a"));
    eprintln!("25 levels with a minimum height: {:?}", start.elapsed());
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}
