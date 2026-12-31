//! White space collapsing for an inline formatting context.
//!
//! White space is collapsed here (CSS Text §4.1.1) while recording a [`TextOffsetMap`], and the
//! final collapsed text and style runs are fed directly to Parley's `StyleRunBuilder` without
//! Parley rescanning the text.

use std::range::Range;

use parley::{
    Brush, CollapsedSpace, FloatedBox, InlineBox, StyleProperty, StyleRunBuilder, TextStyle,
    TextWrapMode, WhiteSpaceCollapse,
};

use super::INLINE_BOX_CHAR;
use super::offset_map::{TextOffsetMap, TextOffsetMapBuilder, UnitKind};

/// Whether `c` is a segment break (CSS Text §4.1.1).
pub fn is_segment_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Whether Parley collapses `c` with the given `white-space-collapse`.
pub(crate) fn is_collapsible(mode: WhiteSpaceCollapse, c: char) -> bool {
    match mode {
        WhiteSpaceCollapse::Collapse => c.is_ascii_whitespace(),
        WhiteSpaceCollapse::PreserveBreaks => matches!(c, ' ' | '\t'),
        WhiteSpaceCollapse::Preserve | WhiteSpaceCollapse::BreakSpaces => false,
    }
}

/// The white space handling of the span a text node is in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WhiteSpace {
    /// `white-space-collapse`.
    pub(crate) collapse: WhiteSpaceCollapse,
    /// The space a collapsible run collapses to: U+3000 under `text-transform: full-width`.
    pub(crate) collapsed_space: &'static str,
    /// Whether `text-wrap-mode` is `wrap`.
    pub(crate) wrap: bool,
}

impl WhiteSpace {
    /// The white space handling of `style`.
    pub(crate) fn from_style<B: Brush>(style: &TextStyle<'_, '_, B>) -> Self {
        Self {
            collapse: style.white_space_collapse,
            collapsed_space: collapsed_space(style.collapsed_space),
            wrap: style.text_wrap_mode == TextWrapMode::Wrap,
        }
    }

    /// Applies `property` if it is one of the white space properties.
    pub(crate) fn apply<B: Brush>(&mut self, property: &StyleProperty<'_, B>) {
        match property {
            StyleProperty::WhiteSpaceCollapse(collapse) => self.collapse = *collapse,
            StyleProperty::CollapsedSpace(space) => self.collapsed_space = collapsed_space(*space),
            StyleProperty::TextWrapMode(wrap) => self.wrap = *wrap == TextWrapMode::Wrap,
            _ => {}
        }
    }
}

fn collapsed_space(space: CollapsedSpace) -> &'static str {
    match space {
        CollapsedSpace::Space => " ",
        CollapsedSpace::IdeographicSpace => "\u{3000}",
    }
}

/// The style of a span: its entry in the `StyleRunBuilder`'s style table and its parent's.
#[derive(Clone, Copy)]
pub(crate) struct SpanStyle {
    pub(crate) style: u16,
    pub(crate) parent: Option<u16>,
}

/// A collapsible run that will collapse to one space if content follows it.
struct PendingWhiteSpace {
    /// The unit of the run's first character, which becomes the kept space.
    kept_unit: usize,
    /// The style of the span where the collapsible run started.
    style: SpanStyle,
    space: &'static str,
    /// Whether the span where the run started allows wrapping.
    start_wrap: bool,
    /// Whether any span contributing whitespace to this run allows wrapping.
    wrap: bool,
}

/// A forced line break at the end of the text whose style run has not been pushed yet, as the
/// end edges of the spans around it go before it.
struct ForcedBreak {
    style: u16,
    /// The length of the break character in bytes.
    len: usize,
    /// The first unit that moves on with the break when an edge goes before it.
    first_unit: usize,
}

/// The start or end edge of a span, waiting for the white space before it.
struct DeferredEdge {
    style: u16,
    inline_box: InlineBox,
    is_end: bool,
    yields: bool,
    bounds: usize,
}

