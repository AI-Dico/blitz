//! Where absolutely positioned boxes are whose insets are `auto`, and the containing block that
//! inline boxes are. The expected positions are those of Chrome.

use blitz_test_harness::Harness;

/// Every `.c` is 100px wide and starts at `x = 0`. Lines are 10px high, and `.i` is 20px wide.
const STYLE: &str = "<!DOCTYPE html><style>\
    body { margin: 0; font-size: 10px; line-height: 10px }\
    .c { width: 100px; display: flow-root }\
    .b { height: 10px }\
    .f { float: left; width: 30px; height: 20px }\
    .r { float: right; width: 20px; height: 20px }\
    .i { display: inline-block; width: 20px; height: 10px; vertical-align: top }\
    .a { position: absolute; width: 6px; height: 4px }\
    .s { position: relative }\
    </style>";

fn page(body: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{body}"))
}

fn position(style: &str, content: &str) -> (f32, f32) {
    let rect = page(&format!("<div class=c style='{style}'>{content}</div>")).layout_rect("#a");
    (rect.x, rect.y)
}

const INLINE: &str = "<span id=a class=a></span>";
const BLOCK: &str = "<div id=a class=a></div>";

#[test]
fn an_inline_level_box_is_where_its_line_would_start() {
    let after_block = &format!("<div class=b></div>{INLINE}");
    let beside_floats =
        &format!("<div class=b></div><div class=f></div><div class=r></div>{INLINE}");
    // (direction, text-align, after a block, beside a left and a right float)
    let cases = [
        ("ltr", "left", 0., 30.),
        ("ltr", "center", 50., 55.),
        ("ltr", "right", 100., 80.),
        ("ltr", "start", 0., 30.),
        ("ltr", "end", 100., 80.),
        ("ltr", "justify", 0., 30.),
        ("rtl", "left", -6., 24.),
        ("rtl", "center", 44., 49.),
        ("rtl", "right", 94., 74.),
        ("rtl", "start", 94., 74.),
        ("rtl", "end", -6., 24.),
        ("rtl", "justify", 94., 74.),
    ];
    for (direction, align, x, x_beside) in cases {
        let style = &format!("direction: {direction}; text-align: {align}");
        assert_eq!(position(style, after_block), (x, 10.), "{style}");
        assert_eq!(position(style, INLINE), (x, 0.), "{style}");
        assert_eq!(position(style, beside_floats), (x_beside, 10.), "{style}");
    }
}

#[test]
fn a_block_level_box_ignores_text_align_and_floats() {
    for align in ["left", "center", "right"] {
        let content = &format!("<div class=b></div><div class=f></div>{BLOCK}");
        let style = &format!("text-align: {align}");
        assert_eq!(position(style, content), (0., 10.), "{align}");
    }
}

#[test]
fn an_inline_level_box_has_the_indent_of_its_line() {
    let after_block = &format!("<div class=b></div>{INLINE}");
    let after_float = &format!("<div class=f></div>{INLINE}");
    let cases = [
        ("text-indent: 8px", after_block, 8.),
        ("text-indent: 10%", after_block, 10.),
        ("text-indent: 8px; text-align: center", after_block, 58.),
        ("text-indent: 8px; direction: rtl", after_block, 86.),
        ("text-indent: 8px", after_float, 38.),
        ("text-indent: 8px hanging", after_block, 0.),
    ];
    for (style, content, x) in cases {
        assert_eq!(position(style, content).0, x, "{style}");
    }
}

#[test]
fn floats_that_do_not_reach_the_box_leave_it_alone() {
    let cases = [
        // Below the float
        (
            "<div class=f></div><div class=b style='margin-bottom: 12px'></div>",
            0.,
            22.,
        ),
        // Wider than the container
        ("<div class=f style='width: 130px'></div>", 130., 0.),
        // The float of an outer block
        (
            "<div class=f></div><div style='margin: 0 0 0 10px; border-left: 5px solid'>\
             <div class=b></div>",
            30.,
            10.,
        ),
    ];
    for (before, x, y) in cases {
        assert_eq!(
            position("", &format!("{before}{INLINE}")),
            (x, y),
            "{before}"
        );
    }
}

/// `justify-self` moves only a box that is block-level
#[test]
fn an_inline_level_box_has_no_room_to_be_aligned_in() {
    let content = "<div class=b></div><span id=a class=a style='justify-self: end'></span>";
    assert_eq!(position("text-align: center", content), (50., 10.));
    let content = "<div class=b></div><div id=a class=a style='justify-self: end'></div>";
    assert_eq!(position("text-align: center", content), (94., 10.));
}

/// The box is on the line of the text after it, not alone on a line of its own
#[test]
fn an_inline_level_box_before_inline_content_shares_its_line() {
    let content = format!("<div class=b></div>{INLINE}<span class=i></span>");
    assert_eq!(position("text-align: center", &content), (40., 10.));
    let content = format!("<div class=b></div>{INLINE}\n <span class=i></span><div class=b></div>");
    assert_eq!(position("text-align: center", &content), (40., 10.));
    let content = format!("<div class=b></div>{BLOCK}<span class=i></span>");
    assert_eq!(position("text-align: center", &content), (0., 10.));
}

