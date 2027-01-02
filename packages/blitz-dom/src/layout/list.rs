use blitz_traits::node_id::NodeId;
use markup5ever::local_name;
use parley::{StyleProperty, TextStyle};
use parley_web::{CaseTransform, InlineBuilder, TextTransformer};
use selectors::context::{
    MatchingContext, MatchingForInvalidation, MatchingMode, NeedsSelectorFlags, SelectorCaches,
};
use style::applicable_declarations::ApplicableDeclarationList;
use style::computed_values::list_style_type::T as ListStyleType;
use style::context::CascadeInputs;
use style::properties::{ComputedValues, LonghandId, PropertyDeclarationId};
use style::rule_tree::RuleCascadeFlags;
use style::selector_parser::{PseudoElement, RestyleDamage, SelectorImpl};
use style::servo_arc::Arc as ServoArc;
use style::shared_lock::StylesheetGuards;
use style::stylist::RuleInclusion;
use style::values::computed::Content;
use style::values::specified::Display as StyloDisplay;
use style::{
    computed_values::list_style_position::T as ListStylePosition, counter_style::CounterStyle,
};
use stylo_taffy::CopyStyleGetters;
use taffy::{
    BlockContext, BoxSizing, CoreStyle as _, Dimension, Display, LayoutInput, LayoutOutput,
    LayoutPartialTree as _, MaybeResolve as _, Point, RequestedAxis, RequestedBaselines,
    ResolveOrZero as _, RunMode, ScrollableOverflow, SizingMode, compute_block_layout,
};

use super::construct::in_flow;
use super::counters::{
    AFTER, BEFORE, Counters, LIST_ITEM, Level, ReversedStart, has_style_containment, uses_counters,
};
use super::damage::{ALL_DAMAGE, CONSTRUCT_BOX, CONSTRUCT_FC};
use super::inline::NO_STRUT;
use super::{LayoutPassState, resolve_calc_value};
use crate::{
    BaseDocument, ElementData, Node, NodeData, dom_node_id,
    node::{ListItemLayout, ListItemLayoutPosition, Marker, TextBrush},
    qual_name,
    stylo::BlitzNode,
    text::parley::stylo_to_parley,
};

/// Bullet glyphs live in the bundled bullet font. Without that a marker like disclosure-closed
/// (U+25B8) falls back to the element's own font and renders as a missing glyph. The glyph stands in
/// for one of the element's font, which the line is that of, so it must not make the line taller.
pub(super) fn push_bullet(
    builder: &mut InlineBuilder<'_, TextBrush>,
    marker_id: u64,
    bullet: char,
) {
    let style = [
        StyleProperty::FontFamily("Bullet, monospace, sans-serif".into()),
        StyleProperty::LineHeight(NO_STRUT),
    ];
    builder.push_modified_span(style, CaseTransform::NONE);
    builder.push_generated_text(marker_id, bullet.encode_utf8(&mut [0u8; 4]));
    builder.pop_span();
}

impl BaseDocument {
    /// Update the counters, number the list items and make their markers. Counters go through all boxes, so
    /// what uses them can be in boxes that have no change. Returns whether damage has to be propagated
    /// again.
    pub(crate) fn update_all_counters(&mut self, root_id: NodeId) -> bool {
        self.has_counters = false;
        let mut counters = Counters::default();
        let mut level = counters.start_level(None);
        let style = self.nodes[root_id]
            .primary_styles()
            .map(|style| style.clone());
        let Some(style) = style else {
            return false;
        };
        self.update_counters(&mut counters, &mut level, &style, Some(root_id), None);
        self.update_counters_in_box(root_id, &style, &mut counters, level.list)
    }

    /// `list` is the counter of the list around the box.
    fn update_counters_in_box(
        &mut self,
        id: NodeId,
        style: &ComputedValues,
        counters: &mut Counters,
        list: Option<usize>,
    ) -> bool {
        let is_contained = has_style_containment(style);
        let mut level = match self.list_counter(id, style) {
            Some((value, step)) => counters.start_list(value, step),
            None => counters.start_level(list.filter(|_| !is_contained)),
        };
        let outside = is_contained.then(|| counters.contain(&level));
        let has_damage = self.update_counters_in(id, counters, &mut level);
        counters.end_level(level);
        if let Some(outside) = outside {
            counters.end_containment(outside);
        }
        has_damage
    }

