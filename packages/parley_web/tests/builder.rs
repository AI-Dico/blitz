//! `InlineBuilder` driving Parley the way a document engine would.

use parley::{
    BaseDirection, FontContext, InlineBox, Layout, LayoutContext, OverflowWrap, StyleProperty,
    TextStyle, TextWrapMode, WhiteSpaceCollapse, WordBreak,
};
use parley_web::{
    BidiEmbedding, CaseTransform, EDGE_LEN, InlineBuilder, InlineBuilderScratch, TextCase,
    TextOffsetMap, TextTransform,
};
use std::range::Range;

fn build(
    root_transform: CaseTransform,
    f: impl FnOnce(&mut InlineBuilder<'_, ()>),
) -> (String, Layout<()>, TextOffsetMap) {
    build_with(&mut FontContext::new(), root_transform, f)
}

fn build_with(
    font_cx: &mut FontContext,
    root_transform: CaseTransform,
    f: impl FnOnce(&mut InlineBuilder<'_, ()>),
) -> (String, Layout<()>, TextOffsetMap) {
    let mut layout_cx = LayoutContext::new();
    let mut scratch = InlineBuilderScratch::default();
    let runs = layout_cx.style_run_builder(font_cx, 1.0, true);
    let mut builder =
        InlineBuilder::new(runs, &mut scratch, normal(), root_transform, String::new());
    f(&mut builder);
    let mut layout = Layout::new();
    let (text, map) = builder.build_into(&mut layout);
    (text, layout, map)
}

/// `white-space-collapse: collapse` (Parley's default preserves white space).
fn normal() -> TextStyle<'static, 'static, ()> {
    TextStyle {
        white_space_collapse: WhiteSpaceCollapse::Collapse,
        ..TextStyle::default()
    }
}

fn wrap_mode(wrap: TextWrapMode) -> TextStyle<'static, 'static, ()> {
    TextStyle {
        text_wrap_mode: wrap,
        ..normal()
    }
}

fn inline_box(id: u64) -> InlineBox {
    InlineBox {
        id,
        index: 0,
        width: 1.0,
        height: 1.0,
        baseline: None,
        vertical_align: Default::default(),
    }
}

#[test]
fn white_space_collapses_across_spans() {
    // `a <b> b </b> c`
    let (text, _, map) = build(CaseTransform::NONE, |b| {
        b.push_text(1, "a ");
        b.push_span(normal(), CaseTransform::NONE);
        b.push_text(2, " b ");
        b.pop_span();
        b.push_text(3, " c ");
    });
    assert_eq!(text, "a b c");
    assert_eq!(map.layout_offset(2, 1), Some(2));
    assert_eq!(map.layout_offset(3, 1), Some(4));
}

#[test]
fn wrappable_space_after_nowrap_span() {
    // `<nobr>a<i> </i>b<i> </i>c</nobr>` with `i { white-space: normal }`: each kept space
    // starts in the `nobr` but wraps.
    let (text, mut layout, _) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(2, " ");
        b.pop_span();
        b.push_text(3, "b ");
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(4, " ");
        b.pop_span();
        b.push_text(5, "c");
        b.pop_span();
    });
    assert_eq!(text, "a b c");
    // Root, `nobr`, two `i`s, and one wrappable copy of `nobr` shared by both spaces.
    assert_eq!(layout.styles().len(), 5);
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 3);
}

#[test]
fn pending_space_outlives_its_span() {
    // `<nobr>a </nobr>b`: the space is kept with the `nobr`'s style, so no line break.
    let (text, mut layout, map) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.pop_span();
        b.push_text(2, "b");
    });
    assert_eq!(text, "a b");
    assert_eq!(map.layout_offset(2, 0), Some(2));
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 1);
}

#[test]
fn pending_space_keeps_its_span_after_a_sibling_opens() {
    // `<nobr>a </nobr><i>b</i>`: the space keeps the `nobr`'s style, not the `i`'s.
    let (text, mut layout, _) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.pop_span();
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(2, "b");
        b.pop_span();
    });
    assert_eq!(text, "a b");
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 1);
}

#[test]
fn modified_span_white_space() {
    // `display: contents` with `white-space: pre` on its own text only.
    let (text, _, _) = build(CaseTransform::NONE, |b| {
        b.push_modified_span(
            [StyleProperty::WhiteSpaceCollapse(
                WhiteSpaceCollapse::Preserve,
            )],
            CaseTransform::NONE,
        );
        b.push_text(1, "a  b");
        b.pop_span();
        b.push_text(2, "  c");
    });
    assert_eq!(text, "a  b c");
}

