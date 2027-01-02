//! `dir=auto`, `<bdi>` and `<input type=tel>` decide `direction` from the content or the value.
//! <https://html.spec.whatwg.org/multipage/dom.html#the-directionality>

use std::time::{Duration, Instant};

use blitz_dom::{DocumentConfig, LocalName, NodeData, NodeId, QualName, ns};
use blitz_html::HtmlDocument;
use blitz_test_harness::Harness;
use blitz_traits::events::BlitzImeEvent;
use keyboard_types::{Key, NamedKey};

fn attr(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

fn html(name: &str) -> QualName {
    QualName::new(None, ns!(html), LocalName::from(name))
}

fn direction_of(harness: &Harness, id: NodeId) -> String {
    harness.base().resolved_style_value(id, "direction")
}

fn direction(harness: &Harness, selector: &str) -> String {
    direction_of(harness, harness.node(selector))
}

#[test]
fn the_first_strong_character_decides() {
    for (markup, expected) in [
        ("<div id=t dir=auto>1 - אa</div>", "rtl"),
        ("<div id=t dir=auto>1 - aא</div>", "ltr"),
        ("<div id=t dir=AuTo>ا</div>", "rtl"),
        ("<div id=t dir=auto>&#x200F;a</div>", "rtl"),
        ("<div id=t dir=auto>1 <p>2<b>א</b></p>a</div>", "rtl"),
        // Nothing strong is ltr, whatever the parent is
        ("<div id=t dir=auto>123</div>", "ltr"),
        ("<bdi id=t>123</bdi>", "ltr"),
        ("<bdi id=t>א</bdi>", "rtl"),
        ("<bdi id=t dir=foo>א</bdi>", "rtl"),
        ("<bdi id=t dir=ltr>א</bdi>", "ltr"),
        // Content that does not count
        ("<div id=t dir=auto><bdi>א</bdi>a</div>", "ltr"),
        ("<div id=t dir=auto><p dir=RTL>א</p>a</div>", "ltr"),
        ("<div id=t dir=auto><p dir=auto>א</p>a</div>", "ltr"),
        ("<div id=t dir=auto><p dir=foo>א</p>a</div>", "rtl"),
        ("<div id=t dir=auto><script>a</script>א</div>", "rtl"),
        ("<div id=t dir=auto><style>a</style>א</div>", "rtl"),
        ("<div id=t dir=auto><textarea>a</textarea>א</div>", "rtl"),
        (
            "<div id=t dir=auto><input type=button value=a>א</div>",
            "rtl",
        ),
        ("<div id=t dir=auto><input type=file>א</div>", "rtl"),
        (
            "<div id=t dir=auto><svg><style>א</style></svg>a</div>",
            "rtl",
        ),
        // Controls
        ("<input id=t dir=auto value='1 א'>", "rtl"),
        ("<input id=t dir=auto value=a>", "ltr"),
        ("<input id=t dir=auto>", "ltr"),
        ("<input id=t dir=auto type=hidden value=א>", "rtl"),
        ("<input id=t dir=auto type=submit value=א>", "rtl"),
        ("<input id=t dir=auto type=checkbox value=א>", "ltr"),
        ("<input id=t dir=auto placeholder=א>", "ltr"),
        ("<textarea id=t dir=auto>1\nא</textarea>", "rtl"),
        ("<input id=t type=TEL>", "ltr"),
        ("<input id=t type=tel dir=foo value=א>", "ltr"),
        ("<input id=t type=tel dir=rtl>", "rtl"),
        ("<input id=t type=tel dir=auto value=א>", "rtl"),
        // The style of the page wins
        ("<div id=t dir=auto style='direction: ltr'>א</div>", "ltr"),
        ("<input id=t type=tel style='direction: rtl'>", "rtl"),
    ] {
        for parent in ["ltr", "rtl"] {
            let harness = Harness::from_html(&format!("<div dir={parent}>{markup}</div>"));
            assert_eq!(direction(&harness, "#t"), expected, "{markup} in {parent}");
        }
    }
    // Neither a wrong value nor another namespace has an effect
    for markup in [
        "<div id=t dir=' auto'>a</div>",
        "<svg><text id=t dir=auto>a</text></svg>",
        "<textarea id=t>a</textarea>",
    ] {
        let harness = Harness::from_html(&format!("<div dir=rtl>{markup}</div>"));
        assert_eq!(direction(&harness, "#t"), "rtl", "{markup}");
    }
}

#[test]
fn directionality_does_not_depend_on_style() {
    for (markup, expected) in [
        ("<p id=t></p>", true),
        ("<p id=t style='direction: ltr'></p>", true),
        ("<p dir=ltr style='direction: rtl'><b id=t></b></p>", false),
        ("<p dir=LTR><b id=t dir=foo></b></p>", false),
        (
            "<p dir=auto style='direction: rtl'><b id=t>a</b></p>",
            false,
        ),
        ("<p dir=ltr><bdi><b id=t>א</b></bdi></p>", true),
        ("<svg dir=ltr><g id=t dir=ltr></g></svg>", true),
        ("<input id=t type=tel style='direction: rtl'>", false),
        ("<input id=t type=tel dir=rtl>", true),
        ("<input id=t type=text>", true),
    ] {
        let harness = Harness::from_html(&format!("<body dir=rtl>{markup}</body>"));
        let doc = harness.base();
        let node = doc.get_node(harness.node("#t")).unwrap();
        assert_eq!(node.directionality_is_rtl(), expected, "{markup}");
        let other = if expected { "ltr" } else { "rtl" };
        let dir = if expected { "RTL" } else { "ltr" };
        let matches = |selector: &str| doc.matches_selector(node.id, selector).unwrap();
        assert!(matches(&format!(":dir({dir})")), "{markup}");
        assert!(!matches(&format!(":dir({other})")), "{markup}");
        assert!(!matches(":dir(auto)"), "{markup}");
    }
    let harness = Harness::from_html("<p id=t>א</p>");
    let doc = harness.base();
    assert!(
        !doc.get_node(harness.node("#t"))
            .unwrap()
            .directionality_is_rtl()
    );
}

#[test]
fn layout_and_descendants_follow() {
    let mut harness = Harness::from_html(
        "<style>body { margin: 0 } div { width: 300px; line-height: 20px }
         i { display: inline-block; width: 50px; height: 10px }</style>
         <div id=t dir=auto><p id=p><i id=i></i><span id=s>1</span></p></div>",
    );
    assert_eq!(harness.layout_rect("#i").x, 0.0);
    let text = harness
        .base()
        .get_node(harness.node("#s"))
        .unwrap()
        .children[0];
    for (value, x, expected) in [("א", 250.0, "rtl"), ("a", 0.0, "ltr"), ("ب", 250.0, "rtl")] {
        harness.base_mut().mutate().set_node_text(text, value);
        harness.pump();
        assert_eq!(harness.layout_rect("#i").x, x);
        assert_eq!(direction(&harness, "#p"), expected);
    }
}

#[test]
fn the_value_of_a_control_decides() {
    for control in [
        "<input id=t dir=auto autofocus>",
        "<input id=t dir=auto autofocus type=password>",
        "<textarea id=t dir=auto autofocus></textarea>",
    ] {
        let mut harness = Harness::from_html(&format!(
            "<form id=f dir=rtl>{control}<input type=reset></form>"
        ));
        let id = harness.node("#t");
        if harness.focused() != Some(id) {
            harness.click("#t");
        }
        let check = |harness: &mut Harness, expected, step| {
            harness.pump();
            assert_eq!(direction(harness, "#t"), expected, "{control}: {step}");
        };
        check(&mut harness, "ltr", "empty");
        harness.type_text("1א");
        check(&mut harness, "rtl", "typed");
        harness.press(Key::Named(NamedKey::Home));
        harness.type_text("a");
        check(&mut harness, "ltr", "typed in front");
        harness.press(Key::Named(NamedKey::Home));
        harness.press(Key::Named(NamedKey::Delete));
        harness.press(Key::Named(NamedKey::Delete));
        harness.press(Key::Named(NamedKey::Delete));
        harness.ime(BlitzImeEvent::Commit("ا".into()));
        check(&mut harness, "rtl", "committed by the IME");
        harness.base_mut().with_text_input(id, |mut driver| {
            driver.select_all();
            driver.insert_or_replace_selection("b");
        });
        check(&mut harness, "ltr", "set by script");
        harness.base_mut().with_text_input(id, |mut driver| {
            driver.select_all();
            driver.insert_or_replace_selection("א");
        });
        check(&mut harness, "rtl", "set by script again");
        let form = harness.node("#f");
        harness.base_mut().reset_form(form);
        check(&mut harness, "ltr", "reset");
    }
}

#[test]
fn attributes_of_a_control_change() {
    let mut harness =
        Harness::from_html("<div dir=rtl><input id=t dir=auto type=button value=א></div>");
    let id = harness.node("#t");
    for (name, value, expected) in [
        ("value", Some("a"), "ltr"),
        ("value", Some("א"), "rtl"),
        ("value", None, "ltr"),
        ("value", Some("א"), "rtl"),
        ("type", Some("checkbox"), "ltr"),
        ("type", Some("text"), "rtl"),
        ("type", Some("number"), "ltr"),
        ("type", None, "rtl"),
        ("dir", Some("foo"), "rtl"),
        ("value", Some("a"), "rtl"),
        ("type", Some("tel"), "ltr"),
        ("dir", Some("rtl"), "rtl"),
        ("dir", Some("auto"), "ltr"),
        ("type", Some("text"), "ltr"),
        ("dir", None, "rtl"),
    ] {
        {
            let mut doc = harness.base_mut();
            match value {
                Some(value) => doc.mutate().set_attribute(id, attr(name), value),
                None => doc.mutate().clear_attribute(id, attr(name)),
            }
        }
        harness.pump();
        assert_eq!(direction_of(&harness, id), expected, "{name}={value:?}");
    }
}

/// Append the markup of `id` and the direction of each element in it, in document order.
fn describe(harness: &Harness, id: NodeId, markup: &mut String, directions: &mut Vec<String>) {
    let doc = harness.base();
    let node = doc.get_node(id).unwrap();
    let Some(element) = node.element_data() else {
        markup.push_str(&node.text_content());
        return;
    };
    let name = &element.name.local;
    let dir = element.attr(LocalName::from("dir")).unwrap_or("none");
    markup.push_str(&format!("<{name} dir={dir}>"));
    let direction = direction_of(harness, id);
    // They are the same as long as the page has no style for `direction`
    assert_eq!(node.directionality_is_rtl(), direction == "rtl");
    let by_selector =
        ["order", "flex-grow", "flex-shrink"].map(|it| doc.resolved_style_value(id, it));
    directions.push(format!("{name} {dir} {direction} {by_selector:?}"));
    for &child in &node.children {
        describe(harness, child, markup, directions);
    }
    markup.push_str(&format!("</{name}>"));
}

/// A page that gets styles but no layout, so that a textarea takes its value from its children.
fn unlaid(html: &str) -> Harness<HtmlDocument> {
    Harness::wrap(HtmlDocument::from_html(html, DocumentConfig::default()))
}

/// After any mutations the directions, and what `:dir()` matches, are those of the same page parsed
/// anew.
#[test]
fn mutations_match_a_fresh_parse() {
    check_mutations(0..4);
}

#[test]
fn mutations_match_a_fresh_parse_2() {
    check_mutations(4..8);
}

#[test]
fn mutations_match_a_fresh_parse_3() {
    check_mutations(8..12);
}

fn check_mutations(seeds: std::ops::Range<u64>) {
    const STYLE: &str = "<style>:dir(rtl) { order: 2 } :dir(rtl) + * { flex-grow: 3 }\
        div:has(> div:dir(rtl)) { flex-shrink: 4 }</style>";
    const TEXTS: [&str; 7] = ["א", "a", "1", "-", "", "1א", "2b"];
    const DIRS: [Option<&str>; 6] = [
        None,
        None,
        Some("auto"),
        Some("auto"),
        Some("rtl"),
        Some("foo"),
    ];
    const TAGS: [&str; 5] = ["div", "div", "bdi", "textarea", "script"];
    for seed in seeds {
        let mut state = seed + 1;
        let mut random = |n: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as usize % n
        };
        let mut harness = unlaid(&format!(
            "{STYLE}<body dir=rtl><div id=host dir=auto><div>1</div></div></body>"
        ));
        let host = harness.node("#host");
        // All nodes, with those out of the document
        let mut pool = vec![host];
        pool.extend(harness.query_all("#host div"));
        for step in 0..120 {
            {
                let mut doc = harness.base_mut();
                let mut mutator = doc.mutate();
                let is_element = |mutator: &blitz_dom::DocumentMutator, id| {
                    matches!(mutator.doc.get_node(id).unwrap().data, NodeData::Element(_))
                };
                let is_container = |mutator: &blitz_dom::DocumentMutator, id| {
                    mutator
                        .element_name(id)
                        .is_some_and(|name| matches!(&*name.local, "div" | "bdi"))
                };
                let mut id = pool[random(pool.len())];
                // Most changes should be in the document
                for _ in 0..3 {
                    if !mutator.doc.get_node(id).unwrap().flags.is_in_document() {
                        id = pool[random(pool.len())];
                    }
                }
                let other = pool[random(pool.len())];
                let text = TEXTS[random(TEXTS.len())];
                match random(12) {
                    0 | 1 => {
                        let node = mutator.create_text_node(text);
                        if is_element(&mutator, id) {
                            mutator.append_children(id, &[node]);
                        }
                        pool.push(node);
                    }
                    2 => {
                        let tag = TAGS[random(TAGS.len())];
                        let node = mutator.create_element(html(tag), vec![]);
                        if let Some(dir) = DIRS[random(DIRS.len())] {
                            mutator.set_attribute(node, attr("dir"), dir);
                        }
                        if is_container(&mutator, id) {
                            mutator.append_children(id, &[node]);
                        }
                        pool.push(node);
                    }
                    3 | 4 => mutator.set_node_text(id, text),
                    5 => drop(mutator.append_text_to_node(
                        if is_element(&mutator, id) { other } else { id },
                        text,
                    )),
                    6 if id != host && is_element(&mutator, id) => match DIRS[random(DIRS.len())] {
                        Some(dir) => mutator.set_attribute(id, attr("dir"), dir),
                        None => mutator.clear_attribute(id, attr("dir")),
                    },
                    7 if id != host && mutator.node_has_parent(id) => mutator.remove_node(id),
                    8 if id != host && id != other && other != host => {
                        // Moves go through the same methods
                        if mutator
                            .parent_id(other)
                            .is_some_and(|parent| is_container(&mutator, parent))
                        {
                            mutator.before_node(other, &[id]);
                        }
                    }
                    9 if id != host && is_container(&mutator, other) => {
                        mutator.prepend_nodes(other, &[id]);
                    }
                    10 if is_container(&mutator, id) && is_container(&mutator, other) => {
                        if random(2) == 0 {
                            mutator.reparent_children(id, other);
                        } else {
                            let copy = mutator.deep_clone_node(id);
                            if pool.len() < 60 {
                                mutator.append_children(other, &[copy]);
                            }
                        }
                    }
                    11 if id != host && is_container(&mutator, id) => {
                        mutator.replace_children(id, &[]);
                    }
                    _ => {}
                }
            }
            if random(3) != 0 {
                continue;
            }
            harness.base_mut().resolve_stylist(0.0);
            let (mut markup, mut found) = (String::new(), Vec::new());
            describe(&harness, host, &mut markup, &mut found);
            let mut fresh = unlaid(&format!("{STYLE}<body dir=rtl>{markup}</body>"));
            fresh.base_mut().resolve_stylist(0.0);
            let (mut again, mut expected) = (String::new(), Vec::new());
            let parsed = fresh.node("body > div");
            describe(&fresh, parsed, &mut again, &mut expected);
            assert_eq!(markup, again);
            assert_eq!(found, expected, "{seed}/{step}: {markup}");
        }
    }
}