    fn update_counters_in(
        &mut self,
        id: NodeId,
        counters: &mut Counters,
        level: &mut Level,
    ) -> bool {
        self.has_counters |= uses_counters(&self.nodes[id]);
        let mut is_new = self.count_pseudo(id, BEFORE, counters, level);
        let mut has_damage = false;
        // The children have to stay in their place, as selectors for `::marker` can depend on that.
        let mut index = 0;
        while let Some(&child) = self.nodes[id].children.get(index) {
            index += 1;
            let node = &self.nodes[child];
            let Some(style) = node.primary_styles().map(|style| style.clone()) else {
                continue;
            };
            let display = style.clone_display();
            let number = if display.is_none() || display.is_contents() {
                None
            } else {
                let place = Some((id, index));
                self.update_counters(counters, level, &style, Some(child), place)
            };
            if let Some(number) = number {
                self.has_counters = true;
                has_damage |= self.set_list_marker(child, number, counters);
            } else if self.nodes[child].list_item().is_some() {
                self.nodes[child].element_data_mut().unwrap().list_item_data = None;
            }
            if display.is_none() {
                continue;
            }
            if display.is_contents() {
                // Without a box, what is in it takes part with its siblings. But items are numbered
                // together by parent.
                let own = level.own.take();
                level.contents.push((id, index));
                has_damage |= self.update_counters_in(child, counters, level);
                level.contents.pop();
                counters.end_own(level);
                level.own = own;
                continue;
            }
            has_damage |= self.update_counters_in_box(child, &style, counters, level.list);
        }
        is_new |= self.count_pseudo(id, AFTER, counters, level);
        if is_new && !is_built(&self.nodes[id]) {
            self.nodes[id].insert_damage(ALL_DAMAGE);
            has_damage = true;
        }
        has_damage
    }

    /// The value and the step of the counter that a list starts for the items in it
    fn list_counter(&self, id: NodeId, style: &ComputedValues) -> Option<(i64, i32)> {
        let node = &self.nodes[id];
        if !is_list(node, style.clone_display()) {
            return None;
        }
        let element = node.element_data()?;
        let is_ol = element.name.local == local_name!("ol");
        // The UA style sheet has zero
        let mut resets = style.get_counters().counter_reset.iter();
        let reset = resets.rfind(|it| it.name.0 == *LIST_ITEM && (it.is_reversed || it.value != 0));
        let is_reversed = is_ol && element.has_attr(local_name!("reversed"));
        let step = if is_reversed || reset.is_some_and(|it| it.is_reversed) {
            -1
        } else {
            1
        };
        let start = is_ol.then(|| element.attr_parsed::<i32>(local_name!("start")));
        let value = match (reset, start.flatten()) {
            (Some(reset), _) if reset.value != i32::MIN => reset.value.into(),
            (_, Some(start)) => i64::from(start) - i64::from(step),
            _ if step == 1 => 0,
            _ => {
                let mut start = ReversedStart::new(self, &LIST_ITEM);
                start.add_content(id);
                start.value()
            }
        };
        Some((value, step))
    }

    /// Make the marker of `::before` or `::after` if that is a list item.
    pub(super) fn set_pseudo_marker(&mut self, id: NodeId, index: usize, pseudo: NodeId) {
        let counters = self.nodes[id].element_data();
        let counters = counters.and_then(|element| element.pseudo_counters.as_ref());
        match counters.and_then(|counters| counters[index].number) {
            Some(number) => {
                self.set_list_marker(pseudo, number, &mut Counters::default());
            }
            None => {
                self.nodes[pseudo]
                    .element_data_mut()
                    .unwrap()
                    .list_item_data = None
            }
        }
    }

