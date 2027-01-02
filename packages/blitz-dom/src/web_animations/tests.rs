use super::AnimationAction::*;
use super::*;
use crate::{Attribute, DocumentConfig, qual_name};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::time::Duration;
use style::values::computed::Display;

fn document(style: &str) -> (BaseDocument, NodeId, NodeId) {
    let mut doc = BaseDocument::new(DocumentConfig {
        viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
        ..Default::default()
    });
    let root = doc.root_node().id;
    let mut dom = doc.mutate();
    let html = dom.create_element(qual_name!("html", html), vec![]);
    let body = dom.create_element(qual_name!("body", html), vec![]);
    let parent = dom.create_element(
        qual_name!("div"),
        vec![Attribute {
            name: qual_name!("style"),
            value: style.into(),
        }],
    );
    let child = dom.create_element(qual_name!("div"), vec![]);
    dom.append_children(parent, &[child]);
    dom.append_children(body, &[parent]);
    dom.append_children(html, &[body]);
    dom.append_children(root, &[html]);
    drop(dom);
    doc.resolve_at_frame_time();
    (doc, parent, child)
}

fn animate(
    doc: &mut BaseDocument,
    target: NodeId,
    name: &str,
    from: &str,
    to: &str,
    op: &str,
) -> u64 {
    let frames = [(0.0, from), (1.0, to)].map(|(offset, value)| {
        doc.web_keyframe(offset, "linear", op, [(name, value)])
            .unwrap()
    });
    let id = doc
        .add_web_animation(target, frames.into(), 1000.0, "both", "linear")
        .unwrap();
    doc.web_animation(id, Pause).unwrap();
    doc.web_animation(id, Seek(500.0)).unwrap();
    id
}

#[test]
fn phases_and_fills() {
    let (mut doc, target, _) = document("");
    for (fill, before, after) in [
        ("none", false, false),
        ("auto", false, false),
        ("backwards", true, false),
        ("forwards", false, true),
        ("both", true, true),
    ] {
        for duration in [0.0, 100.0] {
            let id = doc
                .add_web_animation(target, vec![], duration, fill, "linear")
                .unwrap();
            let mut progress = |ms| {
                doc.web_animation(id, Seek(ms)).unwrap();
                doc.web_animations
                    .last()
                    .unwrap()
                    .progress(doc.animation_time())
                    .map(|v| v.0)
            };
            assert_eq!(progress(-1.0), before.then_some(0.0));
            if duration > 0.0 {
                assert_eq!(progress(0.0), Some(0.0));
                assert_eq!(progress(50.0), Some(0.5));
            }
            assert_eq!(progress(duration), after.then_some(1.0));
            assert_eq!(progress(duration + 1.0), after.then_some(1.0));
        }
    }
}

#[test]
fn step_before_flag_and_invalid_easing() {
    let (mut doc, target, _) = document("");
    assert!(doc.web_keyframe(0.0, "steps(0)", "auto", []).is_none());
    assert!(
        doc.add_web_animation(target, vec![], 1.0, "both", "linear junk")
            .is_none()
    );
    let id = doc
        .add_web_animation(target, vec![], 100.0, "both", "steps(2, start)")
        .unwrap();
    assert_eq!(doc.web_animations[0].progress(0.0), Some((0.5, false)));
    doc.web_animation(id, Seek(-1.0)).unwrap();
    assert_eq!(doc.web_animations[0].progress(0.0), Some((0.0, true)));
}

#[test]
fn effect_extrapolation_and_keyframe_easing() {
    let (mut doc, target, _) = document("");
    for (easing, expected) in [
        ("cubic-bezier(0, -0.56666667, 1, -0.56666667)", "-30px"),
        ("cubic-bezier(0, 1.83333333, 1, 1.83333333)", "150px"),
    ] {
        let frames = [(0.0, "0px"), (1.0, "100px")].map(|(offset, value)| {
            doc.web_keyframe(offset, "linear", "auto", [("outline-offset", value)])
                .unwrap()
        });
        let id = doc
            .add_web_animation(target, frames.into(), 1000.0, "both", easing)
            .unwrap();
        doc.web_animation(id, Seek(500.0)).unwrap();
        doc.resolve_at_frame_time();
        assert_eq!(doc.resolved_style_value(target, "outline-offset"), expected);
        doc.remove_web_animation(id);
    }
    let first = doc
        .web_keyframe(0.0, "steps(2, end)", "auto", [("opacity", "0")])
        .unwrap();
    let last = doc
        .web_keyframe(1.0, "linear", "auto", [("opacity", "1")])
        .unwrap();
    let id = doc
        .add_web_animation(target, vec![first, last], 1000.0, "both", "linear")
        .unwrap();
    doc.web_animation(id, Seek(400.0)).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0");
}