/// The start or end edge of a span in the text.
#[derive(Clone, Copy)]
pub(crate) struct Edge {
    pub(crate) start: usize,
    pub(crate) is_end: bool,
    /// Whether the line may wrap at the white space before it, if there is any.
    pub(crate) wraps: bool,
    /// The index of the [bounds](Collapser::bounds) of its span.
    pub(crate) bounds: usize,
}

/// The number of characters of an edge in the layout text: the U+FFFC of its box, and the characters
/// around it that tell Parley how to treat it. The layout text has U+FFFC in place of these too.
pub(crate) const EDGE_CHARS: usize = 4;

/// The length in bytes of an edge in the layout text.
pub const EDGE_LEN: usize = EDGE_CHARS * INLINE_BOX_CHAR.len_utf8();

/// Which of the characters of an edge is that of its box.
pub(crate) const fn edge_box_char(is_end: bool) -> usize {
    if is_end { 1 } else { 2 }
}

/// A range of a text node's transformed text that `text-transform` made from source text of a
/// different length (`ß` → `SS`, a dropped combining mark, a full-width letter). Only its ends
/// map; text outside every change is its source, byte for byte.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextChange {
    /// The byte range in the source text.
    pub source: Range<usize>,
    /// The byte range in the transformed text that `source` became.
    pub text: Range<usize>,
}

/// Collapses the white space of an inline formatting context's text for
/// [`InlineBuilder`](crate::InlineBuilder) and records where each part of each source node
/// (identified by `u64`) ended up in the layout text. Each piece of text's style is identified by
/// its [`SpanStyle`].
#[derive(Default)]
pub(crate) struct Collapser {
    map: TextOffsetMapBuilder,
    /// The collapsed text committed so far (pending white space isn't).
    text: String,
    at_line_start: bool,
    pending: Option<PendingWhiteSpace>,
    /// The first of the current text node's changes not yet committed.
    next_change: usize,
    /// The last style given a wrapping copy by [`Self::wrappable_style`], and that copy.
    wrappable_style: Option<(u16, u16)>,
    forced_break: Option<ForcedBreak>,
    /// The edges that follow the pending white space.
    deferred_edges: Vec<DeferredEdge>,
    edges: Vec<Edge>,
    /// The start and the end of each span with an edge.
    bounds: Vec<(usize, usize)>,
    /// A style override in transformed node offsets. Never splits mapping units.
    pub(crate) first_letter: Option<(std::ops::Range<usize>, SpanStyle)>,
}

