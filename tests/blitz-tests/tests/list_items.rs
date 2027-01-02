//! The numbers of list items, wherever they are in the list. The expected ones are those of Chrome.

use blitz_dom::node::{INLINE_BOX_CHAR, Marker};
use blitz_dom::{DocumentMutator, NodeId, QualName, local_name, ns};
use blitz_test_harness::Harness;

const STYLE: &str = "<!DOCTYPE html><style>\
    ol, ul, menu, .l { list-style: decimal inside }\
    .l { display: list-item }\
    .o { list-style-position: outside }\
    </style>";

fn page(body: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{body}"))
}

/// The markers of the elements that have one, and the text of each box that starts with an inside one
fn markers(page: &Harness) -> Vec<String> {
    let doc = page.base();
    let mut markers = Vec::new();
    for node in page.query_all("body *") {
        let element = doc.get_node(node).unwrap().element_data().unwrap();
        let Some(item) = &element.list_item_data else {
            continue;
        };
        let marker = match &item.marker {
            Marker::Char(char) => char.to_string(),
            Marker::String(string) => string.trim_end().to_string(),
        };
        let is_outside = element.attr(local_name!("class")) == Some("o");
        if let Some(text) = &element.inline_layout_data
            && !is_outside
        {
            // The marker is isolated from the text after it
            let text = text.text.trim_start_matches(INLINE_BOX_CHAR);
            assert!(text.starts_with(&marker), "{text:?}: {marker}");
        }
        markers.push(marker);
    }
    markers
}

#[test]
fn numbers() {
    let cases = [
        // In other boxes
        (
            "<ol><li>a</li><span><li>b</li></span><li>c</li></ol>",
            "1. 2. 3.",
        ),
        (
            "<ol><li>a</li><div><li>b</li></div><li>c</li></ol>",
            "1. 2. 3.",
        ),
        (
            "<ol><li>a</li><div style='display: contents'><li>b</li></div><li>c</li></ol>",
            "1. 2. 3.",
        ),
        (
            "<ol start=5><span><li>b</li></span><li>c</li></ol>",
            "5. 6.",
        ),
        ("<menu><li>a</li><span><li>b</li></span></menu>", "1. 2."),
        ("<ol><li>a<i class=l>b</i></li><li>c</li></ol>", "1. 2. 3."),
        // Attributes
        (
            "<ol><li>a</li><li value=7>b</li><li>c</li></ol>",
            "1. 7. 8.",
        ),
        (
            "<ol><li>a</li><span><li value=7>b</li></span><li>c</li></ol>",
            "1. 7. 8.",
        ),
        (
            "<ol><li>a</li><div class=l value=5>b</div><li>c</li></ol>",
            "1. 2. 3.",
        ),
        ("<ol><li value=-3>a</li><li>b</li></ol>", "-3. -2."),
        (
            "<ol start=-1><li>a</li><li>b</li><li>c</li></ol>",
            "-1. 0. 1.",
        ),
        (
            "<ol start=0 style='list-style-type: lower-alpha'><li>a</li><li>b</li></ol>",
            "0. a.",
        ),
        ("<ol start=x><li>a</li></ol>", "1."),
        (
            "<ol reversed><li>a</li><span><li>b</li></span><li>c</li></ol>",
            "3. 2. 1.",
        ),
        (
            "<ol reversed><li>a<ol><li>b</li></ol></li><li>c</li></ol>",
            "2. 1. 1.",
        ),
        ("<ol reversed start=10><li>a</li><li>b</li></ol>", "10. 9."),
        (
            // Not like Chrome, but by the specification and WPT (li-value-reversed-001.html)
            "<ol reversed><li>a</li><li value=9>b</li><li>c</li></ol>",
            "10. 9. 8.",
        ),
        // Lists in lists
        (
            "<ol><li>a<ol><li>b</li><li>c</li></ol></li><li>d</li></ol>",
            "1. 1. 2. 2.",
        ),
        (
            "<ol><li>a<span><ol><li>b</li><li>c</li></ol></span></li><li>d</li></ol>",
            "1. 1. 2. 2.",
        ),
        (
            "<ol><li>a</li><ol class=l><li>b</li></ol><li>c</li></ol>",
            "1. 2. 1. 3.",
        ),
        (
            "<ol><li>a</li><ol style='display: contents'><li>b</li></ol><li>c</li></ol>",
            "1. 2. 3.",
        ),
        (
            "<ol><li>a</li><ol style='display: inline'><li>b</li></ol><li>c</li></ol>",
            "1. 1. 2.",
        ),
        // Elements that are not list items, and items without a marker
        (
            "<ol><li>a</li><li style='display: none'>b</li><li>c</li></ol>",
            "1. 2.",
        ),
        (
            "<ol><li>a</li><div style='display: none'><li>b</li></div><li>c</li></ol>",
            "1. 2.",
        ),
        (
            "<ol><li>a</li><li style='display: block' value=5>b</li><li>c</li></ol>",
            "1. 2.",
        ),
        (
            "<ol><li>a</li><li style='list-style: none'>b</li><li>c</li></ol>",
            "1. 3.",
        ),
        (
            "<ol><li>a</li><li style='position: absolute'>b</li><li>c</li></ol>",
            "1. 2. 3.",
        ),
        (
            "<ol><li>a</li><li style='float: left'>b</li><li>c</li></ol>",
            "1. 2. 3.",
        ),
        (
            "<ol style='display: flex'><li>a</li><li>b</li></ol>",
            "1. 2.",
        ),
        // Without a list
        (
            "<div><i class=l>a</i><i class=l>b</i></div><div><i class=l>c</i></div>",
            "1. 2. 1.",
        ),
        (
            "<div><span><i class=l>a</i></span><span><i class=l>b</i></span></div>",
            "1. 1.",
        ),
        (
            "<i class=l>a</i><i class=l>b</i><div><i class=l>c</i></div><i class=l>d</i>",
            "1. 2. 1. 3.",
        ),
        (
            "<i class=l>a<p class=l>b</p></i><i class=l>c</i>",
            "1. 1. 2.",
        ),
        (
            "<div style='display: contents'><i class=l>a</i></div><i class=l>b</i>",
            "1. 1.",
        ),
    ];
    for (content, expected) in cases {
        assert_eq!(markers(&page(content)).join(" "), expected, "{content}");
    }
}