#[test]
fn missing_endpoints_use_underlying_per_property() {
    let (mut doc, target, _) = document("outline-offset:10px; opacity:0.5");
    let middle = doc
        .web_keyframe(0.5, "linear", "auto", [("outline-offset", "30px")])
        .unwrap();
    let end = doc
        .web_keyframe(1.0, "linear", "auto", [("opacity", "1")])
        .unwrap();
    let id = doc
        .add_web_animation(target, vec![middle, end], 1000.0, "both", "linear")
        .unwrap();
    for (time, opacity) in [(250.0, "0.625"), (750.0, "0.875")] {
        doc.web_animation(id, Seek(time)).unwrap();
        doc.resolve_at_frame_time();
        assert_eq!(doc.resolved_style_value(target, "outline-offset"), "20px");
        assert_eq!(doc.resolved_style_value(target, "opacity"), opacity);
    }
}

#[test]
fn composite_before_interpolation_and_stack_without_drift() {
    let (mut doc, target, _) = document("outline-offset:10px");
    let a = animate(&mut doc, target, "outline-offset", "2px", "6px", "add");
    let b = animate(
        &mut doc,
        target,
        "outline-offset",
        "3px",
        "5px",
        "accumulate",
    );
    for _ in 0..3 {
        doc.resolve_at_frame_time();
        assert_eq!(doc.resolved_style_value(target, "outline-offset"), "18px");
    }
    doc.web_animation(a, Seek(1000.0)).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "20px");
    doc.web_animation(a, Cancel).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "14px");
    doc.remove_web_animation(b);
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "10px");
    doc.remove_web_animation(a);
    animate(&mut doc, target, "outline-offset", "5px", "5px", "replace");
    animate(&mut doc, target, "outline-offset", "2px", "2px", "add");
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "7px");
}

#[test]
fn mixed_composite_and_invalid_values() {
    let (mut doc, target, _) = document("outline-offset:10px; opacity:0.75; --gap:4px");
    let from = doc
        .web_keyframe(
            0.0,
            "linear",
            "add",
            [
                ("outline-offset", "var(--gap)"),
                ("opacity", "0 !important"),
                ("animation-name", "ignored"),
                ("margin-left", "7px"),
                ("margin", "1px"),
            ],
        )
        .unwrap();
    let to = doc
        .web_keyframe(
            1.0,
            "linear",
            "replace",
            [
                ("outline-offset", "30px"),
                ("opacity", "invalid"),
                ("margin-left", "7px"),
            ],
        )
        .unwrap();
    let id = doc
        .add_web_animation(target, vec![from, to], 100.0, "both", "linear")
        .unwrap();
    doc.web_animation(id, Seek(50.0)).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "22px");
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.75");
    assert_eq!(doc.resolved_style_value(target, "margin-left"), "7px");
}

#[test]
fn nested_targets_recompute_inherited_and_relative_values() {
    let (mut doc, parent, child) = document("font-size:10px");
    animate(&mut doc, child, "outline-offset", "1em", "3em", "replace");
    let id = animate(&mut doc, parent, "font-size", "10px", "30px", "replace");
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(child, "font-size"), "20px");
    assert_eq!(doc.resolved_style_value(child, "outline-offset"), "40px");
    doc.web_animation(id, Cancel).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(child, "outline-offset"), "20px");
    doc.set_style_property(parent, "font-size", "15px");
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(child, "outline-offset"), "30px");
    doc.set_style_property(parent, "outline-offset", "6px");
    animate(
        &mut doc,
        child,
        "outline-offset",
        "inherit",
        "10px",
        "replace",
    );
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(child, "outline-offset"), "8px");
}

#[test]
fn important_base_wins() {
    let (mut doc, target, _) = document("opacity:0.75 !important");
    animate(&mut doc, target, "opacity", "0", "1", "replace");
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.75");
}

#[test]
fn css_animation_is_the_base_and_keeps_other_properties() {
    let (mut doc, target, _) = document("outline-offset:1px");
    let sheet = doc.make_stylesheet(
        "@keyframes hold { from, to { outline-offset:10px; opacity:0.25 } }",
        Origin::Author,
    );
    doc.add_stylesheet_for_node(sheet, target);
    doc.set_style_property(target, "animation", "hold 10s linear both paused");
    let id = animate(&mut doc, target, "outline-offset", "2px", "6px", "add");
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "14px");
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.25");
    doc.web_animation(id, Cancel).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "10px");
}

