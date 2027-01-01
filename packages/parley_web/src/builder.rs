//! A builder for an inline formatting context that does CSS white space collapsing and
//! `text-transform` as it goes.

use parley::{
    BaseDirection, Brush, DictionaryProvider, FloatedBox, InlineBox, Layout, LineBreakOverrideFn,
    StyleProperty, StyleRunBuilder, TextStyle, TextWrapMode,
};
use parley_engine::LineBreakConfig;

use crate::collapse::{Collapser, EDGE_BOX_CHAR, EDGE_LEN, EdgeContent, SpanStyle, WhiteSpace};
use crate::edge_breaks::{EDGE_BREAKS, EdgeBreaks};
use crate::{
    BidiEmbedding, CaseTransform, INLINE_BOX_CHAR, TextChange, TextOffsetMap, TextTransformer,
};

/// Buffers an [`InlineBuilder`] reuses between inline formatting contexts. Keep one around and
/// pass it to each [`InlineBuilder::new`] to avoid reallocating them for every context.
#[derive(Debug, Default)]
pub struct InlineBuilderScratch {
    transformer: TextTransformer,
    /// The open spans, innermost last.
    spans: Vec<Span>,
    edge_breaks: EdgeBreaks,
}

impl InlineBuilderScratch {
    /// Where each edge of the last text that was built starts in it, and whether it is on the left of
    /// its span, in the order they were pushed. The side depends on the direction of the content, so
    /// a start edge can be on the right in left-to-right text. It is `None` for an edge whose box was
    /// left out, because it would change the order of the text around it.
    pub fn edges(&self) -> impl Iterator<Item = (usize, Option<bool>)> {
        self.edge_breaks.edges()
    }

    /// Where the characters of each [embedding](InlineBuilder::embed_span) start in the last text
    /// that was built. They take up as much of it as an edge, [`EDGE_LEN`].
    pub fn bidi_controls(&self) -> impl Iterator<Item = usize> {
        self.edge_breaks.bidi_controls()
    }
}

/// Builds the text and style runs of an inline formatting context from a tree of styled spans,
/// collapsing white space and applying `text-transform` the way CSS does, and records a
/// [`TextOffsetMap`] between offsets in the source text nodes (identified by `u64`) and offsets
/// in the layout text.
///
/// Open spans with [`push_span`](Self::push_span) and close them with
/// [`pop_span`](Self::pop_span), and push content into the current span with the other `push_*`
/// methods. Then call [`build_into`](Self::build_into).
pub struct InlineBuilder<'a, B: Brush> {
    runs: StyleRunBuilder<'a, B>,
    scratch: &'a mut InlineBuilderScratch,
    collapser: Collapser,
}

#[derive(Debug)]
struct Span {
    /// The span's entry in the `StyleRunBuilder`'s style table.
    style: u16,
    /// The style of text that survives collapsing, not of child boxes.
    text_style: u16,
    /// Deferred until this span actually emits direct text.
    text_height: Option<parley::LineHeight>,
    /// Its parent's entry (`None` for the root).
    parent_style: Option<u16>,
    white_space: WhiteSpace,
    transform: CaseTransform,
    line_break: LineBreakConfig,
    /// The index of the style of its edges in the collapser.
    edge_style: Option<usize>,
    /// Where it starts in the text.
    start: usize,
    /// The index of its bounds in the collapser, if it has an edge.
    bounds: Option<usize>,
    is_embedded: bool,
}

fn line_break_config<B: Brush>(style: &TextStyle<'_, '_, B>) -> LineBreakConfig {
    LineBreakConfig {
        word_break: style.word_break,
        line_break: style.line_break,
        language: style.locale,
    }
}