/// css-align/abspos/justify-self-static-position-auto-width.html, css-sizing/stretch/positioned-non-replaced-1.html
#[test]
fn stretch_fills_what_the_static_position_leaves() {
    let width = |parent: &str, style: &str| {
        let page = page(&format!(
            "<div class=s style='width: 400px; height: 60px'>\
             <div style='width: 100px; margin-left: 80px; {parent}'>\
             <div id=a style='position: absolute; height: stretch; {style}'></div></div></div>"
        ));
        let rect = page.layout_rect("#a");
        (rect.x, rect.width, rect.height)
    };
    assert_eq!(width("", "width: stretch"), (80., 320., 60.));
    assert_eq!(
        width("", "width: stretch; margin-left: 20px"),
        (100., 300., 60.)
    );
    assert_eq!(
        width("", "width: stretch; justify-self: center"),
        (0., 260., 60.)
    );
    assert_eq!(
        width("", "width: stretch; justify-self: end"),
        (0., 180., 60.)
    );
    assert_eq!(width("direction: rtl", "width: stretch"), (0., 180., 60.));
    assert_eq!(width("", "width: stretch; left: 10px"), (10., 390., 60.));
}

/// The left and right edge that an inline box is as the containing block
fn inline_containing_block(style: &str, content: &str) -> (f32, f32) {
    let probes = "<span id=l class=a style='left: 0; top: 0'></span>\
                  <span id=r class=a style='right: 0; top: 0'></span>\
                  <span id=both style='position: absolute; inset: 0'></span>";
    let content = content.replace("PROBES", probes);
    let page = page(&format!("<div class=c style='{style}'>{content}</div>"));
    let (left, right) = (page.layout_rect("#l"), page.layout_rect("#r"));
    let both = page.layout_rect("#both");
    assert_eq!(both.x, left.x);
    assert_eq!(both.width, right.x + right.width - left.x);
    (both.x, both.x + both.width)
}

#[test]
fn an_inline_box_is_a_containing_block() {
    let i = "<span class=i></span>";
    let cases = [
        ("", format!("{i}<span class=s>{i}PROBES</span>"), (20., 40.)),
        // The box is the one closest to the probes, with all of its content
        (
            "",
            format!("{i}<span class=s>{i}<span>{i}PROBES</span></span>"),
            (20., 60.),
        ),
        (
            "",
            format!("<span class=s>{i}<span class=s>{i}PROBES</span></span>"),
            (20., 40.),
        ),
        // In an atomic inline or a float
        (
            "",
            format!("{i}<span class=s>{i}<b class=i>PROBES</b></span>"),
            (20., 60.),
        ),
        (
            "",
            format!("{i}<span class=s>{i}<b style='float: right'>PROBES</b></span>"),
            (20., 40.),
        ),
        // On two lines: from the start of the first part to the end of the last one, if that is
        // further on
        (
            "",
            format!("{i}<span class=s>{i}{i}<br>{i}{i}{i}{i}PROBES</span>"),
            (20., 80.),
        ),
        (
            "",
            format!("{i}{i}{i}<span class=s>{i}{i}{i}{i}PROBES</span>"),
            (60., 60.),
        ),
        // Without content
        ("", format!("{i}<span class=s>PROBES</span>"), (20., 20.)),
        (
            "text-align: center",
            "<span class=s>PROBES</span>".into(),
            (50., 50.),
        ),
        (
            "direction: rtl",
            format!("{i}<span class=s>{i}PROBES</span>"),
            (60., 80.),
        ),
        (
            "direction: rtl",
            format!("{i}{i}{i}<span class=s>{i}{i}{i}{i}PROBES</span>"),
            (40., 40.),
        ),
        // In an anonymous block
        (
            "",
            format!("<div class=b></div>{i}<span class=s>{i}PROBES</span><div class=b></div>"),
            (20., 40.),
        ),
        // The one around the inline-block, not the one next to the probes
        (
            "",
            format!(
                "<span class=s>{i}<b style='display: inline-block; width: 40px'><div class=b></div>\
                 <span class=s>{i}</span>PROBES</b></span>"
            ),
            (0., 60.),
        ),
    ];
    for (style, content, edges) in cases {
        assert_eq!(inline_containing_block(style, &content), edges, "{content}");
    }
}

#[test]
fn the_inline_containing_block_gives_the_size_and_the_offsets() {
    let page = page(
        "<div class=c style='padding: 7px; border: 3px solid; position: relative'>\
         <span class=i></span><span class=s><span class=i></span>\
         <span id=a style='position: absolute; left: 50%; width: 50%; height: 5px'></span>\
         <span id=b class=a style='left: 0; top: 0; filter: blur(0px)'>\
         <span id=c class=a style='position: fixed; right: 0; bottom: 0'></span></span>\
         <span id=d class=a style='position: fixed; left: 1px; top: 2px'></span>\
         </span></div>",
    );
    let x = |id: &str| page.layout_rect(id).x;
    assert_eq!((x("#a"), page.layout_rect("#a").width), (40., 10.));
    assert_eq!((x("#b"), x("#c"), x("#d")), (30., 30., 1.));
    let doc = page.base();
    let rect = doc.get_client_bounding_rect(page.node("#a")).unwrap();
    assert_eq!((rect.x, rect.width), (40., 10.));
    assert_eq!(page.hit(31., 11.).unwrap().node_id, page.node("#c"));
}