#[test]
fn text_and_dir_change_inside() {
    let mut harness = Harness::from_html(
        "<body dir=rtl><div id=t dir=auto><p id=a>a</p><p id=b>א</p><p id=c>a</p></div></body>",
    );
    let [t, a, b] = ["#t", "#a", "#b"].map(|selector| harness.node(selector));
    let mut check = |id, dir: Option<&str>, expected| {
        {
            let mut doc = harness.base_mut();
            match dir {
                Some(dir) => doc.mutate().set_attribute(id, attr("dir"), dir),
                None => doc.mutate().clear_attribute(id, attr("dir")),
            }
        }
        harness.pump();
        assert_eq!(direction_of(&harness, t), expected, "{dir:?}");
    };
    check(a, Some("ltr"), "rtl");
    check(a, Some("foo"), "ltr");
    check(a, Some("auto"), "rtl");
    check(b, Some("rtl"), "ltr");
    check(b, None, "rtl");
    check(a, None, "ltr");

    let text = harness.base().get_node(a).unwrap().children[0];
    harness.base_mut().mutate().set_node_text(text, "1");
    harness.pump();
    assert_eq!(direction_of(&harness, t), "rtl");
    for (appended, expected) in [(" 2", "rtl"), (" a", "ltr"), ("א", "ltr")] {
        let _ = harness
            .base_mut()
            .mutate()
            .append_text_to_node(text, appended);
        harness.pump();
        assert_eq!(direction_of(&harness, t), expected);
    }
}