#[test]
fn capitalize_restarts_after_inline_boxes() {
    let capitalize = CaseTransform::new(
        TextTransform {
            case: TextCase::Capitalize,
            ..TextTransform::NONE
        },
        WhiteSpaceCollapse::Collapse,
        "",
    );
    let (text, layout, map) = build(capitalize, |b| {
        b.push_text(1, "ab");
        let index = b.push_inline_box(2, inline_box(2));
        assert_eq!(index, 2);
        b.push_text(3, "cd");
    });
    assert_eq!(text, "Ab\u{FFFC}Cd");
    assert_eq!(map.layout_range(2), Some(Range::from(2..5)));
    assert_eq!(layout.inline_boxes().len(), 1);
}

#[test]
fn first_letter_override_preserves_later_changes() {
    let uppercase = CaseTransform::new(
        TextTransform {
            case: TextCase::Uppercase,
            ..TextTransform::NONE
        },
        WhiteSpaceCollapse::Collapse,
        "",
    );
    let (text, _, map) = build(uppercase, |b| {
        b.push_text_with_first_letter(
            1,
            "  aß  z",
            2..3,
            normal(),
            CaseTransform::new(
                TextTransform {
                    full_width: true,
                    ..TextTransform::NONE
                },
                WhiteSpaceCollapse::Collapse,
                "",
            ),
        );
        b.push_text(2, " tail");
    });
    assert_eq!(text, "ａSS Z TAIL");
    assert_eq!(map.layout_offset(1, 3), Some(3));
    assert_eq!(map.layout_offset(1, 4), Some(5));
    assert_eq!(map.layout_offset(2, 0), Some(7));
    assert_eq!(
        map.source_position(3, parley_web::Affinity::Downstream),
        Some((1, 3))
    );
}

/// An edge without a width.
fn edge() -> InlineBox {
    InlineBox {
        width: 0.0,
        height: 0.0,
        ..inline_box(9)
    }
}

/// `text` with `|` for the five characters of each edge.
fn plain(text: &str) -> String {
    text.replace("\u{FFFC}\u{FFFC}\u{FFFC}\u{FFFC}\u{FFFC}", "|")
}

#[test]
fn white_space_collapses_through_edges() {
    // `a <b> b </b> c<b> </b>`
    let (text, layout, map) = build(CaseTransform::NONE, |b| {
        b.push_text(1, "a ");
        b.push_span(normal(), CaseTransform::NONE);
        b.push_start_edge(edge());
        b.push_text(2, " b ");
        b.push_end_edge(edge(), false);
        b.pop_span();
        b.push_text(3, " c");
        b.push_span(normal(), CaseTransform::NONE);
        b.push_start_edge(edge());
        b.push_text(4, " ");
        b.push_end_edge(edge(), false);
        b.pop_span();
    });
    assert_eq!(plain(&text), "a |b |c||");
    assert_eq!(layout.inline_boxes().len(), 4);
    let at = |c| text.find(c);
    assert_eq!(map.layout_offset(1, 2), Some(2));
    assert_eq!(map.layout_offset(2, 1), at('b'));
    assert_eq!(map.layout_offset(3, 1), at('c'));
    // Between the edges
    assert_eq!(map.layout_offset(4, 1), Some(text.len() - EDGE_LEN));
}

