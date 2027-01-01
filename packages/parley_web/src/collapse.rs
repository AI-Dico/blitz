//! White space collapsing for an inline formatting context.
//!
//! White space is collapsed here (CSS Text §4.1.1) while recording a [`TextOffsetMap`], and the
//! final collapsed text and style runs are fed directly to Parley's `StyleRunBuilder` without
//! Parley rescanning the text.

use std::range::Range;

use parley::{
    BaseDirection, Brush, CollapsedSpace, InlineBox, LineHeight, OverflowWrap, StyleProperty,
    StyleRunBuilder, TextStyle, TextWrapMode, VerticalAlign, WhiteSpaceCollapse,
};

use super::INLINE_BOX_CHAR;
use super::embedding::{BidiEmbedding, is_paragraph_break, paragraph_len};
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

/// Parley's table of styles, which has room for no more than 65,536. Once it is full, spans get the
/// style of their parent.
#[derive(Default)]
pub(crate) struct StyleTable {
    is_full: bool,
}

impl StyleTable {
    pub(crate) fn push<B: Brush>(
        &mut self,
        runs: &mut StyleRunBuilder<'_, B>,
        style: TextStyle<'_, '_, B>,
        parent: Option<u16>,
    ) -> u16 {
        if self.is_full {
            return parent.unwrap_or_default();
        }
        let index = runs.push_style(style, parent);
        self.is_full = index == u16::MAX;
        index
    }

    pub(crate) fn push_modified<'p, B: Brush>(
        &mut self,
        runs: &mut StyleRunBuilder<'_, B>,
        base: u16,
        parent: Option<u16>,
        properties: impl IntoIterator<Item = StyleProperty<'p, B>>,
    ) -> u16 {
        if self.is_full {
            return base;
        }
        let index = runs.push_modified_style(base, parent, properties);
        self.is_full = index == u16::MAX;
        index
    }
}

/// The style of a run of text, or the index of that of an edge in [`Collapser::edge_styles`]. That of
/// bidirectional controls only depends on whether lines wrap.
enum RunStyle {
    Text(u16),
    Edge(usize),
    Controls(TextWrapMode),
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
}

/// The start or end edge of a span, waiting for the white space before it.
struct DeferredEdge {
    style: usize,
    inline_box: InlineBox,
    is_end: bool,
    yields: bool,
    bounds: usize,
}

/// The start or end of a [`BidiEmbedding`], waiting for the content after it. Without any, the
/// paragraph ends, and with that all of them.
#[derive(Clone, Copy)]
struct DeferredControls {
    /// The [`OpenEmbedding::id`]
    id: usize,
    chars: [char; 2],
    wrap: TextWrapMode,
}

enum Deferred {
    Edge(DeferredEdge),
    Controls(DeferredControls),
}

/// The embedding of a span that is still open.
struct OpenEmbedding {
    id: usize,
    embedding: BidiEmbedding,
    /// Whether lines wrap in the parent of the span, and in the span.
    wrap: [TextWrapMode; 2],
    /// Whether it is in the text of the current paragraph.
    is_in_text: bool,
    /// Whether it was in the one before.
    was_in_text: bool,
}

/// The start or end edge of a span in the text. Its box is pushed when the text is complete, as that can
/// show that there is no place for it.
pub(crate) struct Edge {
    pub(crate) start: usize,
    /// Whether the line may wrap at the white space before it, if there is any.
    pub(crate) wraps: bool,
    pub(crate) content: EdgeContent,
}

pub(crate) enum EdgeContent {
    Box {
        inline_box: InlineBox,
        is_end: bool,
        yields: bool,
        /// The index of the [bounds](Collapser::bounds) of its span.
        bounds: usize,
    },
    /// The explicit formatting characters of a [`BidiEmbedding`], which take no room. The second one can
    /// be [`NO_CONTROL`].
    Controls([char; 2]),
}

/// The bidirectional algorithm ignores this.
pub(crate) const NO_CONTROL: char = '\u{206e}';

/// The number of characters of an edge in the layout text: the U+FFFC of its box, and the characters
/// around it that tell Parley how to treat it. The layout text has U+FFFC in place of these too.
pub(crate) const EDGE_CHARS: usize = 5;

/// The length in bytes of an edge in the layout text.
pub const EDGE_LEN: usize = EDGE_CHARS * INLINE_BOX_CHAR.len_utf8();

/// Which of the characters of an edge is that of its box.
pub(crate) const EDGE_BOX_CHAR: usize = 2;