#[test]
fn dropped_content_is_forgotten() {
    let mut harness = Harness::from_html(
        "<body dir=rtl><div id=t dir=auto><p id=p><b id=b>א</b></p><i id=i>1</i></div><div id=u></div></body>",
    );
    let [t, p, i] = ["#t", "#p", "#i"].map(|selector| harness.node(selector));
    let b = harness.node("#b");
    assert_eq!(direction_of(&harness, t), "rtl");
    harness.base_mut().mutate().remove_and_drop_node(b);
    harness.pump();
    assert_eq!(direction_of(&harness, t), "ltr");
    harness.base_mut().mutate().set_inner_html(p, "<u>א</u>");
    harness.pump();
    assert_eq!(direction_of(&harness, t), "rtl");
    harness.base_mut().mutate().remove_and_drop_all_children(p);
    harness.pump();
    assert_eq!(direction_of(&harness, t), "ltr");
    // The search goes on behind the removed part
    harness.base_mut().mutate().set_inner_html(p, "<u>a</u>");
    harness.base_mut().mutate().set_inner_html(i, "א");
    harness.pump();
    assert_eq!(direction_of(&harness, t), "ltr");
    let u = harness.node("#u");
    harness.base_mut().mutate().reparent_children(p, u);
    harness.pump();
    assert_eq!(direction_of(&harness, t), "rtl");
    harness.base_mut().mutate().remove_and_drop_all_children(t);
    harness.pump();
    assert_eq!(direction_of(&harness, t), "ltr");
}