    /// Returns whether the item needs a new box for the marker.
    fn set_list_marker(&mut self, id: NodeId, number: i32, counters: &mut Counters) -> bool {
        let is_built = is_built(&self.nodes[id]);
        // The selectors of `::before::marker` are not supported
        if is_built && !self.nodes[id].is_anonymous() {
            let style = self.marker_style(id, &mut counters.selector_caches);
            self.set_marker_node(id, style);
        }
        let node = &self.nodes[id];
        let old = node.list_item();
        let marker_node = node.marker().map(|id| &self.nodes[id]);
        let marker_style = marker_node.and_then(Node::primary_styles);
        let marker = match marker_style.as_ref().map(|it| &it.get_counters().content) {
            Some(Content::None) => None,
            Some(Content::Items(_)) => {
                (counters.text_of(marker_style.as_ref().unwrap())).map(Marker::String)
            }
            _ => marker_for_style(node.primary_styles().unwrap().get_list_style_type(), number),
        };
        let marker = match (marker, &marker_style) {
            (Some(Marker::String(text)), Some(style)) => {
                Some(Marker::String(transform_marker(node, style, text)))
            }
            (marker, _) => marker,
        };
        drop(marker_style);
        if !is_built && old.map(|old| &old.marker) == marker.as_ref() {
            return false;
        }
        // Only the line of a marker outside of the box has an effect on the layout of that
        let old_line = old.map(ListItemLayout::outside_line);
        let from_layout = old.map(|old| {
            let offset = old.content_box_subpixel_offset;
            (old.first_baseline, old.has_first_line, offset)
        });
        let mut layout = marker.map(|marker| list_item_layout(self, id, marker));
        if let (Some(layout), Some(from_layout)) = (&mut layout, from_layout) {
            (
                layout.first_baseline,
                layout.has_first_line,
                layout.content_box_subpixel_offset,
            ) = from_layout;
        }
        let line = layout.as_ref().map(ListItemLayout::outside_line);
        let is_new_text = old_line == Some(None) || line == Some(None);
        let node = &mut self.nodes[id];
        node.element_data_mut().unwrap().list_item_data = layout.map(Box::new);
        if is_built || (!is_new_text && old_line == line) {
            return false;
        }
        node.insert_damage(ALL_DAMAGE);
        true
    }
}

impl BaseDocument {
    /// The style of the `::marker` of a list item, if a rule is for it. It has that of the item otherwise.
    /// The caches are kept for the next items, as a rule can depend on the place of an item.
    fn marker_style(
        &self,
        id: NodeId,
        caches: &mut SelectorCaches,
    ) -> Option<ServoArc<ComputedValues>> {
        let node = &self.nodes[id];
        let item = node.primary_styles()?;
        let guard = self.guard.read();
        let guards = StylesheetGuards::same(&guard);
        let marker = PseudoElement::Marker;
        let animations = Default::default();
        let mut declarations = ApplicableDeclarationList::new();
        let mut context = MatchingContext::<SelectorImpl>::new(
            MatchingMode::ForStatelessPseudoElement,
            None,
            caches,
            self.stylist.quirks_mode(),
            NeedsSelectorFlags::Yes,
            MatchingForInvalidation::No,
        );
        context.extra_data.originating_element_style = Some(&item);
        self.stylist.push_applicable_declarations(
            BlitzNode(node),
            Some(&marker),
            None,
            None,
            &animations,
            RuleInclusion::All,
            &mut declarations,
            &mut context,
        );
        if declarations.is_empty() {
            return None;
        }
        let rules = self
            .stylist
            .rule_tree()
            .compute_rule_node(&mut declarations, &guards);
        let inputs = CascadeInputs {
            rules: Some(rules),
            visited_rules: None,
            flags: context.extra_data.cascade_input_flags,
            included_cascade_flags: RuleCascadeFlags::empty(),
        };
        Some(self.stylist.compute_pseudo_element_style_with_inputs(
            inputs,
            &marker,
            &guards,
            Some(&item),
            Some(BlitzNode(node)),
        ))
    }

