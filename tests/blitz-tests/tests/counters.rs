//! Counters and quotes in generated content, and the style and the `content` of `::marker`.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::node::Marker;
use blitz_dom::{DocumentMutator, NodeId, QualName, local_name, ns};
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;

const STYLE: &str = "<!DOCTYPE html><style>\
    body { margin: 0 }\
    * { font: 16px/20px sans-serif }\
    ul, ol { margin: 0; padding: 0 0 0 40px }\
    .c::before { content: counters(c, '.') }\
    .l::before { content: counters(list-item, '.') }\
    .i { counter-increment: c }\
    .r { counter-reset: c }\
    .m { display: list-item; list-style: decimal }\
    .q { quotes: '<' '>' }\
    .q4 { quotes: 'A' 'B' 'C' 'D' }\
    i.o::before { content: open-quote }\
    </style>";

fn page(body: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{body}"))
}

/// The markers, and the text of the pseudo-elements, in tree order
fn texts(page: &Harness) -> String {
    let doc = page.base();
    let mut texts = Vec::new();
    for node in page.query_all("body *") {
        let node = doc.get_node(node).unwrap();
        if node.display_style().is_none_or(|display| display.is_none()) {
            continue;
        }
        let element = node.element_data().unwrap();
        texts.extend(
            element
                .list_item_data
                .as_ref()
                .map(|item| match &item.marker {
                    Marker::Char(char) => char.to_string(),
                    Marker::String(string) => string.trim_end().to_string(),
                }),
        );
        for pseudo in [node.before(), node.after()].into_iter().flatten() {
            texts.push(doc.get_node(pseudo).unwrap().text_content());
        }
    }
    texts.join(" ")
}

