use blitz_dom::{BaseDocument, DocumentConfig, LocalName, NodeId, QualName, local_name, ns};
use blitz_html::HtmlDocument;
use blitz_traits::events::{DomEvent, EventDispatchSource};
use blitz_traits::shell::{FileDialogFilter, ShellProvider};
use keyboard_types::Modifiers;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn load(attrs: &str) -> (BaseDocument, NodeId) {
    let html = format!("<!doctype html><form><input id=t {attrs}></form>");
    let mut doc = HtmlDocument::from_html(&html, DocumentConfig::default()).into_inner();
    doc.resolve_at_time_origin();
    let id = doc.query_selector("#t").unwrap().unwrap();
    (doc, id)
}

fn attr(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

fn compare(doc: &mut BaseDocument, id: NodeId, attrs: &str) {
    doc.resolve_at_time_origin();
    let (fresh, other) = load(attrs);
    let actual = doc.get_node(id).unwrap();
    let expected = fresh.get_node(other).unwrap();
    assert_eq!(actual.text_content(), expected.text_content(), "{attrs}");
    assert_eq!(actual.children.len(), expected.children.len(), "{attrs}");
    assert_eq!(actual.is_focussable(), expected.is_focussable(), "{attrs}");
    let a = actual.element_data().unwrap();
    let b = expected.element_data().unwrap();
    assert_eq!(
        std::mem::discriminant(&a.special_data),
        std::mem::discriminant(&b.special_data),
        "{attrs}"
    );
    assert_eq!(
        a.attr(local_name!("value")),
        b.attr(local_name!("value")),
        "{attrs}"
    );
    assert_eq!(
        a.text_input_data().map(|d| d.editor.raw_text()),
        b.text_input_data().map(|d| d.editor.raw_text()),
        "{attrs}"
    );
    assert_eq!(
        a.checkbox_input_checked(),
        b.checkbox_input_checked(),
        "{attrs}"
    );
    assert_eq!(checked(doc, "#t"), checked(&fresh, "#t"), "{attrs}");
    assert_eq!(
        actual.final_layout().size,
        expected.final_layout().size,
        "{attrs}"
    );
}

fn checked(doc: &BaseDocument, selector: &str) -> bool {
    doc.query_selector(&format!("{selector}:checked"))
        .unwrap()
        .is_some()
}

#[test]
fn button_label_follows_value() {
    for kind in ["button", "submit", "reset", "SuBmIt"] {
        let attrs = format!("type={kind}");
        let (mut doc, id) = load(&format!("{attrs} value=old"));
        doc.mutate().set_attribute(id, attr("value"), "longer");
        compare(&mut doc, id, &format!("{attrs} value=longer"));
        doc.mutate().clear_attribute(id, attr("value"));
        compare(&mut doc, id, &attrs);
        doc.mutate().set_attribute(id, attr("value"), "new");
        compare(&mut doc, id, &format!("{attrs} value=new"));
    }
}

fn reattach(attrs: &str) {
    let (mut doc, id) = load(attrs);
    let mut m = doc.mutate();
    let form = m.parent_id(id).unwrap();
    let children = m.child_ids(id);
    m.remove_node(id);
    m.append_children(form, &[id]);
    assert_eq!(m.child_ids(id), children);
    drop(m);
    compare(&mut doc, id, attrs);
}

#[test]
fn reattach_button() {
    reattach("type=button value=v");
}

#[test]
fn reattach_file() {
    reattach("type=file");
}

#[test]
fn file_children_removed_before_mutator_flush() {
    let (mut doc, id) = load("type=button value=v");
    let mut m = doc.mutate();
    m.set_attribute(id, attr("type"), "file");
    m.set_attribute(id, attr("type"), "reset");
    drop(m);
    compare(&mut doc, id, "type=reset value=v");
}

#[test]
fn reattach_file_after_removing_its_label() {
    let (mut doc, id) = load("type=file");
    let mut m = doc.mutate();
    let form = m.parent_id(id).unwrap();
    m.remove_node(id);
    if let Some(label) = m.last_child_id(id) {
        m.remove_node(label);
    }
    m.append_children(form, &[id]);
    drop(m);
    compare(&mut doc, id, "type=file");
}

#[test]
fn type_changes_rebuild_controls() {
    for (from, to) in [
        ("button", "file"),
        ("file", "text"),
        ("week", "reset"),
        ("email", "hidden"),
        ("hidden", "text"),
        ("radio", "search"),
        ("text", "checkbox"),
        ("checkbox", "text"),
    ] {
        let (mut doc, id) = load(&format!("type={from} checked value=v"));
        doc.mutate().set_attribute(id, attr("type"), to);
        compare(&mut doc, id, &format!("type={to} checked value=v"));
    }
}

#[test]
fn removing_type_only_removes_generated_children() {
    let (mut doc, id) = load("type=submit value=v");
    let mut m = doc.mutate();
    let child = m.create_text_node("author");
    m.prepend_nodes(id, &[child]);
    m.set_attribute(id, attr("value"), "new");
    m.clear_attribute(id, attr("type"));
    assert_eq!(m.child_ids(id).as_slice(), &[child]);
    assert_eq!(m.doc.get_node(child).unwrap().text_content(), "author");
    m.remove_node(child);
    drop(m);
    compare(&mut doc, id, "value=new");
}

#[test]
fn moved_label_no_longer_belongs_to_the_input() {
    let (mut doc, id) = load("type=button value=old");
    let mut m = doc.mutate();
    let form = m.parent_id(id).unwrap();
    let label = m.child_ids(id)[0];
    m.append_children(form, &[label]);
    m.set_attribute(id, attr("value"), "new");
    assert_eq!(m.doc.get_node(label).unwrap().text_content(), "old");
    m.clear_attribute(id, attr("value"));
    assert_eq!(m.parent_id(label), Some(form));
    m.remove_node(label);
    drop(m);
    compare(&mut doc, id, "type=button");
}

#[test]
fn changing_value_mode_uses_live_text() {
    for (kind, edited, expected) in [
        ("submit", "live", "live"),
        ("checkbox", "live", "live"),
        ("hidden", "live", "live"),
        ("reset", "", "old"),
        ("file", "live", "old"),
    ] {
        let (mut doc, id) = load("value=old");
        doc.with_text_input(id, |mut driver| {
            driver.select_all();
            driver.insert_or_replace_selection(edited);
        });
        doc.mutate().set_attribute(id, attr("type"), kind);
        compare(&mut doc, id, &format!("type={kind} value={expected}"));
        doc.mutate().clear_attribute(id, attr("type"));
        compare(&mut doc, id, &format!("value={expected}"));
    }
}

#[test]
fn focused_editor_to_file_and_back() {
    struct Shell(AtomicBool);
    impl ShellProvider for Shell {
        fn set_ime_enabled(&self, enabled: bool) {
            self.0.store(enabled, Ordering::Relaxed);
        }

        fn open_file_dialog(
            &self,
            _: bool,
            _: Option<FileDialogFilter>,
        ) -> Vec<std::path::PathBuf> {
            vec!["selected.txt".into()]
        }
    }
    let shell = Arc::new(Shell(AtomicBool::new(false)));
    let config = DocumentConfig {
        shell_provider: Some(shell.clone()),
        ..Default::default()
    };
    let mut doc =
        HtmlDocument::from_html("<!doctype html><form><input id=t></form>", config).into_inner();
    doc.resolve_at_time_origin();
    let id = doc.query_selector("#t").unwrap().unwrap();
    doc.set_focus_to(id);
    assert!(shell.0.load(Ordering::Relaxed));
    doc.mutate().set_attribute(id, attr("type"), "file");
    assert!(!shell.0.load(Ordering::Relaxed));
    compare(&mut doc, id, "type=file");
    // File inputs only have a picker with the file-input feature enabled.
    if !doc.get_node(id).unwrap().children.is_empty() {
        let click = doc
            .get_node(id)
            .unwrap()
            .synthetic_click_event(Modifiers::empty());
        let mut event = DomEvent::new(id, click, EventDispatchSource::UserAgent, doc.frame_time());
        doc.handle_dom_event(&mut event, false);
        assert!(
            doc.get_node(id)
                .unwrap()
                .text_content()
                .contains("selected.txt")
        );
    }
    doc.mutate().clear_attribute(id, attr("type"));
    compare(&mut doc, id, "");
    assert!(shell.0.load(Ordering::Relaxed));
}

#[test]
fn hidden_input_loses_focus_and_editor() {
    let (mut doc, id) = load("type=email");
    let unfocused = doc.get_focussed_node_id();
    doc.set_focus_to(id);
    assert_eq!(doc.get_focussed_node_id(), Some(id));
    doc.mutate().set_attribute(id, attr("type"), "hidden");
    assert_eq!(doc.get_focussed_node_id(), unfocused);
    assert!(!doc.get_node(id).unwrap().is_focussable());
    compare(&mut doc, id, "type=hidden");
}

#[test]
fn checked_is_boolean() {
    for value in ["", "checked", "false"] {
        let (mut doc, id) = load("type=checkbox");
        doc.mutate().set_attribute(id, attr("checked"), value);
        compare(&mut doc, id, &format!("type=checkbox checked='{value}'"));
        doc.mutate().clear_attribute(id, attr("checked"));
        compare(&mut doc, id, "type=checkbox");
    }
}

#[test]
fn dirty_checkedness_lasts_until_form_reset() {
    let (mut doc, id) = load("type=checkbox checked");
    BaseDocument::toggle_checkbox(doc.get_node_mut(id).unwrap().element_data_mut().unwrap());
    doc.mutate().set_attribute(id, attr("checked"), "true");
    assert!(!checked(&doc, "#t"));
    doc.mutate().clear_attribute(id, attr("checked"));
    let form = doc.query_selector("form").unwrap().unwrap();
    doc.reset_form(form);
    doc.mutate().set_attribute(id, attr("checked"), "");
    compare(&mut doc, id, "type=checkbox checked");
}

#[test]
fn checked_property_is_not_the_reset_default() {
    let (mut doc, id) = load("type=checkbox checked");
    doc.mutate().set_input_checked(id, false);
    assert!(!checked(&doc, "#t"));
    assert_eq!(
        doc.get_node(id).unwrap().attr(local_name!("checked")),
        Some("")
    );
    doc.mutate().set_input_checked(id, true);
    doc.mutate().clear_attribute(id, attr("checked"));
    assert!(checked(&doc, "#t"));
    doc.mutate().clear_attribute(id, attr("type"));
    compare(&mut doc, id, "");
    doc.mutate().set_attribute(id, attr("type"), "checkbox");
    assert!(checked(&doc, "#t"));
    assert_eq!(doc.get_node(id).unwrap().attr(local_name!("checked")), None);
    let form = doc.query_selector("form").unwrap().unwrap();
    doc.reset_form(form);
    compare(&mut doc, id, "type=checkbox");
}

#[test]
fn radio_group_respects_type_and_owner() {
    let (mut doc, id) = load(
        "type=radio name=g><input id=b type=radio name=g checked>\
        <input id=c type=checkbox name=g checked>\
        </form><form><input id=r type=radio name=g checked",
    );
    doc.mutate().set_input_checked(id, true);
    assert!(checked(&doc, "#t"));
    assert!(!checked(&doc, "#b"));
    assert!(checked(&doc, "#c"));
    assert!(checked(&doc, "#r"));
}

#[test]
fn checked_radio_excludes_its_peers() {
    let (mut doc, id) = load("type=radio name=g><input id=b type=radio name=g checked");
    doc.mutate().set_attribute(id, attr("checked"), "true");
    assert!(checked(&doc, "#t"));
    assert!(!checked(&doc, "#b"));
    doc.mutate().clear_attribute(id, attr("checked"));
    assert!(!checked(&doc, "#t"));
    doc.mutate().set_attribute(id, attr("checked"), "");
    assert!(checked(&doc, "#t"));
    let b = doc.query_selector("#b").unwrap().unwrap();
    doc.mutate().clear_attribute(b, attr("checked"));
    doc.mutate().set_attribute(b, attr("checked"), "");
    assert!(!checked(&doc, "#t"));
    assert!(checked(&doc, "#b"));
    let form = doc.query_selector("form").unwrap().unwrap();
    doc.mutate().set_input_checked(id, true);
    assert!(checked(&doc, "#t") && !checked(&doc, "#b"));
    // Both have the attribute. The last one in tree order wins.
    doc.reset_form(form);
    assert!(checked(&doc, "#b") && !checked(&doc, "#t"));
}

#[test]
fn cloned_input_owns_its_cloned_children() {
    for attrs in ["type=button value=old", "type=file"] {
        let (mut doc, id) = load(attrs);
        let mut m = doc.mutate();
        let form = m.parent_id(id).unwrap();
        let clone = m.deep_clone_node(id);
        m.append_children(form, &[clone]);
        m.remove_and_drop_node(id);
        drop(m);
        compare(&mut doc, clone, attrs);
        doc.mutate().set_attribute(clone, attr("type"), "submit");
        doc.mutate().set_attribute(clone, attr("value"), "new");
        compare(&mut doc, clone, "type=submit value=new");
    }
}

#[test]
fn rewriting_checked_does_not_move_the_radio() {
    let html = "<input type=radio name=g checked id=a><input type=radio name=g checked id=b>";
    let mut doc = HtmlDocument::from_html(html, DocumentConfig::default()).into_inner();
    let a = doc.query_selector("#a").unwrap().unwrap();
    let b = doc.query_selector("#b").unwrap().unwrap();
    doc.mutate().set_input_checked(b, true);
    assert!(checked(&doc, "#b") && !checked(&doc, "#a"));
    doc.mutate().set_attribute(a, attr("checked"), "checked");
    assert!(checked(&doc, "#b") && !checked(&doc, "#a"));
    doc.mutate().clear_attribute(a, attr("checked"));
    doc.mutate().set_attribute(a, attr("checked"), "");
    assert!(checked(&doc, "#a") && !checked(&doc, "#b"));
}

#[test]
fn an_option_can_carry_the_checked_state() {
    let html = "<select><option id=o>x</select>";
    let mut doc = HtmlDocument::from_html(html, DocumentConfig::default()).into_inner();
    let option = doc.query_selector("#o").unwrap().unwrap();
    for on in [true, false] {
        let element = doc.get_node_mut(option).unwrap().element_data_mut();
        element.unwrap().set_checkbox_input_checked(on);
        assert_eq!(checked(&doc, "#o"), on);
        assert_eq!(
            doc.get_node(option)
                .unwrap()
                .element_data()
                .unwrap()
                .checkbox_input_checked(),
            None
        );
    }
}

#[test]
fn the_case_of_type_does_not_reset_the_control() {
    let (mut doc, id) = load("value=old");
    let live = |doc: &BaseDocument| {
        let element = doc.get_node(id).unwrap().element_data().unwrap();
        let editor = &element.text_input_data().unwrap().editor;
        (
            editor.raw_text().to_owned(),
            element.attr(local_name!("value")).map(str::to_owned),
        )
    };
    doc.with_text_input(id, |mut driver| {
        driver.select_all();
        driver.insert_or_replace_selection("new");
    });
    for kind in ["TEXT", "text", "Search"] {
        doc.mutate().set_attribute(id, attr("type"), kind);
        assert_eq!(live(&doc), ("new".into(), Some("old".into())), "{kind}");
    }
    let (mut doc, id) = load("type=checkbox checked");
    doc.mutate().set_attribute(id, attr("type"), "CheckBox");
    assert!(checked(&doc, "#t"));
}