#[test]
fn an_end_edge_goes_before_the_break_that_ends_the_span() {
    // `<b>a<br> </b>` and `<b>a\n</b>`, both with ` c` after them
    let (text, _, map) = build(CaseTransform::NONE, |b| {
        b.push_span(normal(), CaseTransform::NONE);
        b.push_text(1, "a");
        b.push_line_break(2);
        b.push_text(3, " ");
        b.push_end_edge(edge(), false);
        b.pop_span();
        b.push_text(4, " c");
    });
    assert_eq!(plain(&text), "a|\nc");
    let end = text.find('\n').unwrap();
    assert_eq!(map.layout_offset(2, 0), Some(end));
    assert_eq!(map.layout_offset(2, 1), Some(end + 1));
    assert_eq!(map.layout_offset(4, 1), Some(end + 1));

    let (text, _, map) = build(CaseTransform::NONE, |b| {
        b.push_span(TextStyle::default(), CaseTransform::NONE);
        b.push_text(1, "a\n");
        b.push_end_edge(edge(), false);
        b.pop_span();
        b.push_text(2, " c");
    });
    assert_eq!(plain(&text), "a|\nc");
    assert_eq!(map.layout_offset(1, 2), Some(text.len() - 1));

    // With white space after the break, which is removed
    let (text, _, map) = build(CaseTransform::NONE, |b| {
        b.push_span(TextStyle::default(), CaseTransform::NONE);
        b.push_text(1, "a\n");
        b.push_span(normal(), CaseTransform::NONE);
        b.push_text(2, " ");
        b.pop_span();
        b.push_end_edge(edge(), false);
        b.pop_span();
        b.push_text(3, "c");
    });
    assert_eq!(plain(&text), "a|\nc");
    let offsets = [(1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (3, 0)];
    let break_at = text.find('\n').unwrap();
    assert_eq!(
        offsets.map(|(node, at)| map.layout_offset(node, at)),
        [
            0,
            break_at,
            break_at + 1,
            break_at + 1,
            break_at + 1,
            break_at + 1
        ]
        .map(Some)
    );
}

#[test]
fn edges_keep_the_opportunities_to_wrap() {
    let texts = [
        "aa bb-cc  dd",
        "漢字kana漢字",
        "한글 text",
        "(a) b, c",
        "a\u{200b}b\u{2060} c",
    ];
    let mut font_cx = FontContext::new();
    for (word_break, overflow_wrap) in [
        (WordBreak::Normal, OverflowWrap::Normal),
        (WordBreak::BreakAll, OverflowWrap::Normal),
        (WordBreak::KeepAll, OverflowWrap::Normal),
        (WordBreak::Normal, OverflowWrap::Anywhere),
    ] {
        let style = || TextStyle {
            word_break,
            overflow_wrap,
            ..normal()
        };
        let mut lines = |text: &str, span: std::ops::Range<usize>, with_edges: bool| {
            let (laid_out, mut layout, _) = build_with(&mut font_cx, CaseTransform::NONE, |b| {
                b.push_span(style(), CaseTransform::NONE);
                b.push_text(1, &text[..span.start]);
                b.push_span(style(), CaseTransform::NONE);
                if with_edges {
                    b.push_start_edge(edge());
                }
                b.push_text(2, &text[span.clone()]);
                if with_edges {
                    b.push_end_edge(edge(), false);
                }
                b.pop_span();
                b.push_text(3, &text[span.end..]);
            });
            layout.break_all_lines(Some(0.0));
            layout
                .lines()
                .map(|line| plain(&laid_out[line.text_range()]))
                .collect::<Vec<_>>()
        };
        for text in texts {
            let ends = || (text.char_indices().map(|(i, _)| i)).chain([text.len()]);
            for start in ends() {
                for end in ends().filter(|end| *end > start) {
                    let expected = lines(text, start..end, false);
                    let actual = lines(text, start..end, true);
                    let stripped: Vec<_> = actual.iter().map(|l| l.replace('|', "")).collect();
                    // White space before an end edge doesn't hang at the end of a line, so an
                    // emergency break can go before it
                    if overflow_wrap == OverflowWrap::Normal || !text[start..end].ends_with(' ') {
                        assert_eq!(stripped, expected, "{word_break:?} {text:?} {start}..{end}");
                    }
                    // Neither edge is alone at the other side of a break
                    for line in &actual {
                        assert!(!line.trim_end().trim_matches('|').is_empty(), "{actual:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_parent_wraps_beside_the_edges_of_a_span_that_does_not() {
    let cases: [([&str; 3], &[&str]); 3] = [
        (["aa ", "b b", " cc"], &["aa ", "|b b| ", "cc"]),
        // The white space around the edges is that of the span
        (["aa", " b b ", "cc"], &["aa| b b |cc"]),
        (["a-", "b b-", "c"], &["a-", "|b b-|", "c"]),
    ];
    for (texts, expected) in cases {
        let (text, mut layout, _) = build(CaseTransform::NONE, |b| {
            b.push_text(1, texts[0]);
            let nowrap = TextStyle {
                text_wrap_mode: TextWrapMode::NoWrap,
                ..normal()
            };
            b.push_span(nowrap, CaseTransform::NONE);
            b.push_start_edge(edge());
            b.push_text(2, texts[1]);
            b.push_end_edge(edge(), false);
            b.pop_span();
            b.push_text(3, texts[2]);
        });
        layout.break_all_lines(Some(0.0));
        let lines = layout.lines().map(|line| plain(&text[line.text_range()]));
        assert_eq!(lines.collect::<Vec<_>>(), expected);
    }
}

/// Boxes at all places of many short texts. The edges must leave the order of the text alone, and be
/// beside the content of their own box. An edge that cannot is left out.
#[test]
fn edges_stay_beside_their_content_in_bidirectional_text() {
    let mut font_cx = FontContext::new();
    let mut layout_cx = LayoutContext::new();
    let mut scratch = InlineBuilderScratch::default();
    let characters = [
        "a", "b", "א", "ב", "ع", "1", "2", " ", " ", ".", "(", ")", "%", ",",
    ];
    let numbers = [
        "1,234.50", "12:30", "-5", "+972-3", "12%", "$12", "₪3", "12€", "%", "$", "7", " ", " ",
        " ",
    ];
    let latin = ["ab", "c", "rd", " ", ".", "(", ")"];
    let hebrew = ["אב", "ג", "ع", " ", ".", "(", ")"];
    let kinds: [&[&[&str]]; 6] = [
        &[&characters],
        &[&numbers, &latin],
        &[&numbers, &hebrew],
        &[&numbers, &latin, &hebrew],
        &[&latin, &hebrew],
        &[&numbers],
    ];
    let mut state = 1u32;
    let mut random = |n: usize| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) as usize % n
    };
    let (mut edges_left, mut edges_left_out) = (0, 0);
    for round in 0..12_000 {
        let kinds = kinds[round % kinds.len()];
        let mut paragraph = String::new();
        for _ in 0..if kinds.len() == 1 { 7 } else { 5 } {
            let words = kinds[random(kinds.len())];
            paragraph += words[random(words.len())];
        }
        let chars: Vec<String> = paragraph.chars().map(String::from).collect();
        let base_direction =
            [BaseDirection::Ltr, BaseDirection::Rtl, BaseDirection::Auto][random(3)];
        // An outer box and one in it, either of which can be empty
        let mut at = [(); 4].map(|()| random(chars.len() + 1));
        at.sort();
        let [start, inner_start, inner_end, end] = at;
        let mut lay_out = |with_edges: bool| {
            let runs = layout_cx.style_run_builder(&mut font_cx, 1.0, true);
            let style = TextStyle::default();
            let mut b = InlineBuilder::new(
                runs,
                &mut scratch,
                style,
                CaseTransform::NONE,
                String::new(),
            );
            b.set_base_direction(base_direction);
            for index in 0..=chars.len() {
                // The inner box is in the outer one when both start or end here
                for starts in [start, inner_start] {
                    if index == starts && with_edges {
                        b.push_span(TextStyle::default(), CaseTransform::NONE);
                        b.push_start_edge(edge());
                    }
                }
                if with_edges {
                    if index == inner_end {
                        b.push_end_edge(edge(), false);
                        b.pop_span();
                    }
                    if index == end {
                        b.push_end_edge(edge(), false);
                        b.pop_span();
                    }
                }
                if let Some(text) = chars.get(index) {
                    b.push_text(index as u64, text);
                }
            }
            let mut layout = Layout::new();
            let (text, map) = b.build_into(&mut layout);
            layout.break_all_lines(None);
            let edges: Vec<_> = scratch.edges().collect();
            (text, layout, map, edges)
        };
        // Each character or edge in visual order
        let order = |(text, layout, map, edges): &(String, Layout<()>, TextOffsetMap, Vec<_>)| {
            let _ = text;
            let mut order = Vec::new();
            for line in layout.lines() {
                for cluster in line
                    .runs()
                    .flat_map(|run| run.visual_clusters().collect::<Vec<_>>())
                {
                    let at = cluster.text_range().start;
                    let edge = edges
                        .iter()
                        .position(|&(start, _): &(usize, Option<bool>)| {
                            (start..start + EDGE_LEN).contains(&at)
                        });
                    match edge {
                        Some(edge) => {
                            if layout.inline_boxes().any(|it| it.index == at) {
                                order.push(Err(edge));
                            }
                        }
                        None => {
                            let node = (0..chars.len()).find(|&node| {
                                map.layout_range(node as u64)
                                    .is_some_and(|r| r.contains(&at))
                            });
                            order.push(Ok(node.unwrap()));
                        }
                    }
                }
            }
            order
        };
        let expected = order(&lay_out(false));
        let laid_out = lay_out(true);
        let actual = order(&laid_out);
        let name = format!("{base_direction:?} {chars:?} {at:?} {actual:?}");
        assert!(
            actual.iter().filter(|it| it.is_ok()).eq(expected.iter()),
            "{name} {expected:?}"
        );
        // The edges in the text are those of the outer start, inner start, inner end and outer end,
        // unless the inner box is empty at the end of the outer one
        assert_eq!(laid_out.3.len(), 4);
        for (edge, range) in [
            (0, start..end),
            (1, inner_start..inner_end),
            (2, inner_start..inner_end),
            (3, start..end),
        ] {
            let Some(position) = actual.iter().position(|it| *it == Err(edge)) else {
                edges_left_out += 1;
                continue;
            };
            edges_left += 1;
            let is_left = laid_out.3[edge].1.unwrap();
            let beside = if is_left {
                actual[position..].iter().find_map(|it| it.ok())
            } else {
                actual[..position].iter().rev().find_map(|it| it.ok())
            };
            if !range.is_empty() {
                assert!(
                    beside.is_some_and(|it| range.contains(&it)),
                    "edge {edge} of {name}"
                );
            }
        }
    }
    println!("{edges_left} edges, {edges_left_out} left out");
    assert!(edges_left_out * 10 < edges_left);
}

/// Parley has a table of at most 65,536 styles. An edge needs one of its own beside letter spacing.
#[test]
fn many_spans_with_edges_do_not_fill_the_style_table() {
    for count in [32_768, 65_535, 70_000] {
        let (text, layout, map) = build(CaseTransform::NONE, |b| {
            for node in 0..count {
                let style = TextStyle {
                    letter_spacing: 1.0,
                    ..normal()
                };
                b.push_span(style, CaseTransform::NONE);
                b.push_start_edge(edge());
                b.push_text(node, "x");
                b.push_end_edge(edge(), false);
                b.pop_span();
            }
        });
        assert_eq!(plain(&text).len(), 3 * count as usize);
        assert_eq!(layout.inline_boxes().len(), 2 * count as usize);
        // The text has its own style as long as there is room for that
        assert_eq!(layout.styles().len(), (2 * count as usize + 1).min(65_536));
        assert!(map.layout_offset(count - 1, 1).is_some());
    }
}

/// Random spans, breaks and boxes. An end edge can go before a break that is in the text already, and
/// all offsets after it have to follow.
#[test]
fn offsets_follow_the_edges_that_go_before_a_break() {
    let mut font_cx = FontContext::new();
    let mut state = 7u32;
    let mut random = |n: usize| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) as usize % n
    };
    let capitalize = CaseTransform::new(
        TextTransform {
            case: TextCase::Capitalize,
            ..TextTransform::NONE
        },
        WhiteSpaceCollapse::PreserveBreaks,
        "",
    );
    let style = || TextStyle {
        white_space_collapse: WhiteSpaceCollapse::PreserveBreaks,
        word_break: WordBreak::BreakAll,
        ..TextStyle::default()
    };
    let pieces = ["ab", "c ", " d", "e\n", "\n", " ", "fg\n ", "\u{5d0}\n"];
    for _ in 0..6_000 {
        let mut content = Vec::new();
        for node in 0..8u64 {
            content.push((node, random(12), random(4), random(pieces.len())));
        }
        let mut boxes = Vec::new();
        let (text, layout, map) = build_with(&mut font_cx, capitalize.clone(), |b| {
            b.push_span(style(), capitalize.clone());
            let mut open = vec![false];
            for &(node, kind, edges, piece) in &content {
                match kind {
                    0..5 => b.push_text(node, pieces[piece]),
                    5 => b.push_line_break(node),
                    6..9 => {
                        b.push_span(style(), capitalize.clone());
                        if edges & 1 != 0 {
                            b.push_start_edge(edge());
                        }
                        open.push(edges & 2 != 0);
                    }
                    9 => {
                        // White space that is still pending can go before it later
                        let is_pending = b.has_pending_whitespace();
                        let index = b.push_out_of_flow_box(node);
                        if !is_pending {
                            boxes.push((node, index));
                        }
                    }
                    10 => boxes.push((node, b.push_inline_box(node, inline_box(node)))),
                    _ => {
                        if open.len() > 1 {
                            if open.pop() == Some(true) {
                                b.push_end_edge(edge(), true);
                            }
                            b.pop_span();
                        }
                    }
                }
            }
            for has_end in open.into_iter().rev() {
                if has_end {
                    b.push_end_edge(edge(), true);
                }
                b.pop_span();
            }
        });
        let mut last_end = 0;
        for &(node, kind, _, piece) in &content {
            if kind < 5 {
                // Also for nodes that are only white space
                let length = pieces[piece].len();
                let [start, end] = [0, length].map(|at| map.layout_offset(node, at).unwrap());
                assert!(
                    last_end <= start && start <= end,
                    "{content:?} {text:?} {node}"
                );
                last_end = end;
                for (at, c) in pieces[piece].char_indices().filter(|(_, c)| *c != ' ') {
                    let offset = map.layout_offset(node, at).unwrap();
                    let actual = text[offset..].chars().next().unwrap();
                    assert!(actual.to_lowercase().eq([c]), "{content:?} {text:?} {c:?}");
                }
            } else if kind == 5 {
                let offset = map.layout_offset(node, 0).unwrap();
                assert!(text[offset..].starts_with('\n'), "{content:?} {text:?}");
            }
        }
        for (node, index) in boxes {
            assert_eq!(
                map.layout_offset(node, 0),
                Some(index),
                "{content:?} {text:?}"
            );
        }
        // Each edge has five characters of its own
        let edges = layout
            .inline_boxes()
            .filter(|it| it.id == 9 && it.width == 0.0);
        for edge in edges {
            assert!(text[edge.index - 6..].starts_with(&"\u{fffc}".repeat(5)));
        }
    }
}

/// Random trees of embeddings, compared with text that has the same controls in it. Edges on the same
/// spans must not change the order, and the lines must be those of the text alone.
#[test]
fn embeddings_are_like_controls_in_the_text() {
    const PARTS: [&str; 8] = ["ab ", "אב", "12", " ", "! ", "(אב)", "\n", "c"];
    const CONTROLS: [(bool, bool, [[&str; 2]; 2]); 4] = [
        (
            true,
            false,
            [["\u{2066}", "\u{2069}"], ["\u{2067}", "\u{2069}"]],
        ),
        (
            false,
            false,
            [["\u{202a}", "\u{202c}"], ["\u{202b}", "\u{202c}"]],
        ),
        (
            false,
            true,
            [["\u{202d}", "\u{202c}"], ["\u{202e}", "\u{202c}"]],
        ),
        (
            true,
            true,
            [
                ["\u{2066}\u{202d}", "\u{202c}\u{2069}"],
                ["\u{2067}\u{202e}", "\u{202c}\u{2069}"],
            ],
        ),
    ];
    let mut font_cx = FontContext::new();
    let mut seed = 1u32;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as usize % below
    };
    for _ in 0..300 {
        // `Ok` is text, and `Err` the start of a span with this embedding, or its end
        let mut pieces = Vec::new();
        let mut open = Vec::new();
        for _ in 0..3 + random(9) {
            match random(4) {
                0 if open.len() < 4 => {
                    let span = (random(4), random(2));
                    open.push(span);
                    pieces.push(Err(Some(span)));
                }
                1 if open.pop().is_some() => pieces.push(Err(None)),
                _ => pieces.push(Ok(PARTS[random(PARTS.len())])),
            }
        }
        pieces.extend(open.iter().map(|_| Err(None)));
        let base = [BaseDirection::Ltr, BaseDirection::Rtl][random(2)];

        let mut lay_out = |embeds: bool, with_edges: bool, wraps: bool| {
            let (text, mut layout, _) = build_with(&mut font_cx, CaseTransform::NONE, |b| {
                b.set_base_direction(base);
                b.push_span(TextStyle::default(), CaseTransform::NONE);
                let mut open = Vec::new();
                for (node, piece) in pieces.iter().enumerate() {
                    match *piece {
                        Ok(text) if embeds => b.push_text(node as u64, text),
                        Ok(text) => {
                            // Each paragraph has controls of its own
                            let [ends, starts] = [1, 0].map(|i| -> Vec<&str> {
                                let all = open
                                    .iter()
                                    .map(|&(k, d): &(usize, usize)| CONTROLS[k].2[d][i]);
                                all.collect()
                            });
                            let ends: String = ends.into_iter().rev().collect();
                            let between = format!("{ends}\n{}", starts.concat());
                            b.push_text(node as u64, &text.replace('\n', &between));
                        }
                        Err(Some((kind, direction))) => {
                            open.push((kind, direction));
                            b.push_span(TextStyle::default(), CaseTransform::NONE);
                            let (is_isolate, is_override, controls) = CONTROLS[kind];
                            if embeds {
                                b.embed_span(BidiEmbedding {
                                    direction: [BaseDirection::Ltr, BaseDirection::Rtl][direction],
                                    is_isolate,
                                    is_override,
                                });
                            } else {
                                b.push_text(node as u64, controls[direction][0]);
                            }
                            if with_edges {
                                b.push_start_edge(edge());
                            }
                        }
                        Err(None) => {
                            if with_edges {
                                b.push_end_edge(edge(), false);
                            }
                            let (kind, direction) = open.pop().unwrap();
                            if !embeds {
                                b.push_text(node as u64, CONTROLS[kind].2[direction][1]);
                            }
                            b.pop_span();
                        }
                    }
                }
                b.pop_span();
            });
            layout.break_all_lines(wraps.then_some(0.0));
            let is_control = |c: char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffc}');
            let lines = layout.lines().map(|line| {
                let clusters = line.runs().flat_map(|run| run.visual_clusters());
                let text: String = clusters.map(|it| &text[it.text_range()]).collect();
                text.replace(is_control, "")
            });
            lines.collect::<Vec<_>>()
        };
        let expected = lay_out(false, false, false);
        assert_eq!(lay_out(true, false, false), expected, "{base:?} {pieces:?}");
        // White space before an edge is not at the end of its line, so it can be in another place there
        let words = |lines: Vec<String>| lines.concat().replace(' ', "");
        let with_edges = words(lay_out(true, true, false));
        assert_eq!(with_edges, words(expected), "{base:?} {pieces:?}");

        // Where lines wrap does not depend on the controls
        let text: String = pieces.iter().filter_map(|piece| piece.ok()).collect();
        let lines = lay_out(true, false, true).len();
        let (_, mut plain, _) = build_with(&mut font_cx, CaseTransform::NONE, |b| {
            b.push_span(TextStyle::default(), CaseTransform::NONE);
            b.push_text(1, &text);
            b.pop_span();
        });
        plain.break_all_lines(Some(0.0));
        assert_eq!(lines, plain.len(), "{pieces:?}");
    }
}

#[test]
fn a_space_goes_before_a_separator_that_is_kept() {
    for separator in ["\u{85}", "\u{1c}"] {
        let pre = TextStyle {
            white_space_collapse: WhiteSpaceCollapse::Preserve,
            ..TextStyle::default()
        };
        let (text, _, map) = build(CaseTransform::NONE, |b| {
            b.push_text(1, "A ");
            b.push_span(pre, CaseTransform::NONE);
            b.push_text(2, &format!("{separator}B"));
            b.pop_span();
            b.push_text(3, "C");
        });
        assert_eq!(text, format!("A {separator}BC"));
        assert_eq!(map.layout_offset(2, 0), Some(2));
    }
}

#[test]
fn paragraphs_follow_the_edges_that_go_before_a_break() {
    let pre = || TextStyle {
        white_space_collapse: WhiteSpaceCollapse::Preserve,
        ..TextStyle::default()
    };
    // Only the last one of these ends a paragraph
    for (separator, expected) in [("\u{2028}", "|\u{2028}é"), ("\n", "|\n|é")] {
        let (text, _, _) = build(CaseTransform::NONE, |b| {
            b.set_base_direction(BaseDirection::Auto);
            b.push_span(pre(), CaseTransform::NONE);
            b.push_text(1, &format!("  אב{separator}"));
            b.push_end_edge(edge(), false);
            b.pop_span();
            b.push_span(pre(), CaseTransform::NONE);
            b.push_text(2, "é\nab");
            b.pop_span();
        });
        assert_eq!(plain(&text), format!("  אב{expected}\n|ab"));
    }
}