#[test]
fn css_rule_replacement_preserves_an_unchanged_sample() {
    let (mut doc, target, _) = document("opacity:0.25");
    let sheet = doc.make_stylesheet(
        "@keyframes fade { from, to { opacity:0.75 } }",
        Origin::Author,
    );
    doc.add_stylesheet_for_node(sheet, target);
    let id = animate(&mut doc, target, "opacity", "0", "1", "replace");
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.5");
    doc.set_style_property(target, "animation", "fade 10s both paused");
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.5");
    doc.web_animation(id, Cancel).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.75");
}

#[test]
fn existing_transition_is_masked_only_for_animated_properties() {
    let (mut doc, target, _) = document("transition:all 1s linear; opacity:0; outline-offset:0");
    doc.set_style_property(target, "opacity", "1");
    doc.set_style_property(target, "outline-offset", "100px");
    doc.resolve_at_frame_time();
    assert!(doc.has_active_animations(target));
    let id = animate(&mut doc, target, "outline-offset", "2px", "6px", "add");
    doc.resolve_frame(doc.frame_time() + Duration::from_millis(250));
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.25");
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "104px");
    doc.remove_web_animation(id);
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "outline-offset"), "25px");
}

#[test]
fn display_none_discrete_boundary() {
    let none = Value::Display(Display::None);
    let block = Value::Display(Display::Block);
    for (a, b) in [(&none, &block), (&block, &none)] {
        assert_eq!(&interpolate(a, b, 0.0), a);
        assert_eq!(interpolate(a, b, 0.01), block);
        assert_eq!(interpolate(a, b, 0.99), block);
        assert_eq!(&interpolate(a, b, 1.0), b);
    }
    let (mut doc, target, child) = document("display:none");
    let id = animate(&mut doc, target, "display", "none", "block", "replace");
    doc.web_animation(id, Seek(1.0)).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "display"), "block");
    assert!(doc.nodes[child].primary_styles().is_some());
    doc.web_animation(id, Cancel).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "display"), "none");
    assert!(doc.nodes[child].primary_styles().is_none());
}

#[test]
fn hidden_detached_reinserted_and_dropped() {
    let (mut doc, parent, child) = document("display:none; font-size:12px");
    let id = animate(&mut doc, child, "outline-offset", "1em", "3em", "replace");
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(child, "outline-offset"), "24px");
    doc.mutate().remove_node(child);
    doc.web_animation(id, Seek(1000.0)).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(child, "outline-offset"), "");
    doc.set_style_property(parent, "display", "block");
    doc.mutate().append_children(parent, &[child]);
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(child, "outline-offset"), "36px");
    assert!(doc.mutate().remove_and_drop_node(child).is_some());
    doc.resolve_at_frame_time();
    assert!(doc.web_animation(id, Read).is_none());
    assert!(doc.web_animations.is_empty());
}

#[test]
fn traversal_count_clock_pause_cancel_and_removal() {
    TRAVERSALS.with(|n| n.set(0));
    let (mut doc, target, _) = document("opacity:0.25");
    assert_eq!(TRAVERSALS.with(|n| n.get()), 1);
    doc.resolve_at_frame_time();
    assert_eq!(TRAVERSALS.with(|n| n.get()), 1);
    let frame = doc
        .web_keyframe(1.0, "linear", "auto", [("opacity", "0.75")])
        .unwrap();
    let id = doc
        .add_web_animation(target, vec![frame], 1000.0, "both", "linear")
        .unwrap();
    doc.resolve_frame(doc.frame_time() + Duration::from_millis(500));
    assert!(doc.is_animating() && doc.has_active_animations(target));
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.5");
    assert_eq!(doc.web_animation(id, Pause), Some((Some(500.0), "paused")));
    doc.resolve_frame(doc.frame_time() + Duration::from_secs(1));
    assert!(!doc.has_active_animations(target));
    assert_eq!(doc.web_animation(id, Cancel), Some((None, "idle")));
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.25");
    doc.web_animation(id, Seek(1000.0)).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.75");
    doc.remove_web_animation(id);
    doc.resolve_at_frame_time();
    assert_eq!(doc.resolved_style_value(target, "opacity"), "0.25");
}