    fn set_marker_node(&mut self, id: NodeId, style: Option<ServoArc<ComputedValues>>) {
        let old = self.nodes[id].marker();
        let Some(style) = style else {
            if let Some(old) = old {
                self.remove_node_from_tree(old);
                self.nodes[id].element_data_mut().unwrap().marker = None;
            }
            return;
        };
        let marker = old.unwrap_or_else(|| {
            let element = ElementData::new(qual_name!("div", html), Vec::new());
            let marker = self.create_node(NodeData::AnonymousBlock(Box::new(element)));
            self.nodes[marker].parent = Some(id);
            marker
        });
        self.nodes[id].element_data_mut().unwrap().marker = Some(marker);
        let data = self.nodes[marker].stylo_element_data_mut();
        data.ensure_init_mut().styles.primary = Some(style);
    }

    /// The style of `::marker` is cascaded lazily, outside the diff of the list item's own.
    pub(crate) fn damage_changed_marker(&mut self, id: NodeId, caches: &mut SelectorCaches) {
        let new = self.marker_style(id, caches);
        let old = self.nodes[id].marker().map(|id| &self.nodes[id]);
        let old = old.and_then(Node::primary_styles).map(|it| it.clone());
        let is_same = match (&old, &new) {
            (Some(old), Some(new)) => {
                let difference = RestyleDamage::compute_style_difference::<BlitzNode>(old, new);
                difference.damage.is_empty()
            }
            (old, new) => old.is_none() && new.is_none(),
        };
        if !is_same {
            self.nodes[id].insert_damage(ALL_DAMAGE);
        }
    }
}

/// The text style of a marker that has its own style
pub(super) fn marker_text_style(
    item: &Node,
    marker: &Node,
) -> Option<TextStyle<'static, 'static, TextBrush>> {
    let style = marker.primary_styles()?;
    let mut text_style = stylo_to_parley::style(item.id, &style);
    text_style.brush.first_letter = Some(marker.id);
    Some(text_style)
}

/// Apply the `text-transform` of a `::marker` rule. By the UA style sheet of css-lists-3 §3.1 it is not
/// inherited.
fn transform_marker(item: &Node, style: &ComputedValues, text: String) -> String {
    let guard = item
        .element_data()
        .and_then(|element| element.guard.as_ref());
    let (Some(guard), Some(rules)) = (guard, &style.rules) else {
        return text;
    };
    let guard = guard.read();
    let property = PropertyDeclarationId::Longhand(LonghandId::TextTransform);
    let has_transform = rules.self_and_ancestors().any(|rule| {
        (rule.style_source()).is_some_and(|source| source.read(&guard).contains(property))
    });
    if !has_transform {
        return text;
    }
    let transform = stylo_to_parley::case_transform(style);
    let mut transformer = TextTransformer::default();
    transformer
        .transform(&text, &transform, "", false)
        .0
        .to_string()
}