#[test]
#[ignore = "needs --features blitz-dom/writing-mode"]
fn an_inline_level_box_in_a_vertical_writing_mode() {
    // (text-align, direction, the offset in the block of the box in each writing mode)
    let cases = [
        ("left", "ltr", [0., 0., 76.]),
        ("center", "ltr", [40., 40., 36.]),
        ("end", "ltr", [80., 80., -4.]),
        ("left", "rtl", [-4., -4., 80.]),
        ("start", "rtl", [76., 76., 0.]),
    ];
    let block = "<div style='width: 10px'></div>";
    let modes = [
        ("vertical-rl", 84.),
        ("vertical-lr", 10.),
        ("sideways-lr", 10.),
    ];
    for (index, (mode, x)) in modes.into_iter().enumerate() {
        for (align, direction, y) in cases {
            let style = format!(
                "writing-mode: {mode}; height: 80px; text-align: {align}; direction: {direction}"
            );
            let content = format!("{block}{INLINE}");
            assert_eq!(position(&style, &content), (x, y[index]), "{style}");
        }
        let style = format!("writing-mode: {mode}; height: 80px");
        let content = format!("{block}<div class=f></div>{INLINE}");
        assert_eq!(
            position(&style, &content),
            (x, [20., 20., 56.][index]),
            "{mode}"
        );

        // The lines of `sideways-lr` run the wrong way so far
        if index == 2 {
            continue;
        }
        let i = "<span style='display: inline-block; width: 10px; height: 20px'></span>";
        let content = format!(
            "{i}<span class=s>{i}<span id=a class=a style='inset-inline-end: 0'></span></span>"
        );
        assert_eq!(position(&style, &content).1, 36., "{mode}");
    }
}

/// The fixed box comes up from within the absolutely positioned one
#[test]
fn a_fixed_box_goes_on_to_an_outer_inline_containing_block() {
    let content = "<span class=i></span><span style='filter: blur(0px)'><span class=i></span>\
        <span class=s><span class=i></span><span class=a style='right: 0; top: 0'>\
        <span id=a class=a style='position: fixed; left: 0; top: 0'></span></span></span></span>";
    assert_eq!(position("", content), (20., -1.));
}

/// Only the line of a block container takes boxes in, not an item of a flex container
#[test]
fn a_box_before_the_text_of_a_flex_container_stays_alone() {
    let style = "display: flex; justify-content: center";
    assert_eq!(position(style, &format!("{INLINE}xx")).0, 47.);
}

#[test]
fn a_box_between_two_floats_is_not_beside_them() {
    let content = format!(
        "<div class=f></div><div style='height: 40px'></div><div class=f></div>\
         <div style='margin-top: -15px'>{INLINE}</div>"
    );
    assert_eq!(position("", &content), (0., 25.));
}

#[test]
fn boxes_in_an_inline_containing_block_can_be_scrolled_to() {
    for (direction, near, far) in [("ltr", "left", "right"), ("rtl", "right", "left")] {
        let page = page(&format!(
            "<div id=c class=c style='overflow: hidden; height: 30px; direction: {direction}'>\
             <span class=i></span><span class=s><span class=i></span>\
             <span class=a style='{near}: 200px; top: 100px'></span>\
             <span class=a style='{near}: -100px; top: -50px'></span></span></div>"
        ));
        let doc = page.base();
        let layout = doc.get_node(page.node("#c")).unwrap().final_layout();
        assert_eq!(layout.scroll_width(), 126., "{far}");
        let overflow = layout.scrollable_overflow_rect;
        assert_eq!(overflow.top(), 0.);
        match direction {
            "ltr" => assert_eq!(overflow.left(), 0.),
            _ => assert_eq!(overflow.right(), 100.),
        }
        assert_eq!(layout.scroll_height(), 73.);
    }
}

#[test]
fn the_used_insets_refer_to_the_inline_containing_block() {
    let page = page(
        "<div class=c style='padding: 7px; border: 3px solid'><span class=i></span>\
         <span class=s><span class=i></span>\
         <span id=a class=a style='left: 50%'></span><span id=b class=a></span></span></div>",
    );
    let value = |id, property| page.base().resolved_style_value(page.node(id), property);
    assert_eq!(value("#a", "left"), "10px");
    assert_eq!(value("#a", "right"), "4px");
    assert_eq!(value("#b", "left"), "20px");
    assert_eq!(value("#b", "right"), "-6px");
}

