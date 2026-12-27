//! Differential test of incremental relative selectors against fresh HTML.
use blitz_dom::{
    BaseDocument, DocumentConfig, LocalName, Node, QualName, UserAgentStylesheet, build_font_ctx,
    ns,
};
use blitz_html::HtmlDocument;
use std::fmt::Write;
use style::color::AbsoluteColor;

// Give each rule a bit in the computed background so one match cannot hide another.
fn sheet() -> UserAgentStylesheet {
    let mut css = String::from(
        "[hidden]{display:none} *{background-color:rgb(\
        calc(var(--s0) + var(--s1) + var(--s2) + var(--s3)),\
        calc(var(--s4) + var(--s5) + var(--s6) + var(--s7)),\
        calc(var(--s8) + var(--s9) + var(--s10) + var(--s11)))}",
    );
    for (i, selector) in [
        ":has(.a)",
        ":has(> .a)",
        ":has(+ .a)",
        ":has(~ .a .b)",
        ":has(:checked)",
        ":has(:empty)",
        ":has(.a:last-child)",
        ":has(.b:nth-child(2n))",
        ":not(:has(.a))",
        ":is(:has(.a), .b)",
        ":has([data-on])",
        ":has(.b:first-child)",
    ]
    .iter()
    .enumerate()
    {
        write!(css, "*{{--s{i}:0}}div{selector}{{--s{i}:{}}}", 1 << (i % 4)).unwrap();
    }
    UserAgentStylesheet::parse(&css)
}

struct Rng(u64);
impl Rng {
    fn pick(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as usize % n
    }

    fn class(&mut self) -> &'static str {
        ["", "a", "b", "a b"][self.pick(4)]
    }

    fn change(&mut self, doc: &mut BaseDocument, op: usize) {
        let divs = doc.query_selector_all("div").unwrap();
        let nodes = doc.query_selector_all("div, input").unwrap();
        let parent = divs[self.pick(divs.len())];
        if nodes.len() == 1 && op > 1 {
            return self.change(doc, 0);
        }
        let child = if nodes.len() == 1 {
            parent
        } else {
            nodes[1 + self.pick(nodes.len() - 1)]
        };
        let attr = |name: &str| QualName::new(None, ns!(), LocalName::from(name));
        match op {
            0 | 1 => {
                let count = if op == 0 { 1 } else { 2 + self.pick(2) };
                let mut m = doc.mutate();
                let mut insert = vec![];
                for _ in 0..count {
                    let input = self.pick(4) == 0;
                    let tag = if input { "input" } else { "div" };
                    let id = m.create_element(
                        QualName::new(None, ns!(html), LocalName::from(tag)),
                        vec![],
                    );
                    m.set_attribute(id, attr("class"), self.class());
                    if input {
                        m.set_attribute(id, attr("type"), "checkbox");
                        m.set_input_checked(id, self.pick(2) == 0);
                    }
                    insert.push(id);
                }
                let children = m.child_ids(parent);
                if let Some(&anchor) = children.get(self.pick(children.len() + 1)) {
                    m.insert_nodes_before(anchor, &insert);
                } else {
                    m.append_children(parent, &insert);
                }
            }
            2 if nodes.len() > 3 => doc.mutate().remove_node(child),
            // Moving a styled node into a hidden parent retains its old primary
            // style even without relative selectors. Keep move targets visible.
            3 if doc
                .get_node(parent)
                .unwrap()
                .primary_styles()
                .is_some_and(|s| !s.get_box().get_display().is_none()) =>
            {
                doc.mutate().append_children(parent, &[child])
            }
            4 | 8 => {
                let name = attr(if op == 4 { "data-on" } else { "hidden" });
                if doc
                    .get_node(child)
                    .unwrap()
                    .data
                    .has_attr(name.local.clone())
                {
                    doc.mutate().clear_attribute(child, name);
                } else {
                    doc.mutate().set_attribute(child, name, "");
                }
            }
            5 => {
                let inputs = doc.query_selector_all("input").unwrap();
                if inputs.is_empty() {
                    self.change(doc, 0);
                } else {
                    let id = inputs[self.pick(inputs.len())];
                    let checked = doc
                        .get_node(id)
                        .unwrap()
                        .element_data()
                        .unwrap()
                        .input_checked();
                    doc.mutate().set_input_checked(id, !checked);
                }
            }
            6 => {
                let p = doc.get_node(parent).unwrap();
                if let Some(text) = p
                    .children
                    .iter()
                    .map(|id| p.with(*id))
                    .find(|n| n.is_text_node())
                {
                    let (id, empty) = (text.id, text.text_content().is_empty());
                    doc.mutate().set_node_text(id, if empty { "x" } else { "" });
                } else {
                    let mut m = doc.mutate();
                    let text = m.create_text_node("x");
                    m.append_children(parent, &[text]);
                }
            }
            _ => doc
                .mutate()
                .set_attribute(child, attr("class"), self.class()),
        }
    }
}

// Serialize live checkedness, not the checkbox's reset default. All generated
// attribute values and text are simple tokens needing no HTML escaping.
fn markup(node: &Node, out: &mut String) {
    let Some(el) = node.element_data() else {
        out.push_str(&node.text_content());
        return;
    };
    write!(out, "<{}", el.name.local).unwrap();
    for attr in el.attrs() {
        write!(out, " {}=\"{}\"", attr.name.local, attr.value).unwrap();
    }
    if &*el.name.local == "input" {
        out.push_str(if el.input_checked() { " checked>" } else { ">" });
        return;
    }
    out.push('>');
    for id in &node.children {
        markup(node.with(*id), out);
    }
    out.push_str("</div>");
}

fn colours(doc: &BaseDocument) -> Vec<[u8; 3]> {
    doc.query_selector_all("div, input")
        .unwrap()
        .iter()
        .map(|id| {
            let styles = doc
                .get_node(*id)
                .unwrap()
                .primary_styles()
                .map(|s| (*s).clone())
                .unwrap_or_else(|| doc.resolve_undisplayed_style(*id).unwrap());
            let c = styles
                .get_background()
                .background_color
                .resolve_to_absolute(&AbsoluteColor::BLACK)
                .components;
            [c.0, c.1, c.2].map(|v| (v * 255.).round() as u8)
        })
        .collect()
}

#[test]
fn generated_has_matches_fresh() {
    let rules = sheet();
    let parse = |html: &str| {
        HtmlDocument::from_html(
            html,
            DocumentConfig {
                ua_stylesheets: vec![rules.clone()],
                font_ctx: Some(build_font_ctx([])),
                ..Default::default()
            },
        )
    };
    let mut seen = [0; 3];
    for seed in 1..=300 {
        let mut rng = Rng(seed);
        let mut doc = parse("<!doctype html><div id=root><div><input type=checkbox></div></div>");
        let root = doc.get_element_by_id("root").unwrap();
        for _ in 0..4 {
            rng.change(&mut doc, 0);
        }
        doc.resolve_stylist(0.0);
        for step in 0..12 {
            let op = rng.pick(9);
            rng.change(&mut doc, op);
            doc.resolve_stylist(0.0);
            let mut html = String::from("<!doctype html>");
            markup(doc.get_node(root).unwrap(), &mut html);
            let mut fresh = parse(&html);
            fresh.resolve_stylist(0.0);
            let expected = colours(&fresh);
            for colour in &expected {
                for i in 0..3 {
                    seen[i] |= colour[i];
                }
            }
            assert_eq!(
                colours(&doc),
                expected,
                "seed {seed} step {step} op {op}: {html}"
            );
        }
    }
    assert_eq!(seen, [15; 3], "each rule should have matched");
}