#[test]
fn counters_in_content() {
    let mut wrong = Vec::new();
    for (content, expected) in [
        ("<p class=c></p>", "0"),
        ("<p class='c i'></p><p class='c i'></p>", "1 2"),
        // A counter that is not reset is for the siblings, and for what is in them
        (
            "<div><p class='c i'></p></div><div><p class='c i'></p></div>",
            "1 1",
        ),
        (
            "<div class=r><div><p class='c i'></p></div><p class='c i'></p></div><p class=c></p>",
            "1 2 2",
        ),
        // A reset by a later sibling is instead of the earlier one, a deeper one nests
        (
            "<div class=r><p class='c i'></p><div class=r><p class='c i'></p></div><p class=c></p></div>",
            "1 1.1 1.1",
        ),
        (
            "<p class=r></p><p class='c i'></p><p class=r></p><p class='c i'></p>",
            "1 1",
        ),
        // Reset, then increment, then set
        (
            "<p class=c style='counter-set: c 7; counter-increment: c 2; counter-reset: c 1'></p>",
            "7",
        ),
        (
            "<p class=c style='counter-increment: c 2; counter-reset: c 1'></p>",
            "3",
        ),
        ("<p class=c style='counter-increment: c 2 c 3'></p>", "5"),
        // Without a box there is no change
        (
            "<p class=i style='display: none'><b class=i></b></p><p class='c i'></p>",
            "1",
        ),
        (
            "<p class=i style='display: contents'><b class='c i'></b></p><p class='c i'></p>",
            "1 2",
        ),
        (
            "<style>p::before { counter-increment: d; content: counter(d) }\
             p::after { content: counter(d, upper-roman) '/' counter(e) }</style><p></p><p></p>",
            "1 I/0 1 I/0",
        ),
        (
            "<div style='counter-reset: d'><style>p::before { counter-increment: d; content: counter(d) }\
             </style><p></p><p></p></div>",
            "1 2",
        ),
        // Out of range
        (
            "<p class=c style='counter-reset: c 2147483647; counter-increment: c'></p>",
            "2147483647",
        ),
        // The counter of lists
        (
            "<ol><li class=l></li><li class=l><ul><li class=l></li></ul></li><li class=l></li></ol>",
            "1. 1 2. 2 ◦ 2.1 3. 3",
        ),
        (
            "<ol style='counter-reset: c'><li class=l></li></ol>",
            "1. 1",
        ),
        (
            "<ol style='counter-reset: list-item 4'><li></li><li style='counter-increment: list-item 3'></li>\
             <li value=3 style='counter-set: list-item 9'></li><li></li></ol>",
            "5. 8. 9. 10.",
        ),
        (
            "<ol><li></li><div style='counter-increment: list-item 5'></div><li></li></ol>",
            "1. 7.",
        ),
        // Items without a list are numbered by parent
        (
            "<b class=m></b><div style='display: contents'><b class=m></b><b class=m></b></div><b class=m></b>",
            "1. 1. 2. 2.",
        ),
        // Not like Chrome, but by the specification
        (
            "<b class=m></b><p style='counter-reset: list-item 5'></p><b class=m></b>",
            "1. 6.",
        ),
        (
            "<p style='counter-reset: list-item 5'></p><b class=m></b>",
            "6.",
        ),
        (
            "<style>.v::before { content: counter(list-item) }</style>\
             <b class='m v'></b><div style='display: contents'><b class='m v'></b></div><b class='m v'></b>",
            "1. 1 1. 1 2. 2",
        ),
        (
            "<style>.v::before { content: counter(list-item) }</style>\
             <b class='m v'></b><div style='display: contents'><b class='m v'></b>\
             <p style='counter-reset: list-item 5'></p><b class='m v'></b></div><b class='m v'></b>",
            "1. 1 1. 1 6. 6 7. 7",
        ),
        (
            "<ol start=-2147483648><li></li><li></li></ol>",
            "-2147483648. -2147483647.",
        ),
        (
            "<ol reversed start=2147483647><li></li><li></li></ol>",
            "2147483647. 2147483646.",
        ),
        // Reversed ones
        (
            "<div style='counter-reset: reversed(c)'><p class=c style='counter-increment: c -1'></p>\
             <p class=c style='counter-increment: c -1'></p></div>",
            "2 1",
        ),
        (
            "<ol reversed><li></li><li value=6></li><li></li></ol>",
            "7. 6. 5.",
        ),
        (
            "<ol reversed><li></li><li style='counter-increment: list-item -2'></li><li></li></ol>",
            "4. 2. 1.",
        ),
        (
            "<ol style='counter-reset: reversed(list-item)'><li></li><li><ol><li></li></ol></li></ol>",
            "2. 1. 1.",
        ),
        (
            "<style>div::before { content: ''; counter-reset: reversed(c) } p { counter-increment: c -1 }</style>\
             <div><p class=c></p><p class=c></p></div>",
            " 2 1",
        ),
        (
            "<div class=c style='counter-reset: reversed(c)'><p style='counter-increment: c -1'></p>\
             <p style='counter-set: c 5'></p></div><p style='counter-increment: c -3'></p>",
            "7",
        ),
        (
            "<style>div::after { content: ''; counter-reset: c; counter-increment: c -1 }</style>\
             <div><b style='counter-reset: reversed(c)'></b><p class=c style='counter-increment: c -1'></p></div>",
            " 1",
        ),
        (
            "<div class=c style='counter-reset: reversed(c); contain: style'><p style='counter-increment: c -1'></p></div>\
             <p class=c style='counter-increment: c -1'></p>",
            "2 1",
        ),
        // `display: contents` does not separate the siblings
        (
            "<style>p { counter-increment: c -1 }</style>\
             <div style='display: contents'><b style='counter-reset: reversed(c)'></b><p class=c></p></div>\
             <p class=c></p><p class=c></p>",
            "3 2 1",
        ),
        (
            "<style>p { counter-increment: c -1 } b { counter-reset: reversed(c) }</style>\
             <b></b><p class=c></p><div style='display: contents'><b></b><p class=c></p></div><p class=c></p>",
            "1 2 1",
        ),
        // Style containment: what is in the element has no effect on what is outside of it
        (
            "<div class=r><p class='c i'></p><div style='contain: style'><p class='c i'></p><p class='c i'></p></div>\
             <p class='c i'></p></div>",
            "1 1.1 1.2 2",
        ),
        (
            "<div class='c i' style='contain: style'><p class=c></p></div><p class=c></p>",
            "1 1 1",
        ),
        (
            "<div class=r><div style='contain: style; display: contents'><p class='c i'></p></div><p class='c i'></p></div>",
            "1 2",
        ),
        (
            "<ol reversed><li></li><div style='contain: style'><li></li><li></li></div><li></li></ol>",
            "2. 1. 2. 1.",
        ),
        (
            "<div class=q4><q>a</q><div style='contain: style'><i class=o></i><i class=o></i></div><i class=o></i></div>",
            "A B A C A",
        ),
        // Quotes
        ("<q>a<q>b</q></q><q>c</q>", "“ ” ‘ ’ “ ”"),
        (
            "<div style=\"quotes: '<' '>'\"><q>a<q>b</q></q></div><div style='quotes: none'><q>a</q></div>",
            "< > < >  ",
        ),
    ] {
        let actual = texts(&page(content));
        if actual != expected {
            wrong.push(format!(
                "{content}\n  expected {expected}\n  actual   {actual}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn counter_styles() {
    for (style, expected) in [
        ("decimal-leading-zero", "-3 00 01 09 444"),
        ("lower-roman", "-3 0 i ix cdxliv"),
        ("upper-roman", "-3 0 I IX CDXLIV"),
        ("lower-latin", "-3 0 a i qb"),
        ("upper-latin", "-3 0 A I QB"),
        ("lower-greek", "-3 0 α ι σμ"),
        ("armenian", "-3 0 Ա Թ ՆԽԴ"),
        ("georgian", "-3 0 ა თ ჳმდ"),
        ("cjk-decimal", "-3 〇 一 九 四四四"),
        ("disc", "• • • • •"),
        ("unknown", "-3 0 1 9 444"),
    ] {
        let items = [-3, 0, 1, 9, 444].map(|n| format!("<p style='counter-set: c {n}'></p>"));
        let rule = format!("<style>p::before {{ content: counter(c, {style}) }}</style>");
        assert_eq!(texts(&page(&(rule + &items.concat()))), expected, "{style}");
    }
}

#[test]
fn marker_content_and_style() {
    for (content, expected) in [
        (
            "<style>li::marker { content: '(' counter(list-item) ')' }</style><ol><li>a</li><li>b</li></ol>",
            "(1) (2)",
        ),
        (
            "<style>.n::marker { content: none }</style><ol><li class=n>a</li><li>b</li></ol>",
            "2.",
        ),
        (
            "<style>li::marker { content: 'x' }</style><ul style='list-style: none'><li>a</li></ul>",
            "x",
        ),
        (
            "<style>li::marker { color: red }</style>\
             <ol style='text-transform: uppercase; list-style-type: lower-roman'><li>a</li></ol>",
            "i.",
        ),
        (
            "<style>li:nth-child(2)::marker { content: 'x'; text-transform: uppercase }</style>\
             <ol style='text-transform: uppercase; list-style-type: lower-roman'><li>a</li><li>b</li></ol>",
            "i. X",
        ),
        (
            "<style>li::marker { content: 'hello you'; text-transform: capitalize }</style><ul><li>a</li></ul>",
            "Hello You",
        ),
        (
            "<ol style='list-style-type: cjk-decimal'><li>a</li></ol>",
            "一、",
        ),
        (
            "<ol type=a><li>a</li><li type=I>b</li></ol><ul type=square><li>c</li></ul>",
            "a. II. ▪",
        ),
    ] {
        assert_eq!(texts(&page(content)), expected, "{content}");
    }

    // Generated list items are items like others
    let style =
        "<style>p::before { content: 'a'; display: list-item; list-style: decimal inside }</style>";
    let page_with_items = page(&format!("{style}<p></p><ol><p>b</p><li>c</li><p></p></ol>"));
    assert_eq!(texts(&page_with_items), "a a 2. a");
    let p = page_with_items.node("ol p:last-child");
    let doc = page_with_items.base();
    let before = doc.get_node(p).unwrap().before().unwrap();
    let before = doc.get_node(before).unwrap().element_data().unwrap();
    assert!(
        before
            .inline_layout_data
            .as_ref()
            .unwrap()
            .text
            .contains("3. ")
    );
    drop(doc);

    // A larger marker makes room above the first line, in Chrome as well
    let style = "<style>li::marker { font-size: 40px; line-height: 60px }</style>";
    for content in [
        "<ol><li id=a>y</li></ol>",
        "<ol><li id=a><div>y</div></li></ol>",
    ] {
        let page = page(&format!("{style}{content}"));
        let height = page.layout_rect("#a").height;
        assert!((46.0..=50.0).contains(&height), "{content}: {height}");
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

#[test]
fn a_marker_has_its_color() {
    let has_red = |picture: &[u8]| {
        let mut pixels = picture.chunks_exact(4);
        pixels.any(|pixel| pixel[0] > 200 && pixel[1] < 50 && pixel[3] == 255)
    };
    for position in ["inside", "outside"] {
        let list = format!("<ol style='list-style-position: {position}'><li>a</li></ol>");
        assert!(!has_red(&picture(&mut page(&list))));
        let style = "<style>li::marker { color: red }</style>";
        assert!(
            has_red(&picture(&mut page(&format!("{style}{list}")))),
            "{position}"
        );
        // Chrome leaves these out for a marker as well
        let style = "<style>li::marker { background: red; text-decoration: underline red }</style>";
        assert!(
            !has_red(&picture(&mut page(&format!("{style}{list}")))),
            "{position}"
        );
    }
}

type Change = fn(&mut DocumentMutator<'_>, NodeId);

#[test]
fn a_change_gives_the_state_of_a_new_document() {
    fn set(dom: &mut DocumentMutator<'_>, node: NodeId, name: &'static str, value: &str) {
        dom.set_attribute(node, QualName::new(None, ns!(), name.into()), value);
    }
    const RULES: &str = "<style>\
        .k li::marker { color: red; font-size: 30px }\
        .t li::marker { content: 'x' }\
        .n li::marker { content: none }\
        .s { display: inline list-item }\
        .a li::marker { content: attr(data-t) }\
        .s.on::marker { content: 'B' }\
        .o::before { content: open-quote; display: block }\
        </style>";
    // The change is to `#x`
    let changes: [(&str, Change, &str); 17] = [
        (
            "<p class='c i' id=x></p><p class='c i'></p>",
            |dom, x| set(dom, x, "class", "c"),
            "<p class='c' id=x></p><p class='c i'></p>",
        ),
        (
            "<p class='c i' id=x></p><p class='c i'></p><div><p class=c></p></div>",
            |dom, x| dom.remove_and_drop_node(x).map_or((), drop),
            "<p class='c i'></p><div><p class=c></p></div>",
        ),
        (
            "<p id=x></p><div><b class='c i'></b></div>",
            |dom, x| set(dom, x, "class", "r"),
            "<p id=x class=r></p><div><b class='c i'></b></div>",
        ),
        (
            "<p id=x class='c i'></p><p class='c i'></p>",
            |dom, x| set(dom, x, "style", "display: none"),
            "<p id=x class='c i' style='display: none'></p><p class='c i'></p>",
        ),
        (
            "<div id=x><p class=r></p><p class='c i'></p></div>",
            |dom, x| {
                let p = QualName::new(None, ns!(html), local_name!("p"));
                let p = dom.create_element(p, Vec::new());
                set(dom, p, "class", "c i");
                dom.append_children(x, &[p]);
            },
            "<div id=x><p class=r></p><p class='c i'></p><p class='c i'></p></div>",
        ),
        (
            "<div id=x><p class=o></p></div>",
            |dom, x| set(dom, x, "class", "q"),
            "<div id=x class=q><p class=o></p></div>",
        ),
        (
            "<div class=r><div id=x><p class='c i'></p></div><p class='c i'></p></div>",
            |dom, x| set(dom, x, "style", "contain: style"),
            "<div class=r><div id=x style='contain: style'><p class='c i'></p></div><p class='c i'></p></div>",
        ),
        (
            "<p>a <span id=x class=s>X</span></p>",
            |dom, x| set(dom, x, "class", "s on"),
            "<p>a <span id=x class='s on'>X</span></p>",
        ),
        (
            "<p>a <span id=x class=s style='list-style: none'>X</span></p>",
            |dom, x| set(dom, x, "class", "s on"),
            "<p>a <span id=x class='s on' style='list-style: none'>X</span></p>",
        ),
        (
            "<ul class=a><li id=x data-t=a>X</li></ul>",
            |dom, x| set(dom, x, "data-t", "b"),
            "<ul class=a><li id=x data-t=b>X</li></ul>",
        ),
        // The list items themselves do not change
        (
            "<ol id=x><li><div style='line-height: 60px'>a</div></li></ol>",
            |dom, x| set(dom, x, "start", "5"),
            "<ol id=x start=5><li><div style='line-height: 60px'>a</div></li></ol>",
        ),
        (
            "<ol id=x start=-5 style='list-style-type: cjk-decimal'><li style='line-height: normal'></li></ol>",
            |dom, x| set(dom, x, "start", "5"),
            "<ol id=x start=5 style='list-style-type: cjk-decimal'><li style='line-height: normal'></li></ol>",
        ),
        (
            "<ol id=x><li>a</li><li></li><li><div>b</div></li></ol>",
            |dom, x| set(dom, x, "class", "k"),
            "<ol id=x class=k><li>a</li><li></li><li><div>b</div></li></ol>",
        ),
        (
            "<ol id=x class=k><li>a</li><li></li><li><div>b</div></li></ol>",
            |dom, x| set(dom, x, "class", ""),
            "<ol id=x><li>a</li><li></li><li><div>b</div></li></ol>",
        ),
        (
            "<ol id=x><li>a</li><li></li></ol>",
            |dom, x| set(dom, x, "class", "t"),
            "<ol id=x class=t><li>a</li><li></li></ol>",
        ),
        (
            "<ol id=x class=n><li>a</li><li></li></ol>",
            |dom, x| set(dom, x, "class", ""),
            "<ol id=x><li>a</li><li></li></ol>",
        ),
        (
            "<ol class=k><li id=x>a</li><li></li></ol>",
            |dom, x| set(dom, x, "style", "display: none"),
            "<ol class=k><li id=x style='display: none'>a</li><li></li></ol>",
        ),
    ];
    let mut wrong = Vec::new();
    for (content, change, expected) in changes {
        let mut changed = page(&format!("{RULES}{content}"));
        let node = changed.node("#x");
        change(&mut changed.base_mut().mutate(), node);
        changed.pump();
        let mut expected = page(&format!("{RULES}{expected}"));
        let height = |page: &Harness| page.layout_rect("body").height;
        if texts(&changed) != texts(&expected)
            || height(&changed) != height(&expected)
            || picture(&mut changed) != picture(&mut expected)
        {
            wrong.push(content);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn reversed_counters_that_are_set_take_linear_time() {
    let start = std::time::Instant::now();
    let style = "<style>i { counter-reset: reversed(n); counter-set: n 1 }</style>";
    page(&format!("{style}<div>{}</div>", "<i></i>".repeat(20_000)));
    eprintln!("20000 resets: {:?}", start.elapsed());
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

#[test]
fn many_counters_take_linear_time() {
    let start = std::time::Instant::now();
    let style = "<style>li::marker { color: red }</style>";
    let items = "<li class='c i'>a</li>".repeat(20_000);
    let mut many = page(&format!(
        "{style}<ol reversed style='counter-reset: reversed(c)'>{items}</ol><p id=x></p>"
    ));
    eprintln!("20000 items: {:?}", start.elapsed());
    let change = std::time::Instant::now();
    let node = many.node("#x");
    let class = QualName::new(None, ns!(), local_name!("class"));
    many.base_mut().mutate().set_attribute(node, class, "c");
    many.pump();
    eprintln!("a change beside them: {:?}", change.elapsed());
    let nested = "<div style='counter-reset: reversed(c)'><p class='c i'></p>".repeat(25);
    let nested_start = std::time::Instant::now();
    page(&nested);
    eprintln!("25 levels: {:?}", nested_start.elapsed());
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}
