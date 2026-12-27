use blitz_dom::{Point, QualName, ScrollBehavior, local_name, ns};
use blitz_test_harness::Harness;

fn style(h: &mut Harness, selector: &str, value: &str) {
    let id = h.node(selector);
    h.base_mut().mutate().set_attribute(
        id,
        QualName::new(None, ns!(), local_name!("style")),
        value,
    );
    h.pump();
}

fn scrolled(html: &str) -> Harness {
    let mut h = Harness::from_html(html);
    h.base_mut().set_viewport_scroll(Point { x: 0., y: 200. });
    h
}

fn geometry(h: &Harness) -> (f64, f64) {
    let t = h.node("#t");
    (
        h.base().get_client_bounding_rect(t).unwrap().y,
        h.base().offset_rect(t).unwrap().y,
    )
}

#[test]
fn restyle_hide_and_grow_above_sticky() {
    let markup = |pos: &str, parent: &str, above: &str| {
        format!(
            "<body style='margin:0'><div id=above style='{above}'></div><div id=parent style='{parent}'><div id=t style='height:20px;{pos}'></div><div style='height:1200px'></div></div></body>"
        )
    };
    let mut h = scrolled(&markup("", "", ""));
    for (pos, parent, above, expected) in [
        ("position:sticky;top:5px", "", "", (5., 205.)),
        ("position:sticky;top:15px", "", "", (15., 215.)),
        ("position:sticky;top:15px", "display:none", "", (0., 0.)),
        ("position:sticky;top:15px", "", "", (15., 215.)),
        ("position:sticky;top:15px", "", "height:250px", (50., 250.)),
        ("position:sticky;top:15px", "", "height:50px", (15., 215.)),
        ("position:static", "", "height:50px", (-150., 50.)),
    ] {
        style(&mut h, "#t", &format!("height:20px;{pos}"));
        style(&mut h, "#parent", parent);
        style(&mut h, "#above", above);
        h.base_mut().set_viewport_scroll(Point { x: 0., y: 200. });
        let fresh = scrolled(&markup(pos, parent, above));
        assert_eq!(geometry(&h), geometry(&fresh));
        assert_eq!(geometry(&h), expected);
    }
}

#[test]
fn percentage_uses_padding_box_inside_scrolled_page() {
    let mut h = scrolled(
        "<body style='margin:0'><div style='height:220px'></div><div id=s style='height:80px;padding:10px;border:5px solid;overflow:hidden;position:relative'><div id=t style='position:sticky;top:20%;bottom:90%;height:20px'></div><div style='height:500px'></div></div><div style='height:1000px'></div></body>",
    );
    let s = h.node("#s");
    h.base_mut().scroll_to(s, 0., 100., ScrollBehavior::Instant);
    assert_eq!(geometry(&h), (45., 120.));
    assert_eq!(h.base().resolved_style_value(h.node("#t"), "top"), "20px");
    assert_eq!(h.hit_node(30., 46.), h.node("#t"));
}

#[test]
fn detach_reparent_and_drop_sticky_ancestor() {
    let html = |left: &str, right: &str| {
        format!(
            "<body style='margin:0'><div id=a>{left}</div><div style='height:60px'></div><div id=b style='overflow:hidden;height:100px'>{right}</div><div style='height:1400px'></div></body>"
        )
    };
    let subtree = "<div id=wrap><div id=t style='position:sticky;top:10px;height:20px'></div><div style='height:600px'></div></div>";
    let mut h = scrolled(&html(subtree, ""));
    let wrap = h.node("#wrap");
    let t = h.node("#t");
    assert_eq!(geometry(&h), (10., 210.));
    h.base_mut().mutate().remove_node(wrap);
    assert_eq!(h.base().get_node(t).unwrap().sticky_offset().y, 0.);
    let b = h.node("#b");
    h.base_mut().mutate().append_children(b, &[wrap]);
    h.pump();
    let mut fresh = scrolled(&html("", subtree));
    for doc in [&mut h, &mut fresh] {
        let b = doc.node("#b");
        doc.base_mut()
            .scroll_to(b, 0., 80., ScrollBehavior::Instant);
    }
    assert_eq!(geometry(&h), geometry(&fresh));
    assert_eq!(geometry(&h), (-130., 150.));
    h.base_mut().mutate().remove_and_drop_node(b);
    h.base_mut().set_viewport_scroll(Point { x: 0., y: 300. });
    h.pump();
    assert!(h.base().get_node(t).is_none());
}

#[test]
fn transformed_sticky_keeps_layout_and_moves_hits() {
    let mut h = scrolled(
        "<body style='margin:0'><div style='height:1200px;transform:translateY(32px)'><div id=t style='position:sticky;top:10px;height:20px;transform:translateY(4px)'></div><div id=next></div></div></body>",
    );
    let t = h.node("#t");
    assert_eq!(h.hit_node(10., 50.), t);
    assert_eq!(geometry(&h), (46., 210.));
    assert_eq!(h.base().offset_rect(h.node("#next")).unwrap().y, 20.);
    assert!(
        h.base()
            .get_node(t)
            .unwrap()
            .is_stacking_context_root(false)
    );
    h.base_mut().set_viewport_scroll(Point { x: 0., y: 300. });
    assert_eq!(geometry(&h), (46., 310.));
}

