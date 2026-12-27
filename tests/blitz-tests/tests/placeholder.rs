use anyrender::{Paint, Scene, recording::RenderCommand};
use blitz_dom::{BaseDocument, CopyStyleGetters, LocalName, NodeId, QualName, local_name, ns};
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;
use blitz_traits::events::BlitzImeEvent;
use blitz_traits::shell::{ColorScheme, Viewport};
use keyboard_types::{Key, NamedKey};
use style::selector_parser::PseudoElement;

fn load(control: &str) -> Harness {
    Harness::from_html(&format!(
        "<style>:placeholder-shown {{ color: red }} :placeholder-shown + div span {{ color: blue }}
         ::placeholder {{ color: red; opacity: .5; font-size: 22px }} </style>
         <form>{control}<div><span></span></div></form>"
    ))
}

fn id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

fn attr(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

fn shown(doc: &BaseDocument) -> bool {
    doc.query_selector("#t:placeholder-shown")
        .unwrap()
        .is_some()
}

fn input<'a>(doc: &'a BaseDocument, selector: &str) -> &'a blitz_dom::node::TextInputData {
    doc.get_node(id(doc, selector))
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
}

#[test]
fn lazy_pseudo_style_applies_rules_over_inheritance() {
    let h = Harness::from_html(
        "<style>input::placeholder {color:red} div {color:blue}</style><input><div></div>",
    );
    let doc = h.base();
    let field = id(&doc, "input");
    let div = id(&doc, "div");
    let placeholder = doc
        .lazy_pseudo_style(field, &PseudoElement::Placeholder)
        .unwrap();
    assert_eq!(
        placeholder.clone_color().raw_components()[..3],
        [1., 0., 0.]
    );
    let inherited = doc
        .lazy_pseudo_style(div, &PseudoElement::Placeholder)
        .unwrap();
    assert_eq!(
        inherited.clone_color(),
        doc.get_node(div)
            .unwrap()
            .primary_styles()
            .unwrap()
            .clone_color()
    );
    assert!(
        doc.lazy_pseudo_style(field, &PseudoElement::Before)
            .is_none()
    );
}