/// A transition starts over whenever a sampled value below it changes, which takes more passes.
/// The values must be those of the same document without transitions.
#[test]
fn nested_targets_settle_while_transitions_restart() {
    let run = |transition: &str| {
        let (mut doc, parent, child) = document("font-size:10px");
        let mut chain = vec![parent, child];
        for _ in 0..4 {
            let mut dom = doc.mutate();
            let inner = dom.create_element(qual_name!("div"), vec![]);
            dom.append_children(*chain.last().unwrap(), &[inner]);
            chain.push(inner);
        }
        for &el in &chain {
            doc.set_style_property(el, "transition", transition);
        }
        doc.resolve_at_frame_time();
        let mut ids = vec![animate(
            &mut doc,
            parent,
            "font-size",
            "10px",
            "50px",
            "replace",
        )];
        for &el in &chain[1..] {
            ids.push(animate(&mut doc, el, "font-size", "1em", "2em", "replace"));
            ids.push(animate(
                &mut doc,
                el,
                "outline-offset",
                "1em",
                "3em",
                "replace",
            ));
        }
        [500.0, 250.0, 750.0].map(|time| {
            for &id in &ids {
                doc.web_animation(id, Seek(time)).unwrap();
            }
            doc.resolve_at_frame_time();
            let offset = |&el: &NodeId| doc.resolved_style_value(el, "outline-offset");
            chain.iter().map(offset).collect::<Vec<_>>()
        })
    };
    let expected = run("");
    // An em is the font size without the effects of the element itself, here 30px.
    assert_eq!(expected[0][1], "60px");
    assert_eq!(run("all 1s linear"), expected);
    assert_eq!(run("font-size 1s linear"), expected);
}

#[test]
fn a_target_without_a_box_has_its_script_values() {
    let (mut doc, _, child) = document("display:none; font-size:10px");
    let id = animate(&mut doc, child, "outline-offset", "1em", "3em", "replace");
    doc.resolve_at_frame_time();
    let offset = |doc: &BaseDocument| {
        let style = doc.resolve_undisplayed_style(child).unwrap();
        style.get_outline().outline_offset.to_f32_px()
    };
    assert_eq!(offset(&doc), 20.0);
    doc.web_animation(id, Cancel).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(offset(&doc), 0.0);
}

#[test]
fn the_viewport_takes_an_animated_overflow() {
    let (mut doc, _, _) = document("");
    let root = doc.root_element().id;
    let body = doc.find_body_node().unwrap().id;
    assert_eq!(doc.viewport_overflow_sources, [Some(root), Some(body)]);
    // The viewport takes the `overflow` of `body` only while that of the root element is `visible`.
    let id = animate(&mut doc, root, "overflow", "visible", "hidden", "replace");
    for (ms, source) in [(400.0, Some(body)), (600.0, None), (400.0, Some(body))] {
        doc.web_animation(id, Seek(ms)).unwrap();
        doc.resolve_at_frame_time();
        assert_eq!(doc.viewport_overflow_sources, [Some(root), source]);
    }
    doc.web_animation(id, Seek(600.0)).unwrap();
    doc.resolve_at_frame_time();
    doc.web_animation(id, Cancel).unwrap();
    doc.resolve_at_frame_time();
    assert_eq!(doc.viewport_overflow_sources, [Some(root), Some(body)]);
}

#[test]
fn paint_bounds_follow_animated_shadows_outlines_and_filters() {
    for (name, from, to) in [
        ("box-shadow", "0px 0px 0px 0px red", "0px 0px 0px 100px red"),
        ("outline-offset", "0px", "100px"),
        ("filter", "blur(0px)", "blur(100px)"),
    ] {
        let (mut doc, parent, _) =
            document("display: block; width: 50px; height: 50px; outline: 1px solid red");
        let plain = *doc.nodes[parent].paint_bounds();
        let body = doc.find_body_node().unwrap().id;
        let around = *doc.nodes[body].paint_bounds();
        let id = animate(&mut doc, parent, name, from, to, "replace");
        let mut last = plain;
        for ms in [250.0, 500.0, 750.0] {
            doc.web_animation(id, Seek(ms)).unwrap();
            doc.resolve_at_frame_time();
            let bounds = *doc.nodes[parent].paint_bounds();
            assert!(bounds.x1 >= last.x1 + 20.0, "{name} at {ms}: {bounds:?}");
            assert!(doc.nodes[body].paint_bounds().y1 > around.y1, "{name}");
            last = bounds;
        }
        doc.web_animation(id, Cancel).unwrap();
        doc.resolve_at_frame_time();
        assert_eq!(*doc.nodes[parent].paint_bounds(), plain, "{name}");
    }
}