#[test]
fn flex_grid_alignment_and_containing_block_margin() {
    for display in ["flex", "grid"] {
        let markup = |align: &str| {
            format!(
                "<body style='margin:0'><div style='display:{display};height:250px;grid-template-columns:1fr 1fr'><div id=t style='position:sticky;top:40px;margin-bottom:12px;align-self:{align}'><div style='height:20px'></div></div><div></div></div><div style='height:1000px'></div></body>"
            )
        };
        let mut h = scrolled(&markup("stretch"));
        assert_eq!(geometry(&h), (-200., 0.));
        style(
            &mut h,
            "#t",
            "position:sticky;top:40px;margin-bottom:12px;align-self:start",
        );
        assert_eq!(geometry(&h), geometry(&scrolled(&markup("start"))));
        assert_eq!(geometry(&h), (18., 218.), "{display}");
    }
}

#[test]
fn rtl_right_inset_in_scrolled_padding_box() {
    let mut h = Harness::from_html(
        "<body style='margin:0'><div id=s style='direction:rtl;overflow:hidden;width:100px'><div style='width:600px'><div id=t style='position:sticky;left:90px;right:10px;width:30px;height:20px'></div></div></div></body>",
    );
    let s = h.node("#s");
    let t = h.node("#t");
    h.base_mut()
        .scroll_to(s, -120., 0., ScrollBehavior::Instant);
    assert_eq!(h.base().get_node(s).unwrap().scroll_offset().x, -120.);
    assert_eq!(h.base().get_client_bounding_rect(t).unwrap().x, 60.);
    assert_eq!(h.hit_node(65., 10.), t);
}

#[test]
fn inline_offset_ignores_scroller_scroll_and_hidden_spans_release_the_shift() {
    let page = |display: &str| {
        format!(
            "<body style='margin:0'><div id=s style='height:100px;overflow:auto'><div id=wrap style='height:600px;{display}'><span id=t style='position:sticky;top:5px'>inline</span></div></div></body>"
        )
    };
    let scroll = |h: &mut Harness| {
        let s = h.node("#s");
        h.base_mut().scroll_to(s, 0., 100., ScrollBehavior::Instant);
    };
    let mut h = Harness::from_html(&page(""));
    scroll(&mut h);
    assert_eq!(geometry(&h), (5., 105.));
    style(&mut h, "#wrap", "display:none");
    assert_eq!(
        geometry(&h),
        geometry(&Harness::from_html(&page("display:none")))
    );
    style(&mut h, "#wrap", "height:600px");
    scroll(&mut h);
    let mut fresh = Harness::from_html(&page(""));
    scroll(&mut fresh);
    assert_eq!(geometry(&h), geometry(&fresh));
}

#[test]
fn hidden_child_of_sticky_inline_releases_shift() {
    let page = |display: &str| {
        format!(
            "<body style='margin:0'><div style='height:1500px'><span style='position:sticky;top:5px'>inline<span id=t style='{display}'>child</span></span></div></body>"
        )
    };
    let mut h = scrolled(&page(""));
    for (display, shift) in [("display:none", 0.), ("display:inline", 205.)] {
        style(&mut h, "#t", display);
        let fresh = scrolled(&page(display));
        assert_eq!(geometry(&h), geometry(&fresh));
        assert_eq!(
            h.base().get_node(h.node("#t")).unwrap().sticky_offset().y,
            shift
        );
    }
}

#[test]
fn scaled_scrollport_hit_and_client_coordinates_match() {
    let mut h = Harness::from_html(
        "<body style='margin:0'><div id=s style='width:100px;height:100px;overflow:hidden;transform:scale(2);transform-origin:0 0'><div id=t style='position:sticky;top:10px;height:20px'></div><div style='height:500px'></div></div></body>",
    );
    let s = h.node("#s");
    h.base_mut().scroll_to(s, 0., 100., ScrollBehavior::Instant);
    assert_eq!(h.hit_node(10., 30.), h.node("#t"));
    assert_eq!(geometry(&h), (20., 110.));
}

#[test]
fn rtl_sticky_direct_child_can_move_into_negative_overflow() {
    let mut h = Harness::from_html(
        "<body style='margin:0'><div id=s style='direction:rtl;overflow:hidden;width:100px'><div id=t style='position:sticky;right:0;width:30px;height:20px'></div><div style='width:600px;height:10px'></div></div></body>",
    );
    let s = h.node("#s");
    h.base_mut()
        .scroll_to(s, -120., 0., ScrollBehavior::Instant);
    assert_eq!(
        h.base().get_client_bounding_rect(h.node("#t")).unwrap().x,
        70.
    );
}