/// Removing or inserting one of many siblings at the front has a cost of its own, so this compares
/// the time of the mutations with that in a page without any automatic direction.
#[test]
fn many_changes_take_little_time() {
    const DEPTH: usize = 25;
    let run = |dir: &str, first: &str, text: &str, last: &str, change: &str| {
        let mut harness = unlaid(&format!(
            "<div hidden>{}{}<p id=p></div>",
            format!("<div dir={dir}>").repeat(DEPTH),
            "<div>".repeat(DEPTH)
        ));
        // Removals take quadratic time without any direction
        let count = if change == "remove" { 2_000 } else { 20_000 };
        let p = harness.node("#p");
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        let mut nodes = vec![mutator.create_text_node(first)];
        nodes.extend((0..count).map(|_| mutator.create_text_node(text)));
        nodes.push(mutator.create_text_node(last));
        if matches!(change, "edit" | "remove") {
            mutator.append_children(p, &nodes);
            mutator.doc.resolve_stylist(0.0);
        }
        let started = Instant::now();
        for (i, &node) in nodes.iter().enumerate() {
            match change {
                "append" => mutator.append_children(p, &[node]),
                "prepend" => mutator.prepend_nodes(p, &[node]),
                "remove" => mutator.remove_node(node),
                _ => {
                    mutator.set_node_text(node, "-");
                    mutator.set_node_text(node, "3");
                    let _ = mutator.append_text_to_node(node, " ");
                }
            }
            if i % 100 == 0 {
                mutator.doc.resolve_stylist(0.0);
            }
        }
        mutator.doc.resolve_stylist(0.0);
        started.elapsed()
    };
    for change in ["append", "prepend", "remove", "edit"] {
        for (first, text, last) in [("א", "a", "a"), ("1", "1", "א"), ("1", "1", "1")] {
            let plain = run("ltr", first, text, last, change);
            let auto = run("auto", first, text, last, change);
            println!("{change} {first} {text}... {last}: {auto:?}, without dir=auto {plain:?}");
            assert!(auto < plain * 3 + Duration::from_secs(1));
        }
    }
}