type Change = fn(&mut DocumentMutator<'_>, NodeId);

#[test]
fn numbers_after_a_change() {
    fn set(dom: &mut DocumentMutator<'_>, node: NodeId, name: &'static str, value: &str) {
        dom.set_attribute(node, QualName::new(None, ns!(), name.into()), value);
    }
    // The change is to `#x`
    let changes: [(&str, Change, &str); 15] = [
        (
            "<ol><li>a</li><span><li id=x>b</li></span><li>c</li></ol>",
            |dom, x| set(dom, x, "style", "display: block"),
            "1. 2.",
        ),
        (
            "<ol><li>a</li><span><li id=x>b</li></span><li>c</li></ol>",
            |dom, x| set(dom, x, "style", "display: none"),
            "1. 2.",
        ),
        (
            "<ol><li>a</li><span><li id=x>b</li></span><li>c</li></ol>",
            |dom, x| set(dom, x, "style", "display: inline"),
            "1. 2.",
        ),
        (
            "<ol><li>a</li><span><li id=x>b</li></span><li>c</li></ol>",
            |dom, x| set(dom, x, "style", "float: left"),
            "1. 2. 3.",
        ),
        (
            "<ol><li>a</li><span><li id=x>b</li></span><li>c</li></ol>",
            |dom, x| set(dom, x, "value", "8"),
            "1. 8. 9.",
        ),
        (
            "<ol><li>a</li><span><li id=x>b</li></span><li>c</li></ol>",
            |dom, x| dom.remove_and_drop_node(x).map_or((), drop),
            "1. 2.",
        ),
        (
            "<ol id=x><span><li>a</li></span><div><li>b</li></div></ol>",
            |dom, x| set(dom, x, "start", "4"),
            "4. 5.",
        ),
        (
            "<ol id=x><span><li>a</li></span><div><li>b</li></div></ol>",
            |dom, x| set(dom, x, "reversed", ""),
            "2. 1.",
        ),
        (
            "<ol id=x start=4><span><li>a</li></span><li>b</li></ol>",
            |dom, x| dom.clear_attribute(x, QualName::new(None, ns!(), "start".into())),
            "1. 2.",
        ),
        (
            "<ol><li>a<ol id=x><li>b</li></ol></li><li>c</li></ol>",
            |dom, x| set(dom, x, "style", "display: contents"),
            "1. 2. 3.",
        ),
        (
            "<ol><li style='display: none' id=x>a</li><li class=o>b</li><div><li>c</li></div></ol>",
            |dom, x| set(dom, x, "style", ""),
            "1. 2. 3.",
        ),
        (
            "<span><i id=x class=l>a</i></span>",
            |dom, x| set(dom, x, "style", "float: right; display: inline"),
            "",
        ),
        (
            "<span><i id=x class=l>a</i></span>",
            |dom, x| set(dom, x, "style", "position: absolute; display: block"),
            "",
        ),
        (
            "<ol><span id=x></span><p><li>b</li></p></ol>",
            |dom, x| {
                let item = dom.create_element(
                    QualName::new(None, ns!(html), local_name!("li")),
                    Vec::new(),
                );
                dom.append_children(x, &[item]);
            },
            "1. 2.",
        ),
        (
            "<div id=x><p><i class=l>a</i></p></div>",
            |dom, x| set(dom, x, "style", "display: none"),
            "",
        ),
    ];
    for (content, change, expected) in changes {
        let mut page = page(content);
        let node = page.node("#x");
        change(&mut page.base_mut().mutate(), node);
        page.pump();
        assert_eq!(markers(&page).join(" "), expected, "{content}");
    }
}

/// The box is as wide as its new marker needs
#[test]
fn a_new_number_changes_the_layout() {
    let html = |start| {
        format!(
            "<div style='position: absolute'><ol id=x start={start} style='padding: 0'>\
             <div><li>a</li></div></ol></div>"
        )
    };
    let mut changed = page(&html(1));
    let node = changed.node("#x");
    let start = QualName::new(None, ns!(), local_name!("start"));
    changed
        .base_mut()
        .mutate()
        .set_attribute(node, start, "12345");
    changed.pump();
    let expected = page(&html(12345)).layout_rect("#x");
    assert_eq!(changed.layout_rect("#x").width, expected.width);
    assert!(expected.width > page(&html(1)).layout_rect("#x").width);
}

#[test]
fn many_items_take_linear_time() {
    let start = std::time::Instant::now();
    page(&format!(
        "<ol reversed>{}</ol>",
        "<span><li>a</li></span>".repeat(20_000)
    ));
    let nested = "<ol reversed><li>a<span>".repeat(25);
    page(&nested);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}