impl LayoutPassState<'_> {
    /// Lay out a list item that holds blocks and has a marker outside of it. The marker is on the first
    /// line in the blocks. As in Chrome, the blocks move down if it reaches above that, and an item
    /// without a line is as high as the marker (https://github.com/w3c/csswg-drafts/issues/2418).
    #[inline(never)]
    pub(super) fn compute_list_item_layout(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
        marker_line: (f32, f32),
    ) -> LayoutOutput {
        let needs_line = inputs.run_mode == RunMode::PerformLayout
            || inputs.known_dimensions.height.is_none() && inputs.axis != RequestedAxis::Horizontal
            || inputs.requested_baselines.first();
        let mut block_inputs = inputs;
        if needs_line {
            block_inputs.requested_baselines =
                RequestedBaselines::new(true, inputs.requested_baselines.last());
        }
        let mut output = compute_block_layout(self, node_id, block_inputs, block_ctx);
        if needs_line {
            self.make_space_for_marker(node_id, inputs, marker_line, &mut output);
        }
        output
    }

    #[inline(never)]
    fn make_space_for_marker(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
        (ascent, line_height): (f32, f32),
        output: &mut LayoutOutput,
    ) {
        let id = dom_node_id(node_id);
        let has_first_line = output
            .baselines
            .first()
            .and_then(|_| self.find_first_line(id));
        let item = self.nodes[id].element_data_mut();
        if let Some(item) = item.and_then(|element| element.list_item_data.as_mut()) {
            item.has_first_line = has_first_line;
        }
        let style = self.get_core_container_style(node_id);
        let parent_size = inputs.parent_size;
        let padding_border = style
            .padding()
            .resolve_or_zero(parent_size.width, resolve_calc_value)
            + style
                .border()
                .resolve_or_zero(parent_size.width, resolve_calc_value);
        let content_top = padding_border.top;
        let baseline = output
            .baselines
            .first()
            .filter(|_| has_first_line == Some(true));
        let (space, min_height) = match baseline {
            Some(baseline) => ((ascent - (baseline - content_top)).max(0.0), 0.0),
            None => (0.0, line_height),
        };
        let has_own_limits = inputs.sizing_mode != SizingMode::ContentSize;
        let resolve = |size: Dimension| {
            let size = size.maybe_resolve(parent_size.height, resolve_calc_value);
            let adjustment = match style.box_sizing() {
                BoxSizing::ContentBox => padding_border.vertical_axis_sum(),
                BoxSizing::BorderBox => 0.0,
            };
            size.filter(|_| has_own_limits)
                .map(|size| size + adjustment)
        };
        let has_height =
            inputs.known_dimensions.height.is_some() || resolve(style.size().height).is_some();
        let own_min_height = resolve(style.min_size().height).unwrap_or(0.0);
        let max_height = resolve(style.max_size().height).unwrap_or(f32::INFINITY);
        drop(style);

        if !has_height {
            let old = output.size.height;
            let mut height = old + space;
            if space > 0.0 && own_min_height > 0.0 && own_min_height == old {
                // The minimum can have room for the marker already
                let content = self.measure_without_min_height(node_id, inputs);
                height = old.max(content.size.height + space);
                if height > old {
                    output.bottom_margin = content.bottom_margin;
                }
            }
            output.size.height = height.max(min_height).min(max_height).max(old);
        }

        output.margins_can_collapse_through = false;
        output.baselines = output.baselines.offset(space);
        if inputs.run_mode == RunMode::PerformLayout {
            if space > 0.0 {
                self.move_blocks_down(id, space, output);
            }
            let node = &mut self.nodes[id];
            // Painting does not lay the marker out in the writing mode
            let is_vertical =
                (node.primary_styles()).is_some_and(|style| style.writing_mode.is_vertical());
            if let Some(item) = node
                .element_data_mut()
                .and_then(|element| element.list_item_data.as_mut())
            {
                item.first_baseline = baseline
                    .filter(|_| !is_vertical)
                    .map(|baseline| baseline + space - content_top);
            }
        }
        output.baselines = output.baselines.retain(inputs.requested_baselines);
    }

    #[inline(never)]
    fn measure_without_min_height(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
    ) -> LayoutOutput {
        let limits = self
            .quirks_limits
            .replace((dom_node_id(node_id), Some(0.0), None));
        let inputs = LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: RequestedAxis::Both,
            requested_baselines: RequestedBaselines::NONE,
            ..inputs
        };
        let output = compute_block_layout(self, node_id, inputs, None);
        self.quirks_limits = limits;
        output
    }

    /// Whether the first baseline in a block container is that of a line. It can also be the bottom of a
    /// scroll container without any (`Some(false)`), which a marker is not aligned with.
    fn has_first_line(&self, id: NodeId) -> Option<bool> {
        let node = &self.nodes[id];
        if node.flags.is_inline_root() {
            let text = node.element_data()?.inline_layout_data.as_ref()?;
            let has_line = !text.text.is_empty()
                || text.layout.inline_boxes().len() > 0
                || node.list_item().is_some();
            return has_line.then_some(true);
        }
        // Found for the layout of that item, which is before that of the one around it
        if let Some(has_line) = node.list_item().and_then(|item| item.has_first_line) {
            return Some(has_line);
        }
        if node.is_replaced_element() {
            return None;
        }
        if !matches!(node.taffy_display(), Display::Block | Display::FlowRoot) {
            return Some(true);
        }
        self.find_first_line(id)
    }

    fn find_first_line(&self, id: NodeId) -> Option<bool> {
        let children = self.nodes[id].layout_children.borrow();
        children.iter().flatten().find_map(|&child| {
            let node = &self.nodes[child];
            if !in_flow(node)
                || node
                    .display_style()
                    .is_some_and(|display| display.is_none())
            {
                return None;
            }
            let is_scroll_container = self.is_scroll_container(child);
            self.has_first_line(child)
                .or(is_scroll_container.then_some(false))
        })
    }

    /// Floats stay, as the lines around them have been laid out already.
    fn move_blocks_down(&mut self, id: NodeId, space: f32, output: &mut LayoutOutput) {
        let children = self.nodes[id].layout_children.take();
        for &child in children.iter().flatten() {
            let child = &mut self.nodes[child];
            if in_flow(child) {
                child.unrounded_layout_mut().location.y += space;
            }
        }
        self.nodes[id].layout_children.replace(children);
        output.oof_candidates.translate(Point { x: 0.0, y: space });
        let overflow = output.scrollable_overflow_rect;
        let mut rect = overflow.rect();
        rect.bottom += space;
        output.scrollable_overflow_rect = ScrollableOverflow::new(rect, overflow.is_reversed());
    }
}