impl<'a, B: Brush> InlineBuilder<'a, B> {
    /// Creates a builder that emits into `runs`, which must not have any styles or runs pushed
    /// yet, with the root span styled `root_style` and transformed with `root_transform`.
    ///
    /// The layout text is built in `text`'s allocation, after clearing it.
    pub fn new(
        mut runs: StyleRunBuilder<'a, B>,
        scratch: &'a mut InlineBuilderScratch,
        root_style: TextStyle<'_, '_, B>,
        root_transform: CaseTransform,
        text: String,
    ) -> Self {
        scratch.transformer.word_break(0);
        let white_space = WhiteSpace::from_style(&root_style);
        let line_break = line_break_config(&root_style);
        let mut collapser = Collapser::with_text(text);
        let style = collapser.styles.push(&mut runs, root_style, None);
        scratch.spans.clear();
        scratch.edge_breaks.clear();
        scratch.spans.push(Span {
            style,
            text_style: style,
            text_height: None,
            parent_style: None,
            white_space,
            transform: root_transform,
            line_break,
            edge_style: None,
            start: 0,
            bounds: None,
            is_embedded: false,
        });
        Self {
            runs,
            scratch,
            collapser,
        }
    }

    /// Opens a span nested in the current span, styled `style` and transformed with
    /// `transform`. Its [`TextStyle::vertical_align`] resolves against the current span.
    pub fn push_span(&mut self, style: TextStyle<'_, '_, B>, transform: CaseTransform) {
        let parent = self.scratch.spans.last().unwrap();
        let white_space = WhiteSpace::from_style(&style);
        let line_break = line_break_config(&style);
        let parent_style = Some(parent.style);
        let styles = &mut self.collapser.styles;
        let style = styles.push(&mut self.runs, style, parent_style);
        self.open(style, parent_style, white_space, transform);
        let span = self.scratch.spans.last_mut().unwrap();
        span.line_break = line_break;
    }