/// How many isolates directly in an override are ones for Parley, which goes through all of the text
/// after each of them.
const MAX_ISOLATES_IN_OVERRIDE: usize = 1000;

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

impl OpenEmbedding {
    fn start(&self) -> DeferredControls {
        DeferredControls {
            id: self.id,
            chars: self.embedding.start(),
            wrap: self.wrap[0],
        }
    }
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
    /// What follows the pending white space, or the text if there is none.
    deferred: Vec<Deferred>,
    /// The embeddings of the open spans, innermost last.
    embeddings: Vec<OpenEmbedding>,
    embedding_count: usize,
    /// The number of isolates that are directly in an override.
    isolates_in_override: usize,
    /// The ends of the embeddings of spans that have been closed since the forced break.
    ends_before_break: Vec<DeferredControls>,
    /// Whether each paragraph has the direction of its content, and not that of the first one.
    is_plaintext: bool,
    /// Whether that direction is settled by the text so far.
    has_direction: bool,
    /// Where the text after the last paragraph break starts.
    paragraph_start: usize,
    edges: Vec<Edge>,
    pub(crate) styles: StyleTable,
    /// The style of the edges of each span, with whether lines can wrap beside them. These are only
    /// pushed when there is no more text, as that needs the room in the table more.
    edge_styles: Vec<(SpanStyle, TextWrapMode)>,
    style_runs: Vec<(RunStyle, std::ops::Range<usize>)>,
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
    ///
    /// Returns where the edge is if it was inserted before a forced break at the end of the text, and by
    /// how much offsets after that have to go up.
    pub(crate) fn push_edge(
        &mut self,
        style: usize,
        inline_box: InlineBox,
        is_end: bool,
        yields: bool,
        bounds: usize,
    ) -> Option<(usize, usize)> {
        let edge = DeferredEdge {
            style,
            inline_box,
            is_end,
            yields,
            bounds,
        };
        if is_end
            && let Some(forced_break) = &self.forced_break
            && let at = self.text.len() - forced_break.len
            && self.bounds[bounds].0 <= at
        {
            // The span ends on the line that the break ends, and so do the ones in it
            let ends = std::mem::take(&mut self.ends_before_break);
            let len = (ends.len() + 1) * EDGE_LEN;
            for (index, controls) in ends.into_iter().enumerate() {
                self.insert_controls(controls, at + index * EDGE_LEN, true);
            }
            self.insert_edge(edge, at + len - EDGE_LEN, true);
            self.map.text_moved(at, len);
            // A break that is not the end of a paragraph can be after that
            if at < self.paragraph_start {
                self.paragraph_start += len;
            }
            return Some((at, len));
        }
        self.deferred.push(Deferred::Edge(edge));
        if self.pending.is_none() || self.at_line_start {
            self.push_deferred(true);
        }
        None
    }

    /// Starts the embedding of a span, or of all the text.
    pub(crate) fn open_embedding(&mut self, mut embedding: BidiEmbedding, wrap: [TextWrapMode; 2]) {
        let is_in_override =
            (self.embeddings.last()).is_some_and(|open| open.embedding.is_override);
        if is_in_override && embedding.is_isolate && embedding.direction != BaseDirection::Auto {
            self.isolates_in_override += 1;
            // Without the isolation, only the order of two with nothing between them is another one
            embedding.is_isolate = self.isolates_in_override <= MAX_ISOLATES_IN_OVERRIDE;
        }
        self.embedding_count += 1;
        let open = OpenEmbedding {
            id: self.embedding_count,
            embedding,
            wrap,
            is_in_text: false,
            was_in_text: false,
        };
        self.deferred.push(Deferred::Controls(open.start()));
        self.embeddings.push(open);
    }

    /// Ends the innermost embedding.
    pub(crate) fn close_embedding(&mut self) {
        let Some(open) = self.embeddings.pop() else {
            return;
        };
        let end = DeferredControls {
            id: open.id,
            chars: open.embedding.end(),
            wrap: open.wrap[1],
        };
        self.deferred.push(Deferred::Controls(end));
        if self.forced_break.is_some() && open.was_in_text {
            self.ends_before_break.push(end);
        }
    }

    /// The number of embeddings that are open.
    pub(crate) fn embedding_depth(&self) -> usize {
        self.embeddings.len()
    }

    /// Has each paragraph take its direction from its content. This is only right if the base
    /// direction is automatic, which is that of the first paragraph.
    pub(crate) fn set_plaintext(&mut self) {
        self.is_plaintext = true;
    }