pub(super) fn is_numbered(node: &Node, display: StyloDisplay) -> bool {
    display.is_list_item() && !node.is_fieldset()
}

/// Whether the element has list items of its own
pub(super) fn is_list(node: &Node, display: StyloDisplay) -> bool {
    !display.is_contents()
        && node.element_data().is_some_and(|element| {
            matches!(
                element.name.local,
                local_name!("ol") | local_name!("ul") | local_name!("menu")
            )
        })
}

fn is_built(node: &Node) -> bool {
    node.damage()
        .is_some_and(|damage| damage.intersects(CONSTRUCT_BOX | CONSTRUCT_FC))
}

fn list_item_layout(doc: &mut BaseDocument, child_id: NodeId, marker: Marker) -> ListItemLayout {
    let node = &doc.nodes[child_id];
    let styles = node.primary_styles().unwrap();
    // The marker of an inline box is in the line with it
    let list_style_position = if styles.clone_display().is_inline_flow() {
        ListStylePosition::Inside
    } else {
        styles.clone_list_style_position()
    };

    let position = match list_style_position {
        ListStylePosition::Inside => ListItemLayoutPosition::Inside,
        ListStylePosition::Outside => {
            let marker_node = node.marker().map(|id| &doc.nodes[id]);
            let own_style = marker_node.and_then(|marker| marker_text_style(node, marker));
            let mut parley_style =
                own_style.unwrap_or_else(|| stylo_to_parley::style(child_id, &styles));
            // The UA stylesheet gives `::marker` `white-space: pre` (CSS Lists 3
            // §3.1). Without it the builder collapses the trailing space of
            // "1. " away and an outside marker ends flush against the item text.
            parley_style.white_space_collapse = parley::WhiteSpaceCollapse::Preserve;

            let mut font_ctx = doc.font_ctx.lock().unwrap();
            let runs = doc
                .layout_ctx
                .style_run_builder(&mut font_ctx, doc.viewport.scale(), true);
            let mut builder = InlineBuilder::new(
                runs,
                &mut doc.inline_scratch,
                parley_style,
                CaseTransform::NONE,
                String::new(),
            );
            let marker_id = child_id.as_u64();
            match &marker {
                Marker::Char(char) => push_bullet(&mut builder, marker_id, *char),
                Marker::String(str) => builder.push_generated_text(marker_id, str),
            };

            let mut layout = parley::Layout::new();
            builder.build_into(&mut layout);
            let width = layout.calculate_content_widths().max;
            layout.break_all_lines(Some(width));

            ListItemLayoutPosition::Outside(Box::new(layout))
        }
    };

    ListItemLayout {
        marker,
        position,
        content_box_subpixel_offset: taffy::Point::ZERO,
        first_baseline: None,
        has_first_line: None,
    }
}