/// What has no box does not separate the box from the line after it, and a float shortens the line.
/// `x` is for `text-align: center`.
#[test]
fn an_inline_level_box_shares_the_line_after_hidden_elements_and_floats() {
    let i = "<b class=i></b>";
    let none = "<s hidden></s>";
    let float = "<div class=f></div>";
    let block = "<div class=b></div>";
    let cases = [
        (format!("{INLINE}{none}{i}"), 40.),
        (format!("{INLINE} <s hidden>x</s> {i}"), 40.),
        (format!("{none}{INLINE}{none}{none}{i}"), 40.),
        (format!("{INLINE}<!-- x --> <!-- y -->{i}"), 40.),
        (format!("{INLINE}<span class=a></span>{none}{i}"), 40.),
        (format!("<span class=a></span>{none}{INLINE}{none}{i}"), 40.),
        // `display: contents`
        (format!("{INLINE}<s style='display: contents'></s>{i}"), 40.),
        (
            format!("{INLINE}<s style='display: contents'> </s>{i}"),
            40.,
        ),
        (
            format!("{INLINE}<s style='display: contents'>{none}</s>{i}"),
            40.,
        ),
        (format!("{INLINE}<s style='display: contents'>{i}</s>"), 40.),
        (format!("<s style='display: contents'>{INLINE}</s>{i}"), 40.),
        (
            format!("<s style='display: contents'>{INLINE}{none}</s>{i}"),
            40.,
        ),
        // The line is beside the float
        (format!("{INLINE}{float}{i}"), 55.),
        (format!("{INLINE}{none}{float}{i}"), 55.),
        (format!("{float}{INLINE}{none}{i}"), 55.),
        (
            format!("{INLINE}<div class=f style='float: right'></div>{i}"),
            25.,
        ),
        // Alone on its line
        (format!("{INLINE}{none}{block}"), 50.),
        (
            format!("{INLINE}<s style='display: contents'></s>{block}"),
            50.,
        ),
        (
            format!("{INLINE}<s style='display: contents'>{block}</s>{i}"),
            50.,
        ),
        // Block-level
        (format!("{BLOCK}{none}{i}"), 0.),
    ];
    for (content, x) in cases {
        let found = position("text-align: center", &format!("{block}{content}"));
        assert_eq!(found, (x, 10.), "{content}");
    }
}

/// `scrollWidth`, `scrollHeight` of a box with a positioned box in an inline containing block that
/// starts 40px from its start edge
#[test]
fn overflow_from_an_inline_containing_block_is_reachable_from_the_scroll_container() {
    // (insets, for `overflow: hidden`, for `overflow: visible`)
    let cases = [
        ("START: -30px; top: 60px", (100., 69.), (100., 69.)),
        ("START: -45px; top: 60px", (100., 69.), (100., 69.)),
        // Ahead of the start edge or the top of the scroll container
        ("START: -60px; top: 60px", (100., 20.), (100., 69.)),
        ("START: 10px; top: -30px", (100., 20.), (100., 20.)),
        ("START: 200px; top: 60px", (250., 69.), (250., 69.)),
        ("END: -200px; top: 0", (260., 20.), (260., 20.)),
        ("END: 30px; top: 50px", (100., 59.), (100., 59.)),
    ];
    for (direction, start, end) in [("ltr", "left", "right"), ("rtl", "right", "left")] {
        for (insets, hidden, visible) in cases {
            for nested in [false, true] {
                for (overflow, expected) in [("hidden", hidden), ("visible", visible)] {
                    let insets = insets.replace("START", start).replace("END", end);
                    let content = format!(
                        "<span class=s><b class=i></b><i style='position: absolute; {insets};\
                         width: 10px; height: 10px'></i></span>"
                    );
                    // The outer inline box starts elsewhere
                    let content = if nested {
                        format!("<span class=s><b class=i></b><b class=i></b>{content}</span>")
                    } else {
                        format!("<b class=i></b><b class=i></b>{content}")
                    };
                    let page = page(&format!(
                        "<div style='overflow: auto; width: 300px; height: 300px'>\
                         <div id=r style='width: 100px; height: 20px; overflow: {overflow};\
                         direction: {direction}'>{content}</div></div>"
                    ));
                    let doc = page.base();
                    let layout = doc.get_node(page.node("#r")).unwrap().final_layout();
                    let rect = layout.scrollable_overflow_rect;
                    let width = if direction == "rtl" {
                        100. - rect.left()
                    } else {
                        rect.right()
                    };
                    let size = (width.max(100.), rect.bottom().max(20.));
                    assert_eq!(size, expected, "{direction} {overflow} {nested} {insets}");
                }
            }
        }
    }
}

/// The fixed box comes up only when the absolutely positioned box around it is laid out
#[test]
fn fixed_boxes_in_absolute_boxes_take_linear_time() {
    let unit = "<span style='filter: blur(0px)'><b class=i></b><span class=s><b class=i></b>\
        <i class=a><u class=a style='position: fixed; left: 0; top: 0'></u></i></span></span>";
    let time = |count: usize| {
        let html = unit.repeat(count);
        let run = |_| {
            let start = std::time::Instant::now();
            page(&html);
            start.elapsed().as_secs_f64()
        };
        (0..3).map(run).fold(f64::INFINITY, f64::min)
    };
    let (small, large) = (time(1000), time(8000));
    assert!(large < 24. * small, "{small}s, 8 times as many: {large}s");
}