    /// The bidirectional algorithm ends all embeddings at the end of a paragraph, so the open ones
    /// start again after that.
    fn end_paragraph(&mut self) {
        self.deferred.clear();
        self.ends_before_break.clear();
        if self.is_plaintext {
            // Parley has one base direction for all paragraphs, so the others are isolates in it
            let paragraph = &self.text[self.paragraph_start..];
            self.has_direction =
                self.has_direction || paragraph.contains(|c: char| !c.is_whitespace());
            self.paragraph_start = self.text.len();
            if self.has_direction {
                self.deferred.push(Deferred::Controls(DeferredControls {
                    id: 0,
                    chars: BidiEmbedding::PLAINTEXT.start(),
                    wrap: TextWrapMode::Wrap,
                }));
            }
        }
        for open in &mut self.embeddings {
            open.was_in_text = std::mem::take(&mut open.is_in_text);
            self.deferred.push(Deferred::Controls(open.start()));
        }
    }

    /// Adds the style of the edges of a span.
    pub(crate) fn push_edge_style(&mut self, style: SpanStyle, wrap: TextWrapMode) -> usize {
        self.edge_styles.push((style, wrap));
        self.edge_styles.len() - 1
    }

    fn insert_edge(&mut self, edge: DeferredEdge, at: usize, wraps: bool) {
        let content = EdgeContent::Box {
            inline_box: edge.inline_box,
            is_end: edge.is_end,
            yields: edge.yields,
            bounds: edge.bounds,
        };
        self.insert(RunStyle::Edge(edge.style), content, at, wraps);
        let bounds = &mut self.bounds[edge.bounds];
        if edge.is_end {
            bounds.1 = at;
        } else {
            // White space before the edge can come into the text after the end of an empty span
            *bounds = (at, bounds.1.max(at));
        }
    }

    fn insert_controls(&mut self, controls: DeferredControls, at: usize, wraps: bool) {
        let content = EdgeContent::Controls(controls.chars);
        self.insert(RunStyle::Controls(controls.wrap), content, at, wraps);
        let mut open = self.embeddings.iter_mut().rev();
        if let Some(open) = open.find(|open| open.id == controls.id) {
            open.is_in_text = true;
        }
    }