// Determine the marker to render for a given list style type
fn marker_for_style(list_style_type: &ListStyleType, number: i32) -> Option<Marker> {
    let style = &list_style_type.0;
    let text = counter_text(style, number);
    Some(match style {
        CounterStyle::None => return None,
        CounterStyle::Name(_) if style.is_bullet() => Marker::Char(text.chars().next()?),
        CounterStyle::Name(name) if &*name.0 == "cjk-decimal" && number >= 0 => {
            Marker::String(text + "、")
        }
        CounterStyle::Name(_) => Marker::String(text + ". "),
        CounterStyle::String(_) | CounterStyle::Symbols { .. } => Marker::String(text),
    })
}

/// A number in a counter style, without what is around it in a marker
pub(super) fn counter_text(style: &CounterStyle, number: i32) -> String {
    let name = match style {
        CounterStyle::None => return String::new(),
        CounterStyle::Name(name) => &*name.0,
        CounterStyle::String(atom_string) => return atom_string.as_ref().to_string(),
        CounterStyle::Symbols { symbols, .. } => {
            // Use symbols from counter-style definition
            let syms = &symbols.0;
            if syms.is_empty() {
                return "•".to_string();
            }
            // Cycle through symbols based on index: 1st, 2nd, 1st, 2nd, etc.
            let index = i64::from(number) - 1;
            let idx = index.rem_euclid(syms.len() as i64) as usize;
            // Symbol is String or Ident variant, extract the string value
            return match &syms[idx] {
                style::counter_style::Symbol::String(s) => s.to_string(),
                style::counter_style::Symbol::Ident(id) => id.0.to_string(),
            };
        }
    };
    // From 0, if the style has a marker for the number
    let index = usize::try_from(number).ok().and_then(|n| n.checked_sub(1));
    let text = match name {
        "disc" => Some("•".to_string()),
        "circle" => Some("◦".to_string()),
        "square" => Some("▪".to_string()),
        "disclosure-open" => Some("▾".to_string()),
        "disclosure-closed" => Some("▸".to_string()),
        "decimal-leading-zero" => Some(format!("{number:02}")),
        "lower-alpha" | "lower-latin" => index.map(|index| alphabetic('a'..='z', index)),
        "upper-alpha" | "upper-latin" => index.map(|index| alphabetic('A'..='Z', index)),
        // Without the final sigma
        "lower-greek" => {
            index.map(|index| alphabetic(('α'..='ω').filter(|letter| *letter != 'ς'), index))
        }
        "lower-roman" => roman(number).map(|text| text.to_lowercase()),
        "upper-roman" => roman(number),
        "armenian" | "upper-armenian" => by_place(&ARMENIAN, number),
        "lower-armenian" => by_place(&ARMENIAN, number).map(|text| text.to_lowercase()),
        "georgian" => by_place(&GEORGIAN, number),
        "cjk-decimal" => usize::try_from(number).ok().map(cjk_decimal_marker),
        // Also for a name without a counter style
        _ => None,
    };
    text.unwrap_or_else(|| number.to_string())
}