#[test]
fn sticky_header_cells_paint_and_hit_above_the_body() {
    let page = |position: &str| {
        format!(
            "<body style='margin:0'><div style='height:25px'></div><div id=s style='height:100px;overflow:hidden'><table style='width:200px;border-spacing:0'><thead id=t style='{position}'><tr><th id=cell style='height:25px;padding:0;background:red'></th></tr></thead><tbody><tr><td style='height:500px;background:blue'></td></tr></tbody></table></div></body>"
        )
    };
    let mut h = Harness::from_html(&page(""));
    let s = h.node("#s");
    h.base_mut().scroll_to(s, 0., 120., ScrollBehavior::Instant);
    style(&mut h, "#t", "position:sticky;top:5px");
    let mut fresh = Harness::from_html(&page("position:sticky;top:5px"));
    let s = fresh.node("#s");
    fresh
        .base_mut()
        .scroll_to(s, 0., 120., ScrollBehavior::Instant);
    assert_eq!(geometry(&h), geometry(&fresh));
    for doc in [&h, &fresh] {
        let cell = doc.node("#cell");
        assert_eq!(doc.base().get_client_bounding_rect(cell).unwrap().y, 30.);
        assert_eq!(doc.hit_node(10., 35.), cell);
        assert_eq!(geometry(doc), (30., 150.));
    }
    style(&mut h, "#t", "position:static");
    assert_ne!(h.hit_node(10., 35.), h.node("#cell"));
}

#[test]
fn focus_outline_tracks_viewport_sticky() {
    let mut h = Harness::from_html(
        "<style>#t:focus{outline:3px solid red}</style><body style='margin:0'><div id=t tabindex=0 style='position:sticky;top:10px;margin-left:10px;width:50px;height:20px'></div><div style='height:1500px'></div></body>",
    );
    let t = h.node("#t");
    h.base_mut().set_focus_to(t);
    h.pump();
    let paint = |h: &mut Harness| {
        anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |scene| blitz_paint::paint_scene(scene, &mut h.base_mut(), 1., 100, 100, 0, 0),
            100,
            100,
        )
    };
    let before = paint(&mut h);
    assert!(
        before
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[..3] == [255, 0, 0])
    );
    h.base_mut().set_viewport_scroll(Point { x: 0., y: 200. });
    assert!(before == paint(&mut h));
    assert_eq!(h.hit_node(20., 20.), t);
}

#[test]
fn sticky_pseudo_follows_hidden_and_detached_host() {
    let html = "<style>#host::before{content:'X';display:block;position:sticky;top:0;height:10px}</style><body style='margin:0'><div id=host style='height:900px'></div><div style='height:1200px'></div></body>";
    let mut h = scrolled(html);
    let host = h.node("#host");
    let pseudo_shift = |h: &Harness| {
        let base = h.base();
        base.get_node(host)
            .unwrap()
            .before()
            .map_or(0., |id| base.get_node(id).unwrap().sticky_offset().y)
    };
    assert_eq!(pseudo_shift(&h), 200.);
    style(&mut h, "#host", "display:none");
    assert_eq!(pseudo_shift(&h), 0.);
    style(&mut h, "#host", "height:900px");
    assert_eq!(pseudo_shift(&h), 200.);
    h.base_mut().mutate().remove_node(host);
    assert_eq!(pseudo_shift(&h), 0.);
    let body = h.node("body");
    h.base_mut().mutate().append_children(body, &[host]);
    h.pump();
    h.base_mut().set_viewport_scroll(Point { x: 0., y: 1300. });
    assert_eq!(pseudo_shift(&h), 100.);
}

#[test]
fn scroll_into_view_uses_nearest_scrollport_and_visual_position() {
    use blitz_dom::ScrollLogicalPosition::Nearest;
    let mut h = Harness::from_html(
        "<body style='margin:0'><div id=s style='height:100px;overflow:auto'><div style='height:200px'></div><div id=t style='position:sticky;top:0;height:20px'></div><div style='height:500px'></div></div></body>",
    );
    let s = h.node("#s");
    let t = h.node("#t");
    h.base_mut()
        .scroll_into_view(t, ScrollBehavior::Instant, Nearest, Nearest);
    assert_eq!(geometry(&h).0, 80.);
    h.base_mut().scroll_to(s, 0., 300., ScrollBehavior::Instant);
    h.base_mut()
        .scroll_into_view(t, ScrollBehavior::Instant, Nearest, Nearest);
    assert_eq!(geometry(&h).0, 0.);
    assert_eq!(h.base().get_node(s).unwrap().scroll_offset().y, 300.);
}

#[test]
fn header_group_background_moves_with_its_cells() {
    let mut h = Harness::from_html(
        "<body style='margin:0'><div id=s style='height:100px;overflow:hidden'><table style='width:200px;border-spacing:0'><thead style='background:red;position:sticky;top:0'><tr><th style='height:25px;padding:0'></th></tr></thead><tbody><tr><td style='height:500px;background:blue'></td></tr></tbody></table></div></body>",
    );
    let s = h.node("#s");
    h.base_mut().scroll_to(s, 0., 120., ScrollBehavior::Instant);
    let pixels = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, &mut h.base_mut(), 1., 100, 100, 0, 0),
        100,
        100,
    );
    assert_eq!(&pixels[4040..4043], &[255, 0, 0]);
}