    fn insert(&mut self, style: RunStyle, content: EdgeContent, at: usize, wraps: bool) {
        for _ in 0..EDGE_CHARS {
            self.text.insert(at, INLINE_BOX_CHAR);
        }
        self.style_runs.push((style, at..at + EDGE_LEN));
        self.edges.push(Edge {
            start: at,
            wraps,
            content,
        });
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

    /// Pushes what is deferred after white space that has been kept or removed.
    fn push_deferred(&mut self, wraps: bool) {
        if self.deferred.is_empty() {
            return;
        }
        self.push_break_run();
        for deferred in std::mem::take(&mut self.deferred) {
            let at = self.text.len();
            match deferred {
                Deferred::Edge(edge) => self.insert_edge(edge, at, wraps),
                Deferred::Controls(controls) => self.insert_controls(controls, at, wraps),
            }
        }
    }

    /// Removes the pending white space. Controls after the last edge still wait for content.
    fn drop_pending(&mut self) {
        self.pending = None;
        let is_edge = |deferred: &Deferred| matches!(deferred, Deferred::Edge(_));
        let end = self.deferred.iter().rposition(is_edge);
        let rest = self.deferred.split_off(end.map_or(0, |last| last + 1));
        self.push_deferred(true);
        self.deferred = rest;
    }

    /// Pushes the style run of a forced break once nothing can go before it anymore.
    pub(crate) fn push_break_run(&mut self) {
        if let Some(forced_break) = self.forced_break.take() {
            let end = self.text.len();
            self.push_run(forced_break.style, end - forced_break.len..end);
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

    pub(crate) fn push_line_break(&mut self, style: SpanStyle, node: u64) {
        self.push_break_run();
        self.drop_pending();
        self.map.begin_node(node);
        self.forced_break = Some(ForcedBreak {
            style: style.style,
            len: 1,
        });
        self.map.push(UnitKind::Identity, 0, self.text.len());
        self.text.push('\n');
        self.at_line_start = true;
        self.end_paragraph();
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
        self.push_break_run();
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.text.push(INLINE_BOX_CHAR);
        self.push_run(style.style, index..self.text.len());
        runs.push_inline_box(InlineBox {
            index,
            ..inline_box
        });
        self.at_line_start = false;
        self.map.end_node(1, self.text.len());
        index
    }

    pub(crate) fn push_out_of_flow_box(&mut self, node: u64) -> usize {
        self.push_break_run();
        self.map.begin_node(node);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.map.end_node(1, index);
        index
    }

    /// Removes the white space at the end of the text and pushes what is left.
    pub(crate) fn finish_runs(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        self.push_break_run();
        self.drop_pending();
        // Without room for a style of its own an edge has that of the span. It is only a bit wider
        // then, if there is letter spacing.
        let edge_styles: Vec<u16> = (std::mem::take(&mut self.edge_styles).into_iter())
            .map(|(SpanStyle { style, parent }, wrap)| {
                let properties = [
                    StyleProperty::TextWrapMode(wrap),
                    StyleProperty::OverflowWrap(OverflowWrap::Normal),
                    StyleProperty::LetterSpacing(0.0),
                    StyleProperty::WordSpacing(0.0),
                ];
                self.styles.push_modified(runs, style, parent, properties)
            })
            .collect();
        let mut control_styles = [None; 2];
        for (style, range) in self.style_runs.drain(..) {
            let style = match style {
                RunStyle::Text(style) => style,
                RunStyle::Edge(index) => edge_styles[index],
                RunStyle::Controls(wrap) => {
                    let styles = &mut self.styles;
                    *control_styles[usize::from(wrap == TextWrapMode::Wrap)].get_or_insert_with(
                        || {
                            // Missing metrics have no effect on the height of the line
                            let properties = [
                                StyleProperty::LineHeight(LineHeight::Absolute(f32::NAN)),
                                StyleProperty::VerticalAlign(VerticalAlign::BASELINE),
                                StyleProperty::TextWrapMode(wrap),
                                StyleProperty::OverflowWrap(OverflowWrap::Normal),
                                StyleProperty::LetterSpacing(0.0),
                                StyleProperty::WordSpacing(0.0),
                            ];
                            styles.push_modified(runs, 0, Some(0), properties)
                        },
                    )
                }
            };
            runs.push_style_run(style, range);
        }
    }

    fn push_run(&mut self, style: u16, range: std::ops::Range<usize>) {
        self.style_runs.push((RunStyle::Text(style), range));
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
            let mut start = 0;
            while start < text.len() {
                // Only controls have to go between the paragraphs
                let len = if self.embeddings.is_empty() && !self.is_plaintext {
                    text.len()
                } else {
                    paragraph_len(&text[start..])
                };
                let range = Range::from(start..start + len);
                // Preserved white space: only a preserved segment break drops a pending run.
                if text[range].starts_with(is_segment_break) {
                    self.drop_pending();
                }
                if !text[range].starts_with(is_paragraph_break) {
                    self.flush(runs);
                }
                self.commit(style, text, changes, range, UnitKind::Identity);
                if text[range].ends_with(is_paragraph_break) {
                    self.end_paragraph();
                }
                start += len;
            }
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
                self.drop_pending();
                self.commit(
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + c.len_utf8()),
                    UnitKind::Identity,
                );
                if is_paragraph_break(c) {
                    self.end_paragraph();
                }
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
        // At the start of a line the white space is removed, so it is no content
        if !self.at_line_start {
            self.push_deferred(true);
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
        let wrappable = self.styles.push_modified(
            runs,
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
        let pending = self.pending.take().filter(|_| !self.at_line_start);
        let Some(pending) = pending else {
            self.push_deferred(true);
            return;
        };
        let start = self.text.len();
        self.text.push_str(pending.space);
        let range = start..self.text.len();
        let style = if pending.wrap && !pending.start_wrap {
            self.wrappable_style(runs, pending.style)
        } else {
            pending.style.style
        };
        self.push_run(style, range);
        self.map.shift(pending.kept_unit + 1, pending.space.len());
        self.push_deferred(pending.wrap);
    }

    /// Commits `text[range]` unchanged, mapping the parts outside `changes` as `exact`.
    fn commit(
        &mut self,
        style: SpanStyle,
        text: &str,
        changes: &[TextChange],
        range: Range<usize>,
        exact: UnitKind,
    ) {
        self.push_break_run();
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
                self.forced_break = Some(ForcedBreak { style: index, len });
            }
            if part.start < part_end {
                self.push_run(index, layout(part.start)..layout(part_end));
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