const ROMAN: [(i32, &str); 13] = [
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

// The letters for 1 to 9 of each place
const ARMENIAN: [(i32, &str); 4] = [
    (1000, "ՌՍՎՏՐՑՒՓՔ"),
    (100, "ՃՄՅՆՇՈՉՊՋ"),
    (10, "ԺԻԼԽԾԿՀՁՂ"),
    (1, "ԱԲԳԴԵԶԷԸԹ"),
];

const GEORGIAN: [(i32, &str); 5] = [
    (10000, "ჵ"),
    (1000, "ჩცძწჭხჴჯჰ"),
    (100, "რსტჳფქღყშ"),
    (10, "იკლმნჲოპჟ"),
    (1, "აბგდევზჱთ"),
];

fn roman(mut number: i32) -> Option<String> {
    if !(1..=3999).contains(&number) {
        return None;
    }
    let mut text = String::new();
    for (value, symbol) in ROMAN {
        while number >= value {
            text.push_str(symbol);
            number -= value;
        }
    }
    Some(text)
}

fn by_place(places: &[(i32, &str)], mut number: i32) -> Option<String> {
    if number < 1 {
        return None;
    }
    let mut text = String::new();
    for &(place, letters) in places {
        if number >= place {
            text.push(letters.chars().nth((number / place - 1) as usize)?);
            number %= place;
        }
    }
    Some(text)
}

/// The text for an index from 0 on, with more letters after the last one
fn alphabetic(letters: impl Iterator<Item = char>, mut index: usize) -> String {
    let letters: Vec<char> = letters.collect();
    let mut text = Vec::new();
    loop {
        text.push(letters[index % letters.len()]);
        match (index / letters.len()).checked_sub(1) {
            Some(rest) => index = rest,
            None => return text.iter().rev().collect(),
        }
    }
}

fn cjk_decimal_marker(ordinal: usize) -> String {
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];

    let exponent = ordinal.checked_ilog10().unwrap_or(0);
    // The digits each occupy three UTF-8 bytes, like the suffix of a marker.
    let mut marker = String::with_capacity(3 * (exponent as usize + 2));
    let mut divisor = 10usize.pow(exponent);
    while divisor != 0 {
        marker.push(DIGITS[(ordinal / divisor) % 10]);
        divisor /= 10;
    }
    marker
}

#[cfg(test)]
mod tests {
    use crate::node::Marker;
    use style::{
        Atom,
        counter_style::CounterStyle,
        values::{CustomIdent, computed::ListStyleType},
    };

    use super::marker_for_style;

    fn list_style(s: &str) -> ListStyleType {
        ListStyleType(CounterStyle::Name(CustomIdent(Atom::from(s))))
    }

    #[test]
    fn test_marker_for_disc() {
        let result = marker_for_style(&ListStyleType::disc(), 1);
        assert_eq!(result, Some(Marker::Char('•')));
    }

    #[test]
    fn test_marker_for_decimal() {
        let result_1 = marker_for_style(&list_style("decimal"), 1);
        let result_2 = marker_for_style(&list_style("decimal"), 2);
        assert_eq!(result_1, Some(Marker::String("1. ".to_string())));
        assert_eq!(result_2, Some(Marker::String("2. ".to_string())));
    }

    #[test]
    fn test_marker_for_lower_alpha() {
        let result_1 = marker_for_style(&list_style("lower-alpha"), 1);
        let result_2 = marker_for_style(&list_style("lower-alpha"), 2);
        let result_extended_1 = marker_for_style(&list_style("lower-alpha"), 27);
        let result_extended_2 = marker_for_style(&list_style("lower-alpha"), 28);
        assert_eq!(result_1, Some(Marker::String("a. ".to_string())));
        assert_eq!(result_2, Some(Marker::String("b. ".to_string())));
        assert_eq!(result_extended_1, Some(Marker::String("aa. ".to_string())));
        assert_eq!(result_extended_2, Some(Marker::String("ab. ".to_string())));
    }

    #[test]
    fn test_marker_for_upper_alpha() {
        let result_1 = marker_for_style(&list_style("upper-alpha"), 1);
        let result_2 = marker_for_style(&list_style("upper-alpha"), 2);
        let result_extended_1 = marker_for_style(&list_style("upper-alpha"), 27);
        let result_extended_2 = marker_for_style(&list_style("upper-alpha"), 28);
        assert_eq!(result_1, Some(Marker::String("A. ".to_string())));
        assert_eq!(result_2, Some(Marker::String("B. ".to_string())));
        assert_eq!(result_extended_1, Some(Marker::String("AA. ".to_string())));
        assert_eq!(result_extended_2, Some(Marker::String("AB. ".to_string())));
    }
}