/// Lines and static positions beside floats, and the inline boxes that are containing blocks, are
/// found in one pass
#[test]
fn many_boxes_take_linear_time() {
    let count = 20_000;
    for unit in [
        "<div class=f></div><span class=a></span><div class=b></div>",
        "<span class=s><span class=i></span><span class=a style='right: 0'></span></span>",
        "<span class=s><span class=a style='right: 0'></span></span> ",
    ] {
        let start = std::time::Instant::now();
        page(&unit.repeat(count));
        assert!(
            start.elapsed().as_secs() < 20,
            "{unit}: {:?}",
            start.elapsed()
        );
    }
    let start = std::time::Instant::now();
    let part = "<b class=i></b><div class=b><i class=a style='right: 0'></i></div>";
    page(&format!("<span class=s>{}</span>", part.repeat(count)));
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn nested_boxes_take_linear_time() {
    for (open, close) in [
        (
            "<div><span style='position: absolute; width: stretch'>x",
            "</span></div>",
        ),
        (
            "<span class=s>x<span style='position: absolute; right: 0'>y",
            "</span></span>",
        ),
        (
            "<div><span class=s>x<b style='display: inline-block'>y",
            "</b></span></div>",
        ),
    ] {
        let start = std::time::Instant::now();
        page(&format!("{}{INLINE}{}", open.repeat(25), close.repeat(25)));
        assert!(
            start.elapsed().as_secs() < 5,
            "{open}: {:?}",
            start.elapsed()
        );
    }
}

/// Lines are 20px high. `III` is a 20px wide atomic inline.
fn line_page(style: &str, content: &str, probes: &str) -> Harness {
    page(&format!(
        "<style>.c {{ font: 10px/20px monospace }} .i {{ height: 20px }}</style>\
         <div class=c style='{style}'>{}</div>",
        content
            .replace("III", "<b class=i></b>")
            .replace("PROBES", probes)
    ))
}

/// The padding box of the first and last fragment, with margins, borders and padding, also of an
/// inline box that is split by a block. `[x, y, width, height]` are Chrome's: vertically they depend
/// on the font.
#[test]
fn an_inline_containing_block_has_padding_and_can_be_split() {
    #[rustfmt::skip]
    let cases = [
        ("direction:ltr", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px;margin:0 6px 0 7px'>IIIPROBES</span>", [31., 1., 35., 19.]),
        ("direction:ltr", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px;margin:0 6px 0 7px'>PROBES</span>", [31., 1., 15., 19.]),
        ("direction:ltr", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px'>IIIIII<br>IIIIIIIIIPROBES</span>", [24., 1., 46., 39.]),
        ("direction:ltr", "<span class=s style='padding:0 5px'>III<span class=s id=s style='padding:0 7px'>IIIPROBES</span></span>", [25., 4., 34., 12.]),
        ("direction:ltr", "<span class=s id=s>III<span style='padding:0 7px'>IIIPROBES</span></span>", [0., 4., 54., 12.]),
        ("direction:ltr", "<span class=s id=s style='padding:0 10%'>IIIPROBES</span>", [0., 4., 40., 12.]),
        ("direction:ltr;padding:7px;border:3px solid", "<span class=s id=s style='padding:0 10%'>IIIPROBES</span>", [10., 14., 40., 12.]),
        ("direction:rtl", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px;margin:0 6px 0 7px'>IIIPROBES</span>", [37., 1., 35., 19.]),
        ("direction:rtl", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px;margin:0 6px 0 7px'>PROBES</span>", [57., 1., 15., 19.]),
        ("direction:rtl", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px'>IIIIII<br>IIIIIIIIIPROBES</span>", [35., 1., 43., 39.]),
        ("direction:rtl", "<span class=s style='padding:0 5px'>III<span class=s id=s style='padding:0 7px'>IIIPROBES</span></span>", [41., 4., 34., 12.]),
        ("direction:rtl", "<span class=s id=s>III<span style='padding:0 7px'>IIIPROBES</span></span>", [46., 4., 54., 12.]),
        ("direction:rtl", "<span class=s id=s style='padding:0 10%'>IIIPROBES</span>", [60., 4., 40., 12.]),
        ("direction:rtl;padding:7px;border:3px solid", "<span class=s id=s style='padding:0 10%'>IIIPROBES</span>", [70., 14., 40., 12.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'>IIIPROBES<div class=b id=blk style='margin:0 9px'></div>IIIIII</span>", [0., 11., 45., 48.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:3px 5px'>IIIPROBES<div class=b id=blk style='margin:0 9px'></div>IIIIII</span>", [55., 11., 45., 48.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'>PROBES<div class=b id=blk></div></span>", [0., 11., 5., 48.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'>III<div class=b id=blk style='margin:0 9px'>PROBES</div>IIIIII</span>", [0., 11., 45., 48.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:3px 5px'>III<div class=b id=blk style='margin:0 9px'>PROBES</div>IIIIII</span>", [55., 11., 45., 48.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'><div class=b id=blk>PROBES</div></span>", [0., 11., 5., 48.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'>III<div class=b id=blk style='margin:0 9px'></div>IIIIIIPROBES</span>", [0., 11., 45., 48.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:3px 5px'>III<div class=b id=blk style='margin:0 9px'></div>IIIIIIPROBES</span>", [55., 11., 45., 48.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'><div class=b id=blk></div>PROBES</span>", [0., 11., 5., 48.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s>PROBES<div class=b></div></span>", [0., 10., 0., 0.]),
        ("direction:ltr", "<div class=b></div><span class=s>III<div class=b style='margin:0 9px 0 4px'></div>PROBES</span>", [0., 14., 20., 12.]),
        ("direction:rtl", "<div class=b></div><span class=s><div class=b style='margin:0 9px 0 4px'></div>IIIPROBES</span>", [80., 10., 20., 26.]),
        ("direction:ltr", "<div class=b></div><span class=s><span><div class=b style='margin:0 9px 0 4px'></div></span>PROBES</span>", [0., 10., 0., 0.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s>III<div class=b></div>PROBES</span>", [0., 14., 20., 12.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s><div class=b></div>IIIPROBES</span>", [0., 10., 20., 26.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s style='padding:0 5px'><span id=u style='padding:0 7px'>III<div class=b></div>IIIPROBES</span></span>", [0., 14., 32., 42.]),
        ("direction:ltr", "<div class=b></div><span style='padding:0 5px'><span class=s id=s style='padding:0 7px'>III<div class=b></div>IIIIIIPROBES</span>III</span>", [5., 14., 42., 42.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s style='padding:0 5px'><span>III<div class=b>PROBES</div></span>IIIIII</span>", [0., 14., 45., 42.]),
        ("direction:ltr", "<div class=s style='height:70px'><div class=b></div><span id=s style='transform:translate(0);contain:layout'>III<div class=b>PROBES</div>III</span></div>", [0., 0., 100., 70.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s style='border:solid;border-width:1px 2px 3px 4px'>IIIPROBES<div class=b></div>IIIIII</span>", [4., 14., 36., 42.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s>PROBES<div class=b></div></span>", [100., 10., 0., 0.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s>III<div class=b></div>PROBES</span>", [80., 14., 20., 12.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s><div class=b></div>IIIPROBES</span>", [80., 10., 20., 26.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:0 5px'><span id=u style='padding:0 7px'>III<div class=b></div>IIIPROBES</span></span>", [68., 14., 32., 42.]),
        ("direction:rtl", "<div class=b></div><span style='padding:0 5px'><span class=s id=s style='padding:0 7px'>III<div class=b></div>IIIIIIPROBES</span>III</span>", [53., 14., 42., 42.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:0 5px'><span>III<div class=b>PROBES</div></span>IIIIII</span>", [55., 14., 45., 42.]),
        ("direction:rtl", "<div class=s style='height:70px'><div class=b></div><span id=s style='transform:translate(0);contain:layout'>III<div class=b>PROBES</div>III</span></div>", [0., 0., 100., 70.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='border:solid;border-width:1px 2px 3px 4px'>IIIPROBES<div class=b></div>IIIIII</span>", [60., 14., 38., 42.]),
        ("direction:ltr", "<div class=b></div><span class=s>III<div class=b></div>IIIIII<div class=b></div>PROBES</span>", [0., 14., 40., 42.]),
        ("direction:ltr", "<div class=b></div><span class=s>PROBES<div class=b></div>III<div class=b></div></span>", [0., 10., 20., 26.]),
        ("direction:ltr", "<div class=b></div><span class=s><div class=b></div><div class=b></div>IIIPROBES</span>", [0., 10., 20., 36.]),
        ("direction:ltr", "<div class=b></div><span class=s><span><div class=b></div>III</span><div class=b></div>PROBES</span>", [0., 10., 20., 26.]),
        ("direction:ltr", "<div class=b></div><span class=s><span>III<div class=b></div></span><div class=b></div><span><div class=b></div>III</span>PROBES</span>", [0., 14., 20., 62.]),
        ("direction:ltr", "<div class=b></div><span class=s style='padding:3px 5px'><div class=b></div>PROBES</span>", [0., 11., 5., 48.]),
        ("direction:ltr", "<div class=b></div><span class=s style='padding-right:5px'><div class=b></div>PROBES</span>", [0., 10., 5., 26.]),
        ("direction:ltr", "<div class=b></div><span class=s style='padding-left:5px'>PROBES<div class=b></div></span>", [0., 14., 5., 12.]),
        ("direction:ltr", "<div class=b></div><span class=s><div class=b style='margin-top:6px'></div>IIIPROBES</span>", [0., 16., 20., 26.]),
        ("direction:ltr", "<div class=b></div><span class=s><div>IIIIII</div>PROBES</span>", [0., 10., 0., 0.]),
        ("direction:rtl", "<div class=b></div><span class=s>III<div class=b></div>IIIIII<div class=b></div>PROBES</span>", [60., 14., 40., 42.]),
        ("direction:rtl", "<div class=b></div><span class=s>PROBES<div class=b></div>III<div class=b></div></span>", [80., 10., 20., 26.]),
        ("direction:rtl", "<div class=b></div><span class=s><div class=b></div><div class=b></div>IIIPROBES</span>", [80., 10., 20., 36.]),
        ("direction:rtl", "<div class=b></div><span class=s><span><div class=b></div>III</span><div class=b></div>PROBES</span>", [80., 10., 20., 26.]),
        ("direction:rtl", "<div class=b></div><span class=s><span>III<div class=b></div></span><div class=b></div><span><div class=b></div>III</span>PROBES</span>", [80., 14., 20., 62.]),
        ("direction:rtl", "<div class=b></div><span class=s style='padding:3px 5px'><div class=b></div>PROBES</span>", [95., 11., 5., 48.]),
        ("direction:rtl", "<div class=b></div><span class=s style='padding-right:5px'><div class=b></div>PROBES</span>", [95., 14., 5., 12.]),
        ("direction:rtl", "<div class=b></div><span class=s style='padding-left:5px'>PROBES<div class=b></div></span>", [95., 10., 5., 26.]),
        ("direction:rtl", "<div class=b></div><span class=s><div class=b style='margin-top:6px'></div>IIIPROBES</span>", [80., 16., 20., 26.]),
        ("direction:rtl", "<div class=b></div><span class=s><div>IIIIII</div>PROBES</span>", [100., 10., 0., 0.]),
        ("", "<span class=s style='padding-top:4px;border:solid;border-width:9px 0 7px'>IIIPROBES</span>", [0., 1., 20., 16.]),
    ];
    let probes = "<i id=l class=a style='left: 0; top: 0'></i>\
                  <i id=r class=a style='right: 0; bottom: 0'></i>\
                  <i id=z style='position: absolute; inset: 0'></i><i id=st class=a></i>";
    let mut wrong = Vec::new();
    for (style, content, [x, y, width, height]) in cases {
        let page = line_page(style, content, probes);
        let (left, right) = (page.layout_rect("#l"), page.layout_rect("#r"));
        let both = page.layout_rect("#z");
        assert_eq!((both.x, both.y), (left.x, left.y), "{content}");
        assert_eq!(both.x + both.width, right.x + 6., "{content}");
        let is_close = |a: f32, b: f32| (a - b).abs() <= 2.;
        let bottom = both.y + both.height;
        if (both.x, both.width) != (x, width)
            || !is_close(both.y, y)
            || !is_close(bottom, y + height)
        {
            wrong.push(format!(
                "{style} {content}\n  {both:?}, not {:?}",
                [x, y, width, height]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The edges of inline boxes are before or after the box like in the source
#[test]
fn an_inline_level_box_is_next_to_the_edges_of_inline_boxes() {
    #[rustfmt::skip]
    let cases = [
        ("direction:ltr", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px;margin:0 6px 0 7px'>IIIPROBES</span>", [56., 0.]),
        ("direction:ltr", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px;margin:0 6px 0 7px'>PROBES</span>", [36., 0.]),
        ("direction:ltr", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px'>IIIIII<br>IIIIIIIIIPROBES</span>", [60., 20.]),
        ("direction:ltr", "<span class=s style='padding:0 5px'>III<span class=s id=s style='padding:0 7px'>IIIPROBES</span></span>", [52., 0.]),
        ("direction:ltr", "<span class=s id=s>III<span style='padding:0 7px'>IIIPROBES</span></span>", [47., 0.]),
        ("direction:ltr", "<span class=s id=s style='padding:0 10%'>IIIPROBES</span>", [30., 0.]),
        ("direction:ltr;padding:7px;border:3px solid", "<span class=s id=s style='padding:0 10%'>IIIPROBES</span>", [40., 10.]),
        ("direction:rtl", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px;margin:0 6px 0 7px'>IIIPROBES</span>", [36., 0.]),
        ("direction:rtl", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px;margin:0 6px 0 7px'>PROBES</span>", [56., 0.]),
        ("direction:rtl", "III<span class=s id=s style='padding:3px 10px 4px 5px;border:solid;border-width:1px 2px 3px 4px'>IIIIII<br>IIIIIIIIIPROBES</span>", [34., 20.]),
        ("direction:rtl", "<span class=s style='padding:0 5px'>III<span class=s id=s style='padding:0 7px'>IIIPROBES</span></span>", [42., 0.]),
        ("direction:rtl", "<span class=s id=s>III<span style='padding:0 7px'>IIIPROBES</span></span>", [47., 0.]),
        ("direction:rtl", "<span class=s id=s style='padding:0 10%'>IIIPROBES</span>", [64., 0.]),
        ("direction:rtl;padding:7px;border:3px solid", "<span class=s id=s style='padding:0 10%'>IIIPROBES</span>", [74., 10.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'>IIIPROBES<div class=b id=blk style='margin:0 9px'></div>IIIIII</span>", [25., 10.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:3px 5px'>IIIPROBES<div class=b id=blk style='margin:0 9px'></div>IIIIII</span>", [69., 10.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'>PROBES<div class=b id=blk></div></span>", [5., 10.]),
        ("", "<span class=s id=s>PROBES<div class=b id=blk></div>III</span>", [0., 0.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'>III<div class=b id=blk style='margin:0 9px'>PROBES</div>IIIIII</span>", [9., 30.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:3px 5px'>III<div class=b id=blk style='margin:0 9px'>PROBES</div>IIIIII</span>", [85., 30.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'><div class=b id=blk>PROBES</div></span>", [0., 30.]),
        ("", "<span class=s id=s><div class=b id=blk>PROBES</div>III</span>", [0., 0.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'>III<div class=b id=blk style='margin:0 9px'></div>IIIIIIPROBES</span>", [40., 40.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:3px 5px'>III<div class=b id=blk style='margin:0 9px'></div>IIIIIIPROBES</span>", [54., 40.]),
        ("", "<div class=b></div><span class=s id=s style='padding:3px 5px'><div class=b id=blk></div>PROBES</span>", [0., 40.]),
        ("", "<span class=s id=s><div class=b id=blk></div>IIIPROBES</span>", [20., 10.]),
        ("", "<span style='padding-left:20px'>PROBES</span>", [20., 0.]),
        ("", "<span style='padding-left:20px'>PROBESIII</span>", [20., 0.]),
        ("", "<span style='padding-left:20px'>III</span>PROBES", [40., 0.]),
        ("", "PROBES<span style='padding-left:20px'>III</span>", [0., 0.]),
        ("", "<span style='padding-right:20px'>IIIPROBES</span>", [20., 0.]),
        ("", "<span style='padding-right:20px'>III</span>PROBES", [40., 0.]),
        ("", "<span style='padding-right:20px'>III</span>PROBESIII", [40., 0.]),
        ("", "<span style='padding:0 5px'><span style='padding:0 7px'>PROBESIII</span></span>", [12., 0.]),
        ("", "<span style='margin-left:-5px;padding-left:20px'>PROBESIII</span>", [15., 0.]),
        ("text-align:center", "<span style='padding-left:20px'>PROBESIII</span>", [50., 0.]),
        ("direction:rtl", "<span style='padding-right:20px'>PROBESIII</span>", [74., 0.]),
        ("direction:rtl", "<span style='padding-left:20px'>IIIPROBES</span>", [74., 0.]),
        ("direction:rtl", "<span style='padding-left:20px'>III</span>PROBES", [54., 0.]),
        ("", "<span style='padding-left:20px'>BLOCKIII</span>", [0., 20.]),
        ("", "<div class=b></div><span style='padding-left:20px'>PROBES</span>", [20., 10.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s>PROBES<div class=b></div></span>", [0., 10.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s>III<div class=b></div>PROBES</span>", [0., 40.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s><div class=b></div>IIIPROBES</span>", [20., 20.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s style='padding:0 5px'><span id=u style='padding:0 7px'>III<div class=b></div>IIIPROBES</span></span>", [20., 40.]),
        ("direction:ltr", "<div class=b></div><span style='padding:0 5px'><span class=s id=s style='padding:0 7px'>III<div class=b></div>IIIIIIPROBES</span>III</span>", [40., 40.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s style='padding:0 5px'><span>III<div class=b>PROBES</div></span>IIIIII</span>", [0., 30.]),
        ("direction:ltr", "<div class=s style='height:70px'><div class=b></div><span id=s style='transform:translate(0);contain:layout'>III<div class=b>PROBES</div>III</span></div>", [0., 30.]),
        ("direction:ltr", "<div class=b></div><span class=s id=s style='border:solid;border-width:1px 2px 3px 4px'>IIIPROBES<div class=b></div>IIIIII</span>", [24., 10.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s>PROBES<div class=b></div></span>", [94., 10.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s>III<div class=b></div>PROBES</span>", [94., 40.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s><div class=b></div>IIIPROBES</span>", [74., 20.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:0 5px'><span id=u style='padding:0 7px'>III<div class=b></div>IIIPROBES</span></span>", [74., 40.]),
        ("direction:rtl", "<div class=b></div><span style='padding:0 5px'><span class=s id=s style='padding:0 7px'>III<div class=b></div>IIIIIIPROBES</span>III</span>", [54., 40.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='padding:0 5px'><span>III<div class=b>PROBES</div></span>IIIIII</span>", [94., 30.]),
        ("direction:rtl", "<div class=s style='height:70px'><div class=b></div><span id=s style='transform:translate(0);contain:layout'>III<div class=b>PROBES</div>III</span></div>", [94., 30.]),
        ("direction:rtl", "<div class=b></div><span class=s id=s style='border:solid;border-width:1px 2px 3px 4px'>IIIPROBES<div class=b></div>IIIIII</span>", [72., 10.]),
        ("", "<span style='padding:0 10px'></span>BLOCK", [0., 20.]),
        ("", "<span style='padding-left:20px'></span>BLOCKIII", [0., 20.]),
        ("", "<span style='padding-left:20px'>IIIBLOCK</span>", [0., 20.]),
        ("", "x<span style='padding-left:20px'>BLOCKIII</span>", [0., 20.]),
        ("", "III<br><span style='padding-left:20px'>BLOCKIII</span>", [0., 40.]),
        ("", "<div class=b></div><span style='padding:3px 5px'>BLOCK<div class=b></div></span>", [0., 30.]),
        ("", "<div class=b></div><span style='padding:3px 5px'><div class=b></div>BLOCK</span>", [0., 40.]),
        ("direction:rtl", "<div class=b></div><span style='padding:3px 5px'>PROBES<div class=b></div></span>", [89., 10.]),
        ("", "<div class=b></div><span style='padding:3px 5px'><span style='padding:0 7px'>PROBES<div class=b></div></span></span>", [12., 10.]),
        ("", "<div class=b></div><span style='padding:3px 5px'><i class=a></i>PROBES<div class=b></div></span>", [5., 10.]),
    ];
    let probe = "<i id=st class=a></i>";
    let mut wrong = Vec::new();
    for (style, content, [x, y]) in cases {
        let content = content.replace("BLOCK", "<i id=st class=a style='display: block'></i>");
        let rect = line_page(style, &content, probe).layout_rect("#st");
        if (rect.x, rect.y) != (x, y) {
            wrong.push(format!(
                "{style} {content}\n  {}, {}, not {x}, {y}",
                rect.x, rect.y
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `left` and `right` as `getComputedStyle` gives them in Chrome
#[test]
fn the_used_insets_refer_to_the_padding_box_of_the_inline_box() {
    let padded = "III<span class=s style='padding: 0 10px 0 5px; border: solid; \
                  border-width: 1px 2px 3px 4px; margin: 0 6px 0 7px'>IIIPROBES</span>";
    let split = "<div class=b></div><span class=s style='padding: 3px 5px'>IIIPROBES\
                 <div class=b></div>IIIIII</span>";
    let probes = "<i id=l class=a style='left: 0'></i><i id=r class=a style='right: 0'></i>\
                  <i id=st class=a></i>";
    for (content, room, before) in [(padded, "29px", "25px"), (split, "39px", "25px")] {
        let page = line_page("", content, probes);
        let value = |id, name| page.base().resolved_style_value(page.node(id), name);
        assert_eq!(value("#l", "right"), room, "{content}");
        assert_eq!(value("#r", "left"), room, "{content}");
        assert_eq!(value("#st", "left"), before, "{content}");
    }
}