    /// Opens a span styled as the current span with `properties` applied and transformed with
    /// `transform`, for content that doesn't form a box of its own (e.g. `display: contents`).
    /// Its [`TextStyle::vertical_align`] isn't applied again.
    pub fn push_modified_span<'p>(
        &mut self,
        properties: impl IntoIterator<Item = StyleProperty<'p, B>>,
        transform: CaseTransform,
    ) {
        let parent = self.scratch.spans.last().unwrap();
        let mut white_space = parent.white_space;
        let parent_style = parent.parent_style;
        let style = self.collapser.styles.push_modified(
            &mut self.runs,
            parent.style,
            parent_style,
            properties
                .into_iter()
                .inspect(|property| white_space.apply(property)),
        );
        self.open(style, parent_style, white_space, transform);
    }

    fn open(
        &mut self,
        style: u16,
        parent_style: Option<u16>,
        white_space: WhiteSpace,
        transform: CaseTransform,
    ) {
        let parent = self.scratch.spans.last().unwrap();
        let line_break = parent.line_break;
        self.scratch.spans.push(Span {
            style,
            text_style: style,
            text_height: None,
            parent_style,
            white_space,
            transform,
            line_break,
            edge_style: None,
            start: self.collapser.text().len(),
            bounds: None,
            is_embedded: false,
        });
    }

    /// Gives the content of the current span, which has none yet, a direction of its own in the
    /// bidirectional algorithm, up to where the span is closed. The content includes the edges of the
    /// span, so that they are at its ends. In the root span, this is for all of the text.
    ///
    /// It takes up some of the text, but only beside content.
    pub fn embed_span(&mut self, embedding: BidiEmbedding) {
        // Embeddings that are deeper have no level of their own (UAX #9 BD2), and all of them start
        // again in each paragraph
        if self.collapser.embedding_depth() >= 125 {
            return;
        }
        let spans = &self.scratch.spans;
        let wrap = [spans.len().saturating_sub(2), spans.len() - 1].map(|index| {
            if spans[index].white_space.wrap {
                TextWrapMode::Wrap
            } else {
                TextWrapMode::NoWrap
            }
        });
        self.collapser.open_embedding(embedding, wrap);
        self.scratch.spans.last_mut().unwrap().is_embedded = true;
    }

    /// Whether the current span is in one with an [embedding](Self::embed_span), or has one itself.
    pub fn is_embedded(&self) -> bool {
        self.collapser.embedding_depth() > 0
    }

    /// Give only the text emitted by the collapser this line height. Child spans,
    /// first letters and atomic boxes still resolve against the enclosing span.
    pub fn set_text_line_height(&mut self, height: parley::LineHeight) {
        self.scratch.spans.last_mut().unwrap().text_height = Some(height);
    }

    /// Whether some text is guaranteed to survive white space collapsing.
    pub fn has_preserved_text(mode: parley::WhiteSpaceCollapse, text: &str) -> bool {
        text.contains(|c| !crate::collapse::is_collapsible(mode, c))
    }

    /// Closes the current span.
    ///
    /// # Panics
    ///
    /// Panics if the current span is the root span.
    pub fn pop_span(&mut self) {
        assert!(
            self.scratch.spans.len() > 1,
            "InlineBuilder::pop_span called without an open span"
        );
        let Some(span) = self.scratch.spans.pop() else {
            return;
        };
        if span.is_embedded {
            self.collapser.close_embedding();
        }
        if let Some(bounds) = span.bounds {
            self.collapser.close_bounds(bounds);
        }
    }

    #[inline]
    fn current_style(&mut self) -> SpanStyle {
        let span = self.scratch.spans.last_mut().unwrap();
        if let Some(height) = span.text_height.take() {
            span.text_style = self.collapser.styles.push_modified(
                &mut self.runs,
                span.style,
                Some(span.style),
                [
                    StyleProperty::LineHeight(height),
                    StyleProperty::VerticalAlign(parley::VerticalAlign::BASELINE),
                ],
            );
        }
        SpanStyle {
            style: span.text_style,
            parent: if span.text_style == span.style {
                span.parent_style
            } else {
                Some(span.style)
            },
        }
    }

    fn box_style(&self) -> SpanStyle {
        let span = self.scratch.spans.last().unwrap();
        SpanStyle {
            style: span.style,
            parent: span.parent_style,
        }
    }

    /// Pushes the content `source` of the text node `node`, transformed and with its white
    /// space collapsed as the current span's style says.
    #[inline]
    pub fn push_text(&mut self, node: u64, source: &str) {
        let style = self.current_style();
        let span = self.scratch.spans.last().unwrap();
        let white_space = span.white_space;
        let (text, changes) = self.scratch.transformer.transform(
            source,
            &span.transform,
            self.collapser.text(),
            self.collapser.has_pending_whitespace(),
        );
        let start = self.collapser.text().len();
        self.collapser.push_text(
            &mut self.runs,
            style,
            node,
            source,
            text,
            changes,
            white_space,
        );
        let range = start..self.collapser.text().len();
        let breaks = &mut self.scratch.edge_breaks;
        breaks.push_text(range, span.line_break, white_space);
    }

    /// Pushes one text node with a separate style for its first letter. `range` is a
    /// byte range in `source`, not in the transformed layout text, that starts and ends with
    /// text that isn't white space.
    pub fn push_text_with_first_letter(
        &mut self,
        node: u64,
        source: &str,
        range: std::ops::Range<usize>,
        style: TextStyle<'_, '_, B>,
        transform: CaseTransform,
    ) {
        let parent = self.current_style();
        let span = self.scratch.spans.last().unwrap();
        let styles = &mut self.collapser.styles;
        let letter = styles.push(&mut self.runs, style, Some(span.style));
        // Transform the entire node so the suffix keeps its word and casing context.
        let (text, changes) = self.scratch.transformer.transform(
            source,
            &span.transform,
            self.collapser.text(),
            self.collapser.has_pending_whitespace(),
        );
        let offset = |at| {
            changes
                .iter()
                .take_while(|c| c.source.end <= at)
                .last()
                .map_or(at, |c| c.text.end + (at - c.source.end))
        };
        let mut styled = offset(range.start)..offset(range.end);
        // Inside a change that covers several characters the offsets are a guess.
        styled.start = text.floor_char_boundary(styled.start);
        styled.end = text.ceil_char_boundary(styled.end.max(styled.start));
        let (mut replaced, mut adjusted);
        let (text, changes) = if transform == span.transform {
            (text, changes)
        } else {
            let mut transformer = TextTransformer::default();
            let (unit, edits) =
                transformer.transform(&source[range.clone()], &transform, "", false);
            replaced = text.to_owned();
            replaced.replace_range(styled.clone(), unit);
            adjusted = changes.to_vec();
            let start = adjusted.partition_point(|c| c.source.end <= range.start);
            let end = adjusted.partition_point(|c| c.source.start < range.end);
            for change in &mut adjusted[end..] {
                change.text.start = change.text.start - styled.len() + unit.len();
                change.text.end = change.text.end - styled.len() + unit.len();
            }
            adjusted.splice(
                start..end,
                edits.iter().map(|c| TextChange {
                    source: (range.start + c.source.start..range.start + c.source.end).into(),
                    text: (styled.start + c.text.start..styled.start + c.text.end).into(),
                }),
            );
            styled.end = styled.start + unit.len();
            (replaced.as_str(), adjusted.as_slice())
        };
        self.collapser.first_letter = Some((
            styled,
            SpanStyle {
                style: letter,
                parent: Some(span.style),
            },
        ));
        let start = self.collapser.text().len();
        self.collapser.push_text(
            &mut self.runs,
            parent,
            node,
            source,
            text,
            changes,
            span.white_space,
        );
        self.collapser.first_letter = None;
        let range = start..self.collapser.text().len();
        let breaks = &mut self.scratch.edge_breaks;
        breaks.push_text(range, span.line_break, span.white_space);
    }

    /// Pushes text generated for `node` (e.g. a list marker), which has no source offsets and
    /// isn't transformed.
    pub fn push_generated_text(&mut self, node: u64, text: &str) {
        let white_space = self.scratch.spans.last().unwrap().white_space;
        let style = self.current_style();
        self.collapser
            .push_generated(&mut self.runs, style, node, text, white_space);
    }

    /// Pushes a forced line break (e.g. `<br>`) for `node`.
    pub fn push_line_break(&mut self, node: u64) {
        let style = self.current_style();
        self.collapser.push_line_break(style, node);
        self.push_word_boundary();
    }

    /// A forced break gives an otherwise empty line its height.
    pub fn push_quirks_line_break(&mut self, node: u64) {
        let style = if self.collapser.at_line_start() {
            self.current_style()
        } else {
            self.box_style()
        };
        self.collapser.push_line_break(style, node);
        self.push_word_boundary();
    }

    /// Pushes an in-flow inline box for `node`, with its `index` set to the byte offset of its
    /// U+FFFC in the layout text, and returns that offset.
    pub fn push_inline_box(&mut self, node: u64, inline_box: InlineBox) -> usize {
        let style = self.box_style();
        let index = self
            .collapser
            .push_inline_box(&mut self.runs, style, node, inline_box);
        let white_space = self.scratch.spans.last().unwrap().white_space;
        let range = index..index + INLINE_BOX_CHAR.len_utf8();
        let breaks = &mut self.scratch.edge_breaks;
        breaks.push_text(range, LineBreakConfig::default(), white_space);
        self.push_word_boundary();
        index
    }

    /// Pushes the start edge of the current span (its margin, border and padding there) as
    /// `inline_box`, which should have no height. Push it before the content of the span, and
    /// the [end edge](Self::push_end_edge) after that. Unlike an atomic inline, an edge has no
    /// effect on white space and adds no opportunity to break the line: a start edge stays with
    /// what follows it, and an end edge with what precedes it.
    pub fn push_start_edge(&mut self, inline_box: InlineBox) {
        self.push_edge(inline_box, false, false);
    }

    /// Pushes the end edge of the current span. See [`push_start_edge`](Self::push_start_edge).
    /// If it `yields`, line breaking also stops at two [`FloatedBox`]es with the same id: one after
    /// it, and one before all of the text in one piece with it, that a line cannot wrap in.
    pub fn push_end_edge(&mut self, inline_box: InlineBox, yields: bool) {
        self.push_edge(inline_box, true, yields);
    }

    fn push_edge(&mut self, inline_box: InlineBox, is_end: bool, yields: bool) {
        let [.., parent, span] = self.scratch.spans.as_slice() else {
            unreachable!("the root span has no edges");
        };
        // Where a line can wrap beside an edge is up to the parent. It never wraps between the edge
        // and the content of the span (see `EdgeBreaks`), not even in an emergency.
        let wrap = if parent.white_space.wrap {
            TextWrapMode::Wrap
        } else {
            TextWrapMode::NoWrap
        };
        let style = SpanStyle {
            style: span.style,
            parent: span.parent_style,
        };
        let style = match span.edge_style {
            Some(style) => style,
            None => self.collapser.push_edge_style(style, wrap),
        };
        let bounds = match span.bounds {
            Some(bounds) => bounds,
            None => self.collapser.open_bounds(span.start),
        };
        let span = self.scratch.spans.last_mut().unwrap();
        (span.edge_style, span.bounds) = (Some(style), Some(bounds));
        let moved = self
            .collapser
            .push_edge(style, inline_box, is_end, yields, bounds);
        if let Some((at, len)) = moved {
            self.scratch.transformer.text_moved(at, len);
        }
    }

    /// Pushes a floated box for `node`, with its `index` set to its byte offset in the layout
    /// text, and returns that offset. It takes up no text and doesn't end a collapsible run.
    pub fn push_floated_box(&mut self, node: u64, floated_box: FloatedBox) -> usize {
        let index = self.collapser.push_out_of_flow_box(node);
        self.runs.push_floated_box(FloatedBox {
            index,
            ..floated_box
        });
        index
    }

    /// Records the position of an out-of-flow box that Parley doesn't lay out (e.g. absolutely
    /// positioned) for `node`, and returns its byte offset in the layout text.
    pub fn push_out_of_flow_box(&mut self, node: u64) -> usize {
        self.collapser.push_out_of_flow_box(node)
    }

    /// Forces a word boundary for `text-transform: capitalize` at the end of the text so far.
    pub fn push_word_boundary(&mut self) {
        self.scratch
            .transformer
            .word_break(self.collapser.text().len());
    }

    /// Starts a new shaping segment at the end of the text so far (before any pending
    /// collapsible white space).
    pub fn push_shaping_split(&mut self) {
        // No edge may go before this anymore
        self.collapser.push_break_run();
        self.runs.push_shaping_split(self.collapser.text().len());
    }

    /// The layout text so far, not including pending collapsible white space.
    pub fn text(&self) -> &str {
        self.collapser.text()
    }

    /// Whether the text so far is followed by pending collapsible white space.
    pub fn has_pending_whitespace(&self) -> bool {
        self.collapser.has_pending_whitespace()
    }

    /// Sets the base direction of the text. If it is automatic, each paragraph has the order for the
    /// direction of its own content, but all of them are aligned in the direction of the first one.
    pub fn set_base_direction(&mut self, base_direction: BaseDirection) {
        if base_direction == BaseDirection::Auto {
            self.collapser.set_plaintext();
        }
        self.runs.set_base_direction(base_direction);
        self.scratch.edge_breaks.base_direction = base_direction;
    }

    /// Sets a callback that overrides the line break opportunities Parley finds. It is not used
    /// for text with [edges](Self::push_start_edge).
    pub fn set_line_break_override(&mut self, overrides: Option<&'a LineBreakOverrideFn>) {
        self.runs.set_line_break_override(overrides);
    }

    /// Sets the dictionary provider for line breaking.
    pub fn set_dictionary_provider(&mut self, provider: Option<&'a dyn DictionaryProvider>) {
        self.runs.set_dictionary_provider(provider);
    }

    /// Drops any white space at the end of the text, builds `layout`, and returns the layout
    /// text and its offset map.
    pub fn build_into(mut self, layout: &mut Layout<B>) -> (String, TextOffsetMap) {
        self.collapser.finish_runs(&mut self.runs);
        let breaks = &mut self.scratch.edge_breaks;
        let collapser = &self.collapser;
        breaks.resolve(collapser.text(), collapser.edges(), collapser.bounds());
        if let Some(direction) = breaks.direction() {
            self.runs.set_base_direction(direction);
        }
        for (number, edge) in collapser.edges().iter().enumerate() {
            let EdgeContent::Box {
                inline_box, yields, ..
            } = &edge.content
            else {
                continue;
            };
            if breaks.is_left_out(number) {
                continue;
            }
            let start = edge.start;
            self.runs.push_inline_box(InlineBox {
                index: start + EDGE_BOX_CHAR * INLINE_BOX_CHAR.len_utf8(),
                ..inline_box.clone()
            });
            if *yields {
                for index in [breaks.unit_starts()[number], start + EDGE_LEN] {
                    let id = inline_box.id;
                    self.runs.push_floated_box(FloatedBox { id, index });
                }
            }
        }
        let (mut text, map) = self.collapser.finish();
        if breaks.mark(&mut text) {
            self.runs.set_line_break_override(Some(EDGE_BREAKS));
        }
        self.runs.build_into(layout, &text);
        breaks.unmark(&mut text);
        (text, map)
    }
}