#[test]
fn text_inputs_lay_their_placeholder_out_in_its_style() {
    let h = Harness::from_html("<style>input::placeholder,textarea::placeholder {color:red; text-transform:uppercase}</style>
        <input type=PaSsWoRd placeholder='Em&#13;&#10;ail'><textarea placeholder='Mes&#13;&#10;sage'></textarea><input id=plain>");
    let doc = h.base();
    for (selector, text, lines) in [("input", "EMAIL", 1), ("textarea", "MES\nSAGE", 2)] {
        let hint = input(&doc, selector).placeholder.as_ref().unwrap();
        assert_eq!(hint.editor.displayed_text(), text);
        assert_eq!(hint.editor.try_layout().unwrap().len(), lines);
        assert_eq!(hint.style.clone_color().raw_components()[..3], [1., 0., 0.]);
    }
    assert!(input(&doc, "#plain").placeholder.is_none());
}

fn scene(doc: &mut BaseDocument) -> Scene {
    let mut scene = Scene::new();
    paint_scene(&mut scene, doc, 1.0, 800, 600, 0, 0);
    scene
}

fn compare(doc: &mut BaseDocument, control: &str) {
    doc.resolve_at_time_origin();
    let mut fresh = load(control);
    let mut other = fresh.base_mut();
    assert_eq!(shown(doc), shown(&other), "{control}");
    if !shown(doc)
        && let Some(data) = doc
            .get_node(id(doc, "#t"))
            .unwrap()
            .element_data()
            .unwrap()
            .text_input_data()
    {
        assert!(data.placeholder.is_none());
    }
    for selector in ["#t", "span"] {
        let color = |d: &BaseDocument| {
            d.get_node(id(d, selector))
                .unwrap()
                .primary_styles()
                .map(|s| s.clone_color())
        };
        assert_eq!(color(doc), color(&other), "{control} {selector}");
    }
    let runs = |d: &mut BaseDocument| {
        scene(d)
            .commands
            .into_iter()
            .filter_map(|cmd| match cmd {
                RenderCommand::GlyphRun(g) => Some((
                    g.font_size,
                    g.glyphs.iter().map(|glyph| glyph.id).collect::<Vec<_>>(),
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(runs(doc), runs(&mut other), "{control}");
}

#[test]
fn placeholder_shown_depends_on_presence_type_and_value() {
    for kind in [
        "text", "SeArCh", "tel", "url", "email", "PASSWORD", "number", "unknown",
    ] {
        let h = load(&format!("<input id=t type={kind} placeholder=''>"));
        assert!(shown(&h.base()), "{kind}");
        assert!(input(&h.base(), "#t").placeholder.is_none());
    }
    for kind in [
        "date",
        "checkbox",
        "HIDDEN",
        "button",
        "color",
        "file",
        "range",
        "radio",
        "submit",
        "reset",
        "time",
        "image",
        "datetime-local",
        "month",
        "week",
    ] {
        let h = load(&format!("<input id=t type={kind} placeholder=x>"));
        assert!(!shown(&h.base()), "{kind}");
    }
    assert!(shown(
        &load("<textarea id=t placeholder></textarea>").base()
    ));
    assert!(!shown(
        &load("<textarea id=t placeholder>x</textarea>").base()
    ));
    assert!(!shown(&load("<input id=t>").base()));
}

#[test]
fn focused_placeholder_paints_without_becoming_the_value() {
    for control in [
        "<input id=t name=a type=password placeholder=Email>",
        "<textarea id=t name=a placeholder=Message></textarea>",
    ] {
        let mut h = load(control);
        h.click("#t");
        let mut doc = h.base_mut();
        let node = doc.get_node(id(&doc, "#t")).unwrap();
        assert_eq!(node.text_content(), "");
        let editor = &node
            .element_data()
            .unwrap()
            .text_input_data()
            .unwrap()
            .editor;
        assert_eq!(editor.raw_text(), "");
        assert_eq!(editor.selection_focus(), 0);
        assert!(editor.selected_text().is_none());
        let entries = doc.construct_form_entry_list(id(&doc, "form"), None);
        assert_eq!(entries.0[0].value.as_ref(), "");
        let scene = scene(&mut doc);
        let hint = scene.commands.iter().position(|cmd| {
            let RenderCommand::GlyphRun(g) = cmd else { return false };
            g.font_size == 22.0 && matches!(g.brush, Paint::Solid(c) if c.to_rgba8().to_u8_array() == [255, 0, 0, 128])
        }).unwrap();
        assert!(scene.commands[hint + 1..].iter().any(|cmd| {
            let RenderCommand::Fill(f) = cmd else {
                return false;
            };
            matches!(f.brush, Paint::Solid(c) if c.to_rgba8().to_u8_array() == [255, 0, 0, 255])
        }));
        assert!(shown(&doc));
    }
}

#[test]
fn password_preedit_displaces_hint_until_reset() {
    let empty = "<input id=t autofocus type=password placeholder=Hint>";
    let mut h = load(empty);
    h.ime(BlitzImeEvent::Preedit("x".into(), Some((1, 1))));
    assert!(input(&h.base(), "#t").editor.text().is_empty());
    compare(
        &mut h.base_mut(),
        "<input id=t autofocus type=password placeholder=Hint value=x>",
    );
    let mut doc = h.base_mut();
    let t = id(&doc, "#t");
    let clone = doc.deep_clone_node(t);
    doc.mutate().set_attribute(clone, attr("id"), "clone");
    doc.mutate().clear_attribute(clone, attr("autofocus"));
    let form = id(&doc, "form");
    doc.mutate().append_children(form, &[clone]);
    doc.resolve_at_time_origin();
    assert!(
        doc.query_selector("#clone:placeholder-shown")
            .unwrap()
            .is_some()
    );
    doc.mutate().remove_and_drop_node(clone);
    doc.reset_form(form);
    compare(&mut doc, empty);
}

#[test]
fn textarea_children_count_until_the_editor_has_the_value() {
    let mut h = load("<textarea id=t placeholder=Hint></textarea>");
    let mut doc = h.base_mut();
    let (t, form) = (id(&doc, "#t"), id(&doc, "form"));
    let shown = |doc: &BaseDocument, id| {
        let all = doc.query_selector_all("textarea:placeholder-shown");
        all.unwrap().contains(&id)
    };
    let child = doc.create_text_node("x");
    // The editor of a laid-out control holds the value. Only the caller changes it.
    doc.mutate().append_children(t, &[child]);
    assert!(shown(&doc, t));
    let bare = {
        let mut m = doc.mutate();
        let name = QualName::new(None, ns!(html), local_name!("textarea"));
        let bare = m.create_element(name, vec![]);
        m.set_attribute(bare, attr("placeholder"), "Hint");
        m.append_children(form, &[bare]);
        bare
    };
    assert!(shown(&doc, bare));
    doc.mutate().append_children(bare, &[child]);
    assert!(!shown(&doc, bare));
    doc.mutate().set_node_text(child, "");
    assert!(shown(&doc, bare));
}

#[test]
fn textarea_script_value_and_hidden_hint() {
    let empty = "<textarea id=t placeholder=Hint></textarea>";
    let mut h = load(empty);
    let mut doc = h.base_mut();
    let t = id(&doc, "#t");
    doc.mutate().set_attribute(t, attr("value"), "text");
    compare(&mut doc, "<textarea id=t placeholder=Hint>text</textarea>");
    doc.mutate().set_attribute(t, attr("value"), "");
    compare(&mut doc, empty);
    doc.mutate().set_attribute(t, attr("hidden"), "");
    compare(
        &mut doc,
        "<textarea hidden id=t placeholder=Hint></textarea>",
    );
    assert!(input(&doc, "#t").placeholder.is_none());
    doc.mutate().set_attribute(t, attr("placeholder"), "other");
    doc.mutate().clear_attribute(t, attr("hidden"));
    compare(&mut doc, "<textarea id=t placeholder=other></textarea>");
}

#[test]
fn preedit_cleared_by_script_or_type_change() {
    for (attr_name, value, markup) in [(
        "type",
        Some("text"),
        "<input id=t type=text placeholder=Hint>",
    )] {
        let mut h = load("<input id=t autofocus type=password placeholder=Hint value=''>");
        h.ime(BlitzImeEvent::Preedit("x".into(), Some((1, 1))));
        let mut doc = h.base_mut();
        let t = id(&doc, "#t");
        if let Some(value) = value {
            doc.mutate().set_attribute(t, attr(attr_name), value);
        } else {
            doc.mutate().clear_attribute(t, attr(attr_name));
        }
        compare(&mut doc, markup);
    }
}

#[test]
fn moving_hiding_and_cloning_preserve_live_state() {
    let css = "<style>section ::placeholder {font-size:31px}</style>";
    let mut h = load(&format!(
        "{css}<input id=t placeholder=Email><section hidden></section>"
    ));
    let mut doc = h.base_mut();
    let t = id(&doc, "#t");
    let section = id(&doc, "section");
    doc.mutate().append_children(section, &[t]);
    compare(
        &mut doc,
        &format!("{css}<section hidden><input id=t placeholder=Email></section>"),
    );
    assert!(input(&doc, "#t").placeholder.is_none());
    doc.mutate().clear_attribute(section, attr("hidden"));
    let visible = format!("{css}<section><input id=t placeholder=Email></section>");
    compare(&mut doc, &visible);
    let clone = doc.deep_clone_node(t);
    doc.mutate().replace_node_with(t, &[clone]);
    compare(&mut doc, &visible);
    doc.with_text_input(clone, |mut d| d.insert_or_replace_selection("x"));
    let filled = doc.deep_clone_node(clone);
    doc.mutate().replace_node_with(clone, &[filled]);
    compare(
        &mut doc,
        &format!("{css}<section><input id=t placeholder=Email value=x></section>"),
    );
}

#[test]
fn pseudo_only_style_width_and_scale_changes() {
    let css = "<style>.large::placeholder {font:30px/40px monospace;letter-spacing:3px}</style>";
    let mut h = load(&format!(
        "{css}<textarea id=t placeholder='aa bb cc'></textarea>"
    ));
    let mut doc = h.base_mut();
    let t = id(&doc, "#t");
    doc.mutate().set_attribute(t, attr("class"), "large");
    compare(
        &mut doc,
        &format!("{css}<textarea id=t class=large placeholder='aa bb cc'></textarea>"),
    );
    doc.mutate().set_attribute(t, attr("style"), "width:70px");
    let markup = format!(
        "{css}<textarea id=t class=large style='width:70px' placeholder='aa bb cc'></textarea>"
    );
    compare(&mut doc, &markup);
    let metrics = |doc: &BaseDocument| {
        let layout = input(doc, "#t")
            .placeholder
            .as_ref()
            .unwrap()
            .editor
            .try_layout()
            .unwrap();
        (
            layout.len(),
            layout.scale(),
            layout.height(),
            layout.width(),
        )
    };
    assert_eq!(metrics(&doc).0, 3);
    assert_eq!(metrics(&doc).2, 120.);
    doc.set_viewport(Viewport::new(1600, 1200, 2., ColorScheme::Light));
    doc.resolve_at_time_origin();
    let fresh = Harness::from_html_with(
        &markup,
        blitz_test_harness::HarnessOptions {
            scale: 2.,
            ..Default::default()
        },
    );
    assert_eq!(metrics(&doc).1, 2.0);
    assert_eq!(metrics(&doc).2, 240.0);
    assert_eq!(metrics(&doc), metrics(&fresh.base()));
}

#[test]
fn editing_and_reset_restyle_sibling_subtree() {
    let empty = "<input autofocus id=t placeholder=Email>";
    let filled = "<input autofocus id=t placeholder=Email value=x>";
    let mut h = load(empty);
    h.press(Key::Character("x".into()));
    compare(&mut h.base_mut(), filled);
    h.press(Key::Named(NamedKey::Home));
    h.press(Key::Named(NamedKey::Delete));
    compare(&mut h.base_mut(), empty);
    h.ime(BlitzImeEvent::Preedit("x".into(), Some((1, 1))));
    compare(&mut h.base_mut(), filled);
    h.ime(BlitzImeEvent::Disabled);
    compare(&mut h.base_mut(), empty);
    let mut doc = h.base_mut();
    let t = id(&doc, "#t");
    doc.with_text_input(t, |mut driver| driver.insert_or_replace_selection("x"));
    compare(&mut doc, filled);
    let form = id(&doc, "form");
    doc.reset_form(form);
    compare(&mut doc, empty);
}

#[test]
fn single_line_alignment_and_unstyled_transitions() {
    let markup = "<input id=t style='width:180px;direction:rtl' placeholder=abc>";
    let mut h = Harness::from_html(markup);
    h.click("#t");
    let mut doc = h.base_mut();
    let t = id(&doc, "#t");
    assert_eq!(input(&doc, "#t").scroll_offset, 0.0);
    let hint = input(&doc, "#t").placeholder.as_ref().unwrap();
    assert_eq!(hint.style.clone_color().raw_components()[0], 117. / 255.);
    let offset = |d: &BaseDocument| {
        let hint = input(d, "#t").placeholder.as_ref().unwrap();
        let layout = hint.editor.try_layout().unwrap();
        assert_eq!(layout.len(), 1);
        layout.get(0).unwrap().metrics().offset
    };
    assert!(offset(&doc) > 100.);
    doc.with_text_input(t, |mut driver| driver.insert_or_replace_selection("x"));
    assert!(input(&doc, "#t").placeholder.is_none());
    doc.resolve_at_time_origin();
    assert!(!shown(&doc));
    doc.with_text_input(t, |mut driver| driver.insert_or_replace_selection("y"));
    assert!(!doc.root_element().has_dirty_descendants());
    doc.with_text_input(t, |mut driver| {
        driver.select_all();
        driver.delete_selection();
    });
    doc.resolve_at_time_origin();
    assert_eq!(offset(&doc), offset(&Harness::from_html(markup).base()));
    doc.mutate().set_attribute(
        t,
        attr("placeholder"),
        "some long words that would otherwise wrap",
    );
    doc.resolve_at_time_origin();
    assert!(offset(&doc) < 0.);
}

#[test]
fn rtl_caret_and_overflow_stay_inside_the_clip() {
    let mut h = Harness::from_html("<style>body {margin:0} input {display:block; width:60px; height:24px; padding:0; border:none; outline:none; direction:rtl; caret-color:red} input::placeholder {color:blue;line-height:100px}</style>
        <input autofocus placeholder='long long long long'>");
    let buffer = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut h.base_mut(), 1., 100, 32, 0, 0),
        100,
        32,
    );
    let mut caret = false;
    let mut hint = false;
    for (i, pixel) in buffer.as_chunks::<4>().0.iter().enumerate() {
        let x = i % 100;
        caret |= (58..60).contains(&x) && pixel[0] > 200 && pixel[1] < 50 && pixel[2] < 50;
        hint |= pixel[2] > pixel[0];
        if x >= 60 {
            assert_eq!(pixel[2], pixel[0]);
        }
    }
    assert!(hint);
    assert!(caret);
}

#[test]
fn attribute_changes_match_a_fresh_parse() {
    let mut h = load("<input id=t>");
    let mut doc = h.base_mut();
    let t = id(&doc, "#t");
    for (name, value, attrs) in [
        ("placeholder", Some(""), "placeholder"),
        ("placeholder", Some("a"), "placeholder=a"),
        ("placeholder", Some("abc"), "placeholder=abc"),
        ("value", Some("x"), "placeholder=abc value=x"),
        ("value", None, "placeholder=abc"),
        ("type", Some("checkbox"), "placeholder=abc type=checkbox"),
        ("type", Some("Other"), "placeholder=abc type=Other"),
        ("placeholder", None, "type=Other"),
    ] {
        if let Some(value) = value {
            doc.mutate().set_attribute(t, attr(name), value);
        } else {
            doc.mutate().clear_attribute(t, attr(name));
        }
        compare(&mut doc, &format!("<input id=t {attrs}>"));
    }
}

#[test]
fn restyling_the_control_rebuilds_only_a_changed_hint() {
    let css = "<style>input{border-color:red} .c::placeholder{color:blue} .o::placeholder{opacity:.5}\
        .l::placeholder{line-height:40px}</style>";
    let mut h = load(&format!("{css}<input id=t placeholder=Hint>"));
    let mut doc = h.base_mut();
    let t = id(&doc, "#t");
    doc.resolve_at_time_origin();
    let hint = |doc: &BaseDocument| -> *const _ {
        &*input(doc, "#t").placeholder.as_ref().unwrap().editor
    };
    let before = hint(&doc);
    doc.mutate()
        .set_attribute(t, attr("style"), "border-color:green");
    doc.resolve_at_time_origin();
    assert!(
        std::ptr::eq(before, hint(&doc)),
        "the hint was laid out again"
    );
    doc.mutate().clear_attribute(t, attr("style"));
    for class in ["c", "o", "l"] {
        doc.mutate().set_attribute(t, attr("class"), class);
        compare(
            &mut doc,
            &format!("{css}<input id=t class={class} placeholder=Hint>"),
        );
        let style = &input(&doc, "#t").placeholder.as_ref().unwrap().style;
        let new = doc.lazy_pseudo_style(t, &PseudoElement::Placeholder);
        let new = new.unwrap();
        assert_eq!(style.clone_color(), new.clone_color(), "{class}");
        assert_eq!(style.clone_opacity(), new.clone_opacity(), "{class}");
        assert_eq!(
            style.clone_line_height(),
            new.clone_line_height(),
            "{class}"
        );
    }
}