/// The rules with `:dir()` must follow each change as if the page had just been parsed.
#[test]
fn dir_selector_follows_changes() {
    const CSS: &str = "
        b { width: 1px; height: 5px; display: block }
        b:dir(rtl) { width: 2px }
        i:dir(rtl) + b { width: 3px }
        div:has(> u:dir(rtl)) > b { width: 4px }
        input:dir(rtl) + b { width: 6px }
        b:dir(rtl):hover { width: 5px }";
    const BODY: &str = "<section id=s><div id=d><i></i><b></b><p id=p></p><b></b></div>\
        <div><u id=u></u><b></b></div><input id=n><b></b></section>";
    let widths = |harness: &Harness| {
        let doc = harness.base();
        let bold = harness.query_all("b").into_iter();
        bold.map(|id| doc.resolved_style_value(id, "width"))
            .collect::<Vec<_>>()
    };
    let hover = |harness: &mut Harness, index: usize| {
        let id = harness.query_all("b")[index];
        let rect = harness.base().get_client_bounding_rect(id).unwrap();
        harness.move_mouse_to(rect.x as f32 + 1.0, rect.y as f32 + 1.0);
        harness.pump();
    };
    // The direction never changes here
    let mut harness = Harness::from_html(&format!("<style>{CSS}</style><body dir=rtl><b></b>"));
    hover(&mut harness, 0);
    assert_eq!(widths(&harness), ["5px"]);
    harness.move_mouse_to(1.0, 500.0);
    harness.pump();
    assert_eq!(widths(&harness), ["2px"]);

    // With the rules from the start, and added after the first style traversal
    for late in [false, true] {
        let mut harness = if late {
            Harness::from_html(BODY)
        } else {
            Harness::from_html(&format!("<!DOCTYPE html><style>{CSS}</style>{BODY}"))
        };
        if late {
            let body = harness.node("body");
            let mut doc = harness.base_mut();
            let mut mutator = doc.mutate();
            let style = mutator.create_element(html("style"), Vec::new());
            let text = mutator.create_text_node(CSS);
            mutator.append_children(style, &[text]);
            mutator.append_children(body, &[style]);
            drop(mutator);
            drop(doc);
            harness.pump();
        }
        let set = |harness: &mut Harness, selector: &str, name: &str, value: Option<&str>| {
            let id = harness.node(selector);
            let mut doc = harness.base_mut();
            let mut mutator = doc.mutate();
            match value {
                Some(value) => mutator.set_attribute(id, attr(name), value),
                None => mutator.clear_attribute(id, attr(name)),
            }
            drop(mutator);
            drop(doc);
            harness.pump();
        };
        let ltr = ["1px"; 4];
        assert_eq!(widths(&harness), ltr, "{late}");
        set(&mut harness, "#s", "dir", Some("rtl"));
        assert_eq!(widths(&harness), ["3px", "2px", "4px", "6px"], "{late}");
        set(&mut harness, "#n", "type", Some("tel"));
        assert_eq!(widths(&harness)[3], "2px", "{late}");
        set(&mut harness, "#n", "type", None);
        set(&mut harness, "#d", "dir", Some("ltr"));
        assert_eq!(widths(&harness), ["1px", "1px", "4px", "6px"], "{late}");
        set(&mut harness, "#d", "dir", None);
        set(&mut harness, "#s", "dir", Some("auto"));
        assert_eq!(widths(&harness), ltr, "{late}");

        // The content decides, and a new element is in it
        let (p, u) = (harness.node("#p"), harness.node("#u"));
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        let text = mutator.create_text_node("א");
        let bold = mutator.create_element(html("b"), Vec::new());
        mutator.append_children(p, &[text, bold]);
        drop(mutator);
        drop(doc);
        // Before the next style traversal too
        assert!(harness.base().matches_selector(u, ":dir(rtl)").unwrap());
        harness.pump();
        let rtl = ["3px", "2px", "2px", "4px", "6px"];
        assert_eq!(widths(&harness), rtl, "{late}");

        // Another state of elements that matched, one of them new
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        mutator.remove_node(bold);
        let bold = mutator.create_element(html("b"), Vec::new());
        mutator.append_children(p, &[bold]);
        drop(mutator);
        drop(doc);
        harness.pump();
        for index in [1, 4] {
            hover(&mut harness, index);
            assert_eq!(widths(&harness)[index], "5px", "{late}");
            harness.move_mouse_to(500.0, 500.0);
            harness.pump();
            assert_eq!(widths(&harness), rtl, "{late}");
        }

        // Out of the element that decided, which has nothing strong then
        let mut doc = harness.base_mut();
        doc.mutate().remove_node(text);
        drop(doc);
        harness.pump();
        assert_eq!(widths(&harness), ["1px"; 5], "{late}");
    }
}