impl Collapser {
    pub(crate) fn with_text(mut text: String) -> Self {
        text.clear();
        Self {
            text,
            at_line_start: true,
            ..Self::default()
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn has_pending_whitespace(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn at_line_start(&self) -> bool {
        self.at_line_start
    }

    /// Pushes the start or end edge of a span as the in-flow box `inline_box`. White space
    /// collapses through it, and it does not end the start of a line.
    pub(crate) fn push_edge(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        inline_box: InlineBox,
        is_end: bool,
        yields: bool,
        bounds: usize,
    ) {
        let edge = DeferredEdge {
            style: style.style,
            inline_box,
            is_end,
            yields,
            bounds,
        };
        if is_end && let Some(forced_break) = &self.forced_break {
            // The span ends on the line that the break ends
            let (len, first_unit) = (forced_break.len, forced_break.first_unit);
            let at = self.text.len() - len;
            self.insert_edge(runs, edge, at, true);
            self.map.shift(first_unit, EDGE_LEN);
        } else if self.pending.is_some() && !self.at_line_start {
            self.deferred_edges.push(edge);
        } else {
            self.push_break_run(runs);
            self.insert_edge(runs, edge, self.text.len(), true);
        }
    }

    fn insert_edge(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        edge: DeferredEdge,
        at: usize,
        wraps: bool,
    ) {
        for _ in 0..EDGE_CHARS {
            self.text.insert(at, INLINE_BOX_CHAR);
        }
        runs.push_style_run(edge.style, at..at + EDGE_LEN);
        runs.push_inline_box(InlineBox {
            index: at + edge_box_char(edge.is_end) * INLINE_BOX_CHAR.len_utf8(),
            ..edge.inline_box
        });
        if edge.yields {
            runs.push_floated_box(FloatedBox {
                id: edge.inline_box.id,
                index: at + EDGE_LEN,
            });
        }
        self.edges.push(Edge {
            start: at,
            is_end: edge.is_end,
            wraps,
            bounds: edge.bounds,
        });
        let bounds = &mut self.bounds[edge.bounds];
        if edge.is_end {
            bounds.1 = at;
        } else {
            bounds.0 = at;
        }
    }

    /// Adds the bounds of a span that starts at `start`.
    pub(crate) fn open_bounds(&mut self, start: usize) -> usize {
        self.bounds.push((start, usize::MAX));
        self.bounds.len() - 1
    }

    /// Ends the span with these bounds here, unless it has an end edge.
    pub(crate) fn close_bounds(&mut self, index: usize) {
        let end = &mut self.bounds[index].1;
        *end = (*end).min(self.text.len());
    }

    /// Pushes the edges after white space that has been kept or removed.
    fn push_deferred_edges(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>, wraps: bool) {
        for edge in std::mem::take(&mut self.deferred_edges) {
            self.insert_edge(runs, edge, self.text.len(), wraps);
        }
    }

    /// Removes the pending white space.
    fn drop_pending(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        self.pending = None;
        self.push_deferred_edges(runs, true);
    }

    /// Pushes the style run of a forced break once nothing can go before it anymore.
    fn push_break_run(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        if let Some(forced_break) = self.forced_break.take() {
            let end = self.text.len();
            runs.push_style_run(forced_break.style, end - forced_break.len..end);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_text(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
        source: &str,
        text: &str,
        changes: &[TextChange],
        white_space: WhiteSpace,
    ) {
        self.map.begin_node(node);
        if !text.is_empty() {
            self.next_change = 0;
            self.collapse(runs, style, text, changes, white_space);
        }
        self.map.end_node(source.len(), self.text.len());
    }

    pub(crate) fn push_generated(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
        text: &str,
        white_space: WhiteSpace,
    ) {
        let generated = TextChange {
            source: Range::from(0..0),
            text: Range::from(0..text.len()),
        };
        self.push_text(runs, style, node, "", text, &[generated], white_space);
    }

    pub(crate) fn push_line_break(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
    ) {
        self.push_break_run(runs);
        self.drop_pending(runs);
        self.map.begin_node(node);
        self.forced_break = Some(ForcedBreak {
            style: style.style,
            len: 1,
            first_unit: self.map.next_unit(),
        });
        self.map.push(UnitKind::Identity, 0, self.text.len());
        self.text.push('\n');
        self.at_line_start = true;
        self.map.end_node(1, self.text.len());
    }

    pub(crate) fn push_inline_box(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
        inline_box: InlineBox,
    ) -> usize {
        self.map.begin_node(node);
        self.flush(runs);
        self.push_break_run(runs);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.text.push(INLINE_BOX_CHAR);
        runs.push_style_run(style.style, index..self.text.len());
        runs.push_inline_box(InlineBox {
            index,
            ..inline_box
        });
        self.at_line_start = false;
        self.map.end_node(1, self.text.len());
        index
    }

    pub(crate) fn push_out_of_flow_box(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        node: u64,
    ) -> usize {
        self.push_break_run(runs);
        self.map.begin_node(node);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.map.end_node(1, index);
        index
    }

    /// Removes the white space at the end of the text and pushes what is left.
    pub(crate) fn finish_runs(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        self.push_break_run(runs);
        self.drop_pending(runs);
    }

    pub(crate) fn edges(&self) -> &[Edge] {
        &self.edges
    }

    pub(crate) fn bounds(&self) -> &[(usize, usize)] {
        &self.bounds
    }

    pub(crate) fn finish(self) -> (String, TextOffsetMap) {
        (self.text, self.map.finish())
    }

    fn collapse(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        text: &str,
        changes: &[TextChange],
        white_space: WhiteSpace,
    ) {
        let mode = white_space.collapse;
        if !is_collapsible(mode, ' ') && !is_collapsible(mode, '\n') {
            // Preserved white space: only a preserved segment break drops a pending run.
            if text.starts_with(is_segment_break) {
                self.drop_pending(runs);
            }
            self.flush(runs);
            self.commit(
                runs,
                style,
                text,
                changes,
                Range::from(0..text.len()),
                UnitKind::Identity,
            );
            return;
        }

        let mut pos = 0;
        while let Some(c) = text[pos..].chars().next() {
            let rest = &text[pos..];
            let run_len = rest
                .find(|c| !is_collapsible(mode, c))
                .unwrap_or(rest.len());
            if run_len > 0 {
                self.collapse_run(changes, pos, c.len_utf8(), run_len, style, white_space);
                pos += run_len;
            } else if is_segment_break(c) {
                self.drop_pending(runs);
                self.commit(
                    runs,
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + c.len_utf8()),
                    UnitKind::Identity,
                );
                pos += c.len_utf8();
            } else {
                let mut len = content_len(rest, mode);
                // A lone space between content in this node is kept as is, so commit it with
                // the content around it rather than as a run of its own.
                if white_space.collapsed_space == " " {
                    while rest.as_bytes().get(len) == Some(&b' ') {
                        match content_len(&rest[len + 1..], mode) {
                            0 => break,
                            after => len += 1 + after,
                        }
                    }
                }
                self.flush(runs);
                self.commit(
                    runs,
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + len),
                    UnitKind::CollapsibleText,
                );
                pos += len;
            }
        }
    }

    /// Records a collapsible run at `pos` whose first character is `first_len` bytes long.
    fn collapse_run(
        &mut self,
        changes: &[TextChange],
        pos: usize,
        first_len: usize,
        run_len: usize,
        style: SpanStyle,
        white_space: WhiteSpace,
    ) {
        let source = source_at(changes, pos);
        if let Some(pending) = &mut self.pending {
            pending.wrap |= white_space.wrap;
            self.map.push(UnitKind::Variable, source, self.text.len());
            return;
        }
        let style = match &self.first_letter {
            Some((letter, style)) if letter.contains(&pos) => *style,
            _ => style,
        };
        let kept_unit = self.map.push(UnitKind::KeptSpace, source, self.text.len());
        self.pending = Some(PendingWhiteSpace {
            kept_unit,
            style,
            space: white_space.collapsed_space,
            start_wrap: white_space.wrap,
            wrap: white_space.wrap,
        });
        if first_len < run_len {
            let source = source_at(changes, pos + first_len);
            self.map.push(UnitKind::Variable, source, self.text.len());
        }
    }

    /// A copy of `style` with `text-wrap-mode: wrap`, as a sibling of `style`, for a kept space
    /// that starts in a `nowrap` span but has white space from a wrapping span.
    fn wrappable_style(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
    ) -> u16 {
        if let Some((base, wrappable)) = self.wrappable_style
            && base == style.style
        {
            return wrappable;
        }
        let wrappable = runs.push_modified_style(
            style.style,
            style.parent,
            [StyleProperty::TextWrapMode(TextWrapMode::Wrap)],
        );
        self.wrappable_style = Some((style.style, wrappable));
        wrappable
    }

    /// Resolves a pending run: it collapses to one space unless it is at the start of the
    /// formatting context or follows a preserved segment break, in which case it is removed.
    fn flush(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if self.at_line_start {
            return;
        }
        let start = self.text.len();
        self.text.push_str(pending.space);
        let range = start..self.text.len();
        let style = if pending.wrap && !pending.start_wrap {
            self.wrappable_style(runs, pending.style)
        } else {
            pending.style.style
        };
        runs.push_style_run(style, range);
        self.map.shift(pending.kept_unit + 1, pending.space.len());
        self.push_deferred_edges(runs, pending.wrap);
    }

    /// Commits `text[range]` unchanged, mapping the parts outside `changes` as `exact`.
    fn commit(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        text: &str,
        changes: &[TextChange],
        range: Range<usize>,
        exact: UnitKind,
    ) {
        self.push_break_run(runs);
        let (base, start) = (self.text.len(), range.start);
        let layout = |at: usize| base + at - start;
        // Changes before `range` were in collapsed white space.
        let mut next = self.next_change;
        while changes
            .get(next)
            .is_some_and(|change| change.text.start < start)
        {
            next += 1;
        }
        let starts_change = |next: usize, at: usize| {
            changes
                .get(next)
                .is_some_and(|change| change.text.start == at)
        };
        if !starts_change(next, start) {
            match changes.get(change_around(changes, start)) {
                Some(change) if change.text.start < start && start < change.text.end => {
                    self.map
                        .push(UnitKind::Variable, change.source.end, layout(start));
                    if change.text.end < range.end && !starts_change(next, change.text.end) {
                        self.map
                            .push(exact, change.source.end, layout(change.text.end));
                    }
                }
                _ => {
                    self.map
                        .push(exact, source_at(changes, start), layout(start));
                }
            }
        }
        // A change that takes up no text belongs to the text before it.
        while let Some(change) = changes.get(next).filter(|change| {
            change.text.start < range.end
                || (change.text.is_empty() && change.text.start == range.end)
        }) {
            next += 1;
            self.map.push(
                UnitKind::Variable,
                change.source.start,
                layout(change.text.start),
            );
            if change.text.end < range.end && !starts_change(next, change.text.end) {
                self.map
                    .push(exact, change.source.end, layout(change.text.end));
            }
        }
        self.next_change = next;
        self.text.push_str(&text[range]);
        self.at_line_start = text[range].ends_with(is_segment_break);
        // Collapsed white space inside the letter splits it over several commits.
        let (from, to, index) = match &self.first_letter {
            Some((letter, index)) => (
                letter.start.clamp(start, range.end),
                letter.end.clamp(start, range.end),
                index.style,
            ),
            None => (start, start, style.style),
        };
        for (index, part) in [
            (style.style, start..from),
            (index, from..to),
            (style.style, to..range.end),
        ] {
            let (mut part_end, end) = (part.end, range.end);
            if part_end == end && self.at_line_start && !part.is_empty() {
                let last = &self.text[layout(part.start)..];
                let len = match last.strip_suffix("\r\n") {
                    Some(_) => 2,
                    None => last.chars().next_back().map_or(0, char::len_utf8),
                };
                part_end -= len;
                self.forced_break = Some(ForcedBreak {
                    style: index,
                    len,
                    first_unit: self.map.next_unit(),
                });
            }
            if part.start < part_end {
                runs.push_style_run(index, layout(part.start)..layout(part_end));
            }
        }
    }
}

/// The index of the last change starting at or before `pos`, or `changes.len()` if none does.
#[inline]
fn change_around(changes: &[TextChange], pos: usize) -> usize {
    changes
        .partition_point(|change| change.text.start <= pos)
        .checked_sub(1)
        .unwrap_or(changes.len())
}

/// The source offset of the transformed text offset `pos`.
#[inline]
fn source_at(changes: &[TextChange], pos: usize) -> usize {
    match changes.get(change_around(changes, pos)) {
        None => pos,
        Some(change) if pos < change.text.end => {
            if pos == change.text.start {
                change.source.start
            } else {
                change.source.end
            }
        }
        Some(change) => change.source.end + (pos - change.text.end),
    }
}

/// The length of the content (neither collapsible white space nor a segment break) at the
/// start of `text`.
fn content_len(text: &str, mode: WhiteSpaceCollapse) -> usize {
    text.find(|c| is_collapsible(mode, c) || is_segment_break(c))
        .unwrap_or(text.len())
}
