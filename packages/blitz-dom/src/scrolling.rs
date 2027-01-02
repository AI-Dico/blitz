//! Scrolling: user-initiated (interactive) and programmatic scrolling of nodes and the
//! viewport, and the scroll animations (smooth scrolls and flings) which drive them.

use std::time::Duration;

use blitz_traits::events::{BlitzScrollEvent, DomEvent, DomEventData, EventDispatchSource};
use blitz_traits::node_id::NodeId;
use blitz_traits::time::Timestamp;
use markup5ever::{local_name, ns};
use style::logical_geometry::WritingMode;
use style::values::computed::Overflow;
use stylo_taffy::{CopyStyleGetters, WritingModeExt as _};

use crate::events::{DragMode, WheelGesture};
use crate::layout::damage::ALL_DAMAGE;
use crate::node::NodeFlags;
use crate::util::Point;
use crate::{BaseDocument, Node};

fn node_scroll_range(node: &Node, include_hidden: bool) -> (Point<f64>, Point<f64>) {
    let overflow = node.used_overflow();
    let offset = node.scroll_offset();
    let (min, max) = node.scroll_range();
    let range = |overflow, offset, min, max| match overflow {
        _ if node.is_split_inline() => (0.0, 0.0),
        Overflow::Scroll | Overflow::Auto => (min, max),
        Overflow::Hidden if include_hidden => (min, max),
        // The user does not take back what a script has scrolled
        Overflow::Hidden => (offset, offset),
        _ => (0.0, 0.0),
    };
    let x = range(overflow.x, offset.x, min.x, max.x);
    let y = range(overflow.y, offset.y, min.y, max.y);
    (Point { x: x.0, y: y.0 }, Point { x: x.1, y: y.1 })
}

/// The `body` whose properties propagate to the viewport. Containment on either element stops that
/// (css-contain-2 §2). Like in browsers, a later `body` does not step in for the first.
fn propagating_body(root: &Node) -> Option<&Node> {
    let is_html = |node: &Node, name| {
        (node.element_data()).is_some_and(|el| el.name.ns == ns!(html) && el.name.local == name)
    };
    if !is_html(root, local_name!("html")) || !root.has_boxes() || root.has_containment() {
        return None;
    }
    (root.children.iter())
        .map(|&id| &root.tree()[id])
        .find(|node| is_html(node, local_name!("body")))
        .filter(|body| body.has_boxes() && !body.has_containment())
}

/// The `body` whose `overflow` applies to the viewport, as the root element leaves that to it
/// (css-overflow-3 §3.3).
fn viewport_body(root: &Node) -> Option<&Node> {
    let style = root.primary_styles()?;
    let overflow = (style.clone_overflow_x(), style.clone_overflow_y());
    propagating_body(root).filter(|_| overflow == (Overflow::Visible, Overflow::Visible))
}

/// The principal writing mode (css-writing-modes-3 §8), with the `direction`. The page starts at its
/// start edges, and the viewport scrolls from there.
pub(crate) fn principal_writing_mode(root: &Node) -> WritingMode {
    (propagating_body(root).unwrap_or(root).primary_styles())
        .map_or(WritingMode::empty(), |style| style.writing_mode)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollBehavior {
    #[default]
    Auto,
    Instant,
    Smooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollLogicalPosition {
    Start,
    Center,
    End,
    Nearest,
}

impl ScrollLogicalPosition {
    /// The same position in an axis that starts at the left or the top, if this one `is_reversed`
    fn flipped_if(self, is_reversed: bool) -> Self {
        match self {
            Self::Start if is_reversed => Self::End,
            Self::End if is_reversed => Self::Start,
            position => position,
        }
    }
}

/// What a scroll applies to.
///
/// Per the CSS overflow propagation rules the root element has no scrolling mechanism of its
/// own (its overflow, or that of `body`, is applied to the viewport), so [`ScrollTarget::Node`]
/// holding the root element is equivalent to [`ScrollTarget::Viewport`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollTarget {
    Node(NodeId),
    Viewport,
}

/// How far to scroll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrollAmount {
    /// An absolute scroll offset.
    To(Point<f64>),
    /// A delta to apply to the current scroll offset.
    By(Point<f64>),
}

/// What to do with scroll which the target cannot consume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollOverflow {
    /// Discard it: the scroll affects exactly one scroller.
    Clamp,
    /// Transfer it to the next scroller in the scroll chain (the parent node, and eventually
    /// the viewport).
    Chain,
}

/// Who initiated a scroll. Determines which overflow values count as scrollable:
/// `overflow: hidden` boxes have a scrolling box which programmatic scrolls apply to,
/// but no user scrolling mechanism.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollSource {
    /// A user-initiated scroll (wheel, touch, scrollbar drag, keyboard).
    User,
    /// A script-initiated scroll (`scrollTo` and friends, fragment navigation).
    Programmatic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollRequest {
    pub(crate) target: ScrollTarget,
    pub(crate) amount: ScrollAmount,
    pub(crate) overflow: ScrollOverflow,
    pub(crate) source: ScrollSource,
    pub(crate) behavior: ScrollBehavior,
    /// Whether to abort a smooth scroll in progress. Set for user-initiated scrolls, so that
    /// an animation does not fight the user's input for the rest of its duration.
    pub(crate) interrupt_animation: bool,
    /// Timestamp for any `scroll` event produced by this scroll (the causing UI event's
    /// timestamp for input-driven scrolls, or `frame_time()` for programmatic/embedder scrolls).
    pub(crate) timestamp: Timestamp,
}

/// State driving a fling: the scroll which continues, decelerating, after a touch pan
/// is released with some velocity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FlingState {
    pub(crate) target: NodeId,
    /// The time the fling was last advanced to: the release time of the pan which started
    /// it, then the time of each frame which has integrated it.
    pub(crate) last_seen_time: Timestamp,
    /// Velocity in CSS pixels per millisecond.
    pub(crate) x_velocity: f64,
    pub(crate) y_velocity: f64,
}

/// State driving a smooth (animated) scroll towards a target offset. Used for
/// fragment navigation (`#anchor` links) and programmatic smooth scrolling.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScrollToState {
    /// What is being scrolled.
    pub(crate) target: ScrollTarget,
    /// The scroll offset at the start of the animation.
    pub(crate) start: Point<f64>,
    /// The scroll offset to animate towards.
    pub(crate) end: Point<f64>,
    /// The frame time at which the animation started, or `None` until the first resolve
    /// that samples it.
    pub(crate) start_time: Option<Timestamp>,
    /// Total duration of the animation.
    pub(crate) duration: Duration,
}

impl ScrollToState {
    fn progress(&self, now: Timestamp) -> f64 {
        let Some(start_time) = self.start_time else {
            return 0.0;
        };
        ((now - start_time).as_secs_f64() / self.duration.as_secs_f64()).min(1.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ScrollAnimationState {
    None,
    Fling(FlingState),
    /// A smooth scroll of the viewport towards a target offset.
    ScrollTo(ScrollToState),
}

/// Cubic ease-in-out easing function, mapping a normalised time `t` in `[0, 1]`
/// to an eased progress value in `[0, 1]`. Used to give smooth scrolls a natural
/// acceleration/deceleration curve.
fn ease_in_out_cubic(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let f = 2.0 * t - 2.0;
        1.0 + (f * f * f) / 2.0
    }
}

impl BaseDocument {
    /// Find the elements that leave their `overflow` to the viewport, after the styles have changed.
    /// The style of the root element decides what the `overflow` of `body` does, so `body` can need
    /// layout without a change of its own.
    pub(crate) fn update_viewport_overflow(&mut self) {
        let root = self.try_root_element();
        let sources = [root, root.and_then(viewport_body)].map(|node| node.map(|node| node.id));
        let old = std::mem::replace(&mut self.viewport_overflow_sources, sources);
        if old == sources {
            return;
        }
        for id in old.into_iter().chain(sources).flatten() {
            let Some(node) = self.nodes.get_mut(id) else {
                continue;
            };
            let on_viewport = sources.contains(&Some(id));
            if node.flags.contains(NodeFlags::OVERFLOW_ON_VIEWPORT) == on_viewport {
                continue;
            }
            node.flags.set(NodeFlags::OVERFLOW_ON_VIEWPORT, on_viewport);
            node.insert_damage(ALL_DAMAGE);
        }
    }

    /// Whether `overflow` keeps the user from scrolling the viewport on each axis. `visible` is `auto`
    /// there, and `clip` is `hidden`.
    fn viewport_is_hidden(&self) -> Point<bool> {
        let [root, body] = self.viewport_overflow_sources;
        let source = body.or(root).and_then(|id| self.nodes.get(id));
        let hidden = |overflow| matches!(overflow, Overflow::Hidden | Overflow::Clip);
        match source.and_then(Node::primary_styles) {
            Some(style) => Point {
                x: hidden(style.clone_overflow_x()),
                y: hidden(style.clone_overflow_y()),
            },
            None => Point { x: false, y: false },
        }
    }

    pub(crate) fn clamp_node_scroll_offset(&mut self, node_id: NodeId) {
        let node = &self.nodes[node_id];
        if !node.is_element()
            || *node.scroll_offset() == Point::ZERO
            || self
                .try_root_element()
                .is_some_and(|root| root.id == node_id)
        {
            return;
        }
        let (min, max) = node_scroll_range(node, true);
        let current = *node.scroll_offset();
        let clamped = Point {
            x: current.x.clamp(min.x, max.x),
            y: current.y.clamp(min.y, max.y),
        };
        if clamped != current {
            *self.nodes[node_id].scroll_offset_mut() = clamped;
            self.nodes.bump_geometry_generation();
            self.queue_scroll_event(ScrollTarget::Node(node_id), self.frame_time());
        }
    }

    pub(crate) fn reset_node_scroll_state(&mut self, node_id: NodeId) {
        if let Some(layout) = self.nodes[node_id].try_layout_data_mut()
            && layout.scroll_offset != Point::ZERO
        {
            layout.scroll_offset = Point::ZERO;
            self.nodes.bump_geometry_generation();
        }
        if let ScrollAnimationState::ScrollTo(state) = &self.scroll_animation
            && state.target == ScrollTarget::Node(node_id)
        {
            self.scroll_animation = ScrollAnimationState::None;
        }
    }

    pub(crate) fn clamp_viewport_scroll(&mut self) {
        let (current, min, max) = self.scroll_state(ScrollTarget::Viewport, true);
        let clamped = Point {
            x: current.x.clamp(min.x, max.x),
            y: current.y.clamp(min.y, max.y),
        };
        if clamped != current {
            self.set_viewport_scroll(clamped);
            self.queue_scroll_event(ScrollTarget::Viewport, self.frame_time());
        }
    }

    pub(crate) fn clamp_scroll_animation(&mut self) {
        if let ScrollAnimationState::ScrollTo(state) = &self.scroll_animation {
            let state = state.clone();
            let (current, min, max) = self.scroll_state(state.target, true);
            let end = Point {
                x: state.end.x.clamp(min.x, max.x),
                y: state.end.y.clamp(min.y, max.y),
            };
            if current == end || state.start == end {
                self.scroll_animation = ScrollAnimationState::None;
            } else if end != state.end {
                let eased = ease_in_out_cubic(state.progress(self.frame_time()));
                if eased >= 1.0 {
                    self.scroll_animation = ScrollAnimationState::None;
                } else if let ScrollAnimationState::ScrollTo(state) = &mut self.scroll_animation {
                    state.start = Point {
                        x: (current.x - end.x * eased) / (1.0 - eased),
                        y: (current.y - end.y * eased) / (1.0 - eased),
                    };
                    state.end = end;
                }
            }
        }
    }

    /// Apply a scroll to the document, returning whether anything moved.
    ///
    /// This is the single scrolling primitive: user-initiated scrolls
    /// ([`BaseDocument::scroll_chain_by`]) and programmatic scrolls
    /// ([`BaseDocument::scroll_to`]) differ only in the [`ScrollRequest`] they build.
    pub(crate) fn scroll(&mut self, request: ScrollRequest) -> bool {
        self.scroll_with_remainder(request).0
    }

    /// [`scroll`](Self::scroll), also returning what is left of a chained scroll at the viewport, for
    /// the document around this one.
    fn scroll_with_remainder(&mut self, request: ScrollRequest) -> (bool, Point<f64>) {
        if request.interrupt_animation
            && matches!(self.scroll_animation, ScrollAnimationState::ScrollTo(_))
        {
            self.scroll_animation = ScrollAnimationState::None;
        }

        let target = self.canonical_scroll_target(request.target);

        // Text inputs and sub-documents scroll their own content rather than an overflow
        // scrollport, so they only take part in the chained (user-initiated) path.
        if let (ScrollTarget::Node(node_id), ScrollAmount::By(delta), ScrollOverflow::Chain) =
            (target, request.amount, request.overflow)
        {
            if let Some(result) = self.scroll_inner_content_by(node_id, delta, request) {
                return result;
            }
        }

        let include_hidden = request.source == ScrollSource::Programmatic;
        let (current, min, max) = self.scroll_state(target, include_hidden);
        let unclamped = match request.amount {
            ScrollAmount::To(to) => to,
            ScrollAmount::By(by) => Point {
                x: current.x + by.x,
                y: current.y + by.y,
            },
        };
        let end = Point {
            x: unclamped.x.clamp(min.x, max.x),
            y: unclamped.y.clamp(min.y, max.y),
        };

        if self.should_scroll_smoothly(target, request.behavior) {
            self.start_scroll_animation(target, end);
            return (end != current, Point::ZERO);
        }

        let has_changed = self.write_scroll_offset(target, end, request.timestamp);
        if has_changed {
            self.track_scroll(target);
        }

        // Transfer the delta the target could not consume to the next scroller in the chain.
        if request.overflow == ScrollOverflow::Chain {
            let contains = self.contains_scroll(target);
            let remainder = Point {
                x: if contains.x { 0.0 } else { unclamped.x - end.x },
                y: if contains.y { 0.0 } else { unclamped.y - end.y },
            };
            return self.scroll_next_in_chain(target, remainder, request, has_changed);
        }

        (has_changed, Point::ZERO)
    }

    /// Transfer what is left of `request` to the scroller after `target`, if there is any.
    fn scroll_next_in_chain(
        &mut self,
        target: ScrollTarget,
        remainder: Point<f64>,
        request: ScrollRequest,
        has_changed: bool,
    ) -> (bool, Point<f64>) {
        if remainder != Point::ZERO
            && let Some(next) = self.next_scroller_in_chain(target)
        {
            let (next_has_changed, remainder) = self.scroll_with_remainder(ScrollRequest {
                target: next,
                amount: ScrollAmount::By(remainder),
                ..request
            });
            return (has_changed | next_has_changed, remainder);
        }
        (has_changed, remainder)
    }

    /// Scroll a node which scrolls content of its own rather than an overflow scrollport
    /// (a text input or a sub-document), returning `None` if the node is not such a node.
    fn scroll_inner_content_by(
        &mut self,
        node_id: NodeId,
        delta: Point<f64>,
        request: ScrollRequest,
    ) -> Option<(bool, Point<f64>)> {
        let node = self.nodes.get_mut(node_id)?;

        let scrolled = node.subdoc_mut().map(|doc| {
            let mut sub_doc = doc.inner_mut();
            let target = sub_doc
                .get_hover_node_id()
                .map_or(ScrollTarget::Viewport, ScrollTarget::Node);
            sub_doc.scroll_with_remainder(ScrollRequest { target, ..request })
        });
        if let Some((has_changed, remainder)) = scrolled {
            let target = ScrollTarget::Node(node_id);
            return Some(self.scroll_next_in_chain(target, remainder, request, has_changed));
        }

        // Single-line inputs scroll their text horizontally, multi-line inputs vertically.
        node.element_data()?.text_input_data()?;
        let content_box_width = node.final_layout().content_box_width();
        let content_box_height = node.final_layout().content_box_height();
        let input = node
            .element_data_mut()
            .and_then(|el| el.text_input_data_mut())
            .unwrap();

        // `TextInputData::scroll_by` takes (and returns the unconsumed part of) a delta in
        // the opposite direction to a scroll offset.
        let mut remainder = delta;
        if input.is_multiline {
            remainder.y =
                -(input.scroll_by(-delta.y as f32, content_box_width, content_box_height) as f64);
        } else {
            remainder.x =
                -(input.scroll_by(-delta.x as f32, content_box_width, content_box_height) as f64);
        }

        let has_changed = remainder != delta;

        // Text inputs scroll their own content, so they need no scroll container check.
        let contains = self.nodes[node_id].contains_overscroll();
        if contains.x {
            remainder.x = 0.0;
        }
        if contains.y {
            remainder.y = 0.0;
        }

        let target = ScrollTarget::Node(node_id);
        Some(self.scroll_next_in_chain(target, remainder, request, has_changed))
    }

    /// Whether `overscroll-behavior` stops scroll chaining out of `target` on the x and y axes.
    /// The property applies to scroll containers only.
    fn contains_scroll(&self, target: ScrollTarget) -> Point<bool> {
        let ScrollTarget::Node(node_id) = target else {
            // That of the root element applies to the viewport, if the user can scroll it
            let hidden = self.viewport_is_hidden();
            let contains = (self.try_root_element()).map(Node::contains_overscroll);
            return contains.map_or(Point { x: false, y: false }, |contains| Point {
                x: contains.x && !hidden.x,
                y: contains.y && !hidden.y,
            });
        };
        self.nodes
            .get(node_id)
            .filter(|node| node.is_scroll_container())
            .map_or(Point { x: false, y: false }, Node::contains_overscroll)
    }

    /// The scroller which unconsumed scroll is transferred to: the node's parent, or the
    /// viewport once the chain runs out of nodes.
    fn next_scroller_in_chain(&self, target: ScrollTarget) -> Option<ScrollTarget> {
        match target {
            ScrollTarget::Viewport => None,
            ScrollTarget::Node(node_id) => Some(
                self.nodes
                    .get(node_id)
                    .and_then(|node| node.parent)
                    .map_or(ScrollTarget::Viewport, ScrollTarget::Node),
            ),
        }
    }

    /// Resolve a scroll target to the scroller which actually moves: the root element scrolls
    /// the viewport, per the CSS overflow propagation rules.
    pub(crate) fn canonical_scroll_target(&self, target: ScrollTarget) -> ScrollTarget {
        match target {
            ScrollTarget::Node(node_id)
                if self.try_root_element().is_some_and(|el| el.id == node_id) =>
            {
                ScrollTarget::Viewport
            }
            target => target,
        }
    }

    /// Write a scroll target's offset (which must already be clamped to its scrollable
    /// range), dispatching a `scroll` event and returning whether the offset changed.
    fn write_scroll_offset(
        &mut self,
        target: ScrollTarget,
        offset: Point<f64>,
        timestamp: Timestamp,
    ) -> bool {
        match self.canonical_scroll_target(target) {
            ScrollTarget::Viewport => {
                let initial = self.viewport_scroll();
                self.set_viewport_scroll(offset);
                if offset == initial {
                    return false;
                }

                self.queue_scroll_event(ScrollTarget::Viewport, timestamp);

                self.shell_provider.request_redraw();
                true
            }
            ScrollTarget::Node(node_id) => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return false;
                };

                let initial = *node.scroll_offset();
                *node.scroll_offset_mut() = offset;
                if offset == initial {
                    return false;
                }

                self.nodes.bump_geometry_generation();
                self.refresh_sticky_offsets(Some(node_id));
                self.queue_scroll_event(ScrollTarget::Node(node_id), timestamp);

                self.show_scrollbars(node_id);
                self.shell_provider.request_redraw();
                true
            }
        }
    }

    fn queue_scroll_event(&mut self, target: ScrollTarget, timestamp: Timestamp) {
        match target {
            ScrollTarget::Viewport => {
                if let Some(root_id) = self.try_root_element().map(|root| root.id)
                    && let Some(event) = self.viewport_scroll_event_data()
                {
                    self.queue_ua_event(root_id, DomEventData::Scroll(event), timestamp);
                }
            }
            ScrollTarget::Node(node_id) => {
                let event = self.nodes[node_id].scroll_event_data();
                self.queue_ua_event(node_id, DomEventData::Scroll(event), timestamp);
            }
        }
    }

    /// The data of a `scroll` or `scrollend` event for the viewport
    pub(crate) fn viewport_scroll_event_data(&self) -> Option<BlitzScrollEvent> {
        let root = self.try_root_element()?;
        let offset = self.viewport_scroll();
        let layout = *root.final_layout();
        let scale = self.viewport.scale() as f64;
        Some(BlitzScrollEvent {
            scroll_top: offset.y,
            scroll_left: offset.x,
            scroll_width: layout.size.width.max(root.scroll_width()) as i32,
            scroll_height: layout.size.height.max(root.scroll_height()) as i32,
            client_width: (self.viewport.window_size.0 as f64 / scale) as i32,
            client_height: (self.viewport.window_size.1 as f64 / scale) as i32,
        })
    }

    /// Whether a user scroll gesture may still move scrollers: a touch pan or scrollbar
    /// drag is under way, or a wheel gesture has not ended (including one waiting out its
    /// end delay).
    fn scroll_gesture_in_progress(&self) -> bool {
        matches!(
            self.drag_mode,
            DragMode::Panning(_) | DragMode::ScrollbarDrag(_)
        ) || !matches!(self.wheel_gesture, WheelGesture::Idle)
    }

    /// When the document next needs a frame resolved, if no further input arrives first.
    /// Currently this is when a wheel gesture with no end event is taken to have ended. The
    /// embedder should schedule a frame for then, checking this after handling input and
    /// after each resolve.
    pub fn needs_wakeup_at(&self) -> Option<Timestamp> {
        self.wheel_gesture.ends_at()
    }

    /// Record that a scroller moved, so that it gets a `scrollend` event once it settles
    fn track_scroll(&mut self, target: ScrollTarget) {
        let target = self.canonical_scroll_target(target);
        if !self.active_scroll_nodes.contains(&target) {
            self.active_scroll_nodes.push(target);
        }
    }

    /// Queue a `scrollend` event for each scroller which moved and which no scroll
    /// animation is still moving.
    pub(crate) fn queue_scrollend_events(&mut self) {
        if self.active_scroll_nodes.is_empty() || self.scroll_gesture_in_progress() {
            return;
        }
        let animating = match &self.scroll_animation {
            ScrollAnimationState::Fling(_) => return,
            ScrollAnimationState::ScrollTo(state) => {
                Some(self.canonical_scroll_target(state.target))
            }
            ScrollAnimationState::None => None,
        };
        // Taken and put back to reuse the allocation
        let mut active = std::mem::take(&mut self.active_scroll_nodes);
        active.retain(|&target| {
            if Some(target) == animating {
                return true;
            }
            self.queue_scrollend_event(target);
            false
        });
        self.active_scroll_nodes = active;
    }

    fn queue_scrollend_event(&mut self, target: ScrollTarget) {
        // Scrollers removed since they moved are pruned here, rather than on removal
        let event_target = match target {
            ScrollTarget::Viewport => self.root_node().id,
            ScrollTarget::Node(node_id) => match self.nodes.get(node_id) {
                Some(node) if node.is_element() && node.flags.is_in_document() => node_id,
                _ => return,
            },
        };
        let data = match target {
            ScrollTarget::Viewport => match self.viewport_scroll_event_data() {
                Some(data) => data,
                None => return,
            },
            ScrollTarget::Node(node_id) => self.nodes[node_id].scroll_event_data(),
        };
        let mut event = DomEvent::new(
            event_target,
            DomEventData::ScrollEnd(data),
            EventDispatchSource::UserAgent,
            self.frame_time(),
        );
        // A viewport `scrollend` targets the document and bubbles to the window
        event.bubbles = target == ScrollTarget::Viewport;
        self.queue_event(event);
    }

    pub fn scroll_node_by(&mut self, node_id: NodeId, x: f64, y: f64) {
        self.scroll_node_by_has_changed(node_id, x, y);
    }

    /// Scroll a node by given x and y
    /// Will bubble scrolling up to parent node once it can no longer scroll further
    /// If we're already at the root node, bubbles scrolling up to the viewport
    pub fn scroll_node_by_has_changed(&mut self, node_id: NodeId, x: f64, y: f64) -> bool {
        self.scroll(ScrollRequest {
            target: ScrollTarget::Node(node_id),
            // A user-facing scroll delta moves the content, i.e. the opposite direction
            // to the scroll offset.
            amount: ScrollAmount::By(Point { x: -x, y: -y }),
            overflow: ScrollOverflow::Chain,
            source: ScrollSource::User,
            behavior: ScrollBehavior::Instant,
            interrupt_animation: false,
            timestamp: self.frame_time(),
        })
    }

    pub fn scroll_viewport_by(&mut self, x: f64, y: f64) {
        self.scroll_viewport_by_has_changed(x, y);
    }

    /// Scroll the viewport by the given values
    pub fn scroll_viewport_by_has_changed(&mut self, x: f64, y: f64) -> bool {
        self.scroll(ScrollRequest {
            target: ScrollTarget::Viewport,
            amount: ScrollAmount::By(Point { x: -x, y: -y }),
            overflow: ScrollOverflow::Clamp,
            source: ScrollSource::User,
            behavior: ScrollBehavior::Instant,
            interrupt_animation: false,
            timestamp: self.frame_time(),
        })
    }

    /// Scroll by a user-facing delta, chaining unconsumed scroll to ancestors.
    /// `timestamp` is the time of the input event (or frame) driving the scroll.
    ///
    /// What is left goes to `unconsumed_scroll`, for the document around this one.
    pub(crate) fn scroll_chain_by(
        &mut self,
        anchor_node_id: Option<NodeId>,
        scroll_x: f64,
        scroll_y: f64,
        timestamp: Timestamp,
    ) -> bool {
        let (has_changed, remainder) = self.scroll_with_remainder(ScrollRequest {
            target: anchor_node_id.map_or(ScrollTarget::Viewport, ScrollTarget::Node),
            amount: ScrollAmount::By(Point {
                x: -scroll_x,
                y: -scroll_y,
            }),
            overflow: ScrollOverflow::Chain,
            source: ScrollSource::User,
            behavior: ScrollBehavior::Instant,
            // A user-initiated scroll aborts any smooth scroll in progress, so that the
            // two do not fight over the scroll offset for the rest of the animation.
            interrupt_animation: true,
            timestamp,
        });
        self.unconsumed_scroll = remainder;
        has_changed
    }

    /// Duration of an animated scroll.
    const SMOOTH_SCROLL_DURATION: Duration = Duration::from_millis(300);

    /// Returns the current, minimum and maximum scroll offsets for the given
    /// scroll target. `include_hidden` controls whether
    /// `overflow: hidden` axes count as scrollable (they do for programmatic scrolls,
    /// which apply to any scrolling box, but not for user scrolls).
    pub(crate) fn scroll_state(
        &self,
        target: ScrollTarget,
        include_hidden: bool,
    ) -> (Point<f64>, Point<f64>, Point<f64>) {
        match self.canonical_scroll_target(target) {
            ScrollTarget::Viewport => {
                // The viewport scrolls the root element's scrollable overflow, which includes
                // both the root element itself and any content which overflows it (e.g. when
                // the root element has a fixed height but its content is taller). A document
                // without a root element has no scrollable content.
                let (content_width, content_height) = match self.try_root_element() {
                    Some(root) => {
                        let layout = root.final_layout();
                        (
                            layout.size.width.max(root.scroll_width()) as f64,
                            layout.size.height.max(root.scroll_height()) as f64,
                        )
                    }
                    None => (0.0, 0.0),
                };
                let scale = self.viewport.scale() as f64;
                let window_width = self.viewport.window_size.0 as f64 / scale;
                let window_height = self.viewport.window_size.1 as f64 / scale;
                let mut max = Point {
                    x: (content_width - window_width).max(0.0),
                    y: (content_height - window_height).max(0.0),
                };
                let (current, mut min) = (self.viewport_scroll(), Point::ZERO);
                if let Some(root) = self.try_root_element() {
                    // The far edge of the page is on the left or at the top then
                    let reversed = root.overflow_is_reversed();
                    let layout = root.final_layout();
                    let overflow = layout.scrollable_overflow_rect;
                    if reversed.x {
                        let left = (layout.border.left + overflow.left()).min(0.0);
                        (min.x, max.x) = ((layout.location.x + left).min(0.0) as f64, 0.0);
                    }
                    if reversed.y {
                        let top = (layout.border.top + overflow.top()).min(0.0);
                        (min.y, max.y) = ((layout.location.y + top).min(0.0) as f64, 0.0);
                    }
                }
                if !include_hidden {
                    let hidden = self.viewport_is_hidden();
                    if hidden.x {
                        (min.x, max.x) = (current.x, current.x);
                    }
                    if hidden.y {
                        (min.y, max.y) = (current.y, current.y);
                    }
                }
                (current, min, max)
            }
            ScrollTarget::Node(node_id) => {
                let Some(node) = self.nodes.get(node_id) else {
                    return (Point::ZERO, Point::ZERO, Point::ZERO);
                };

                let (min, max) = node_scroll_range(node, include_hidden);
                (*node.scroll_offset(), min, max)
            }
        }
    }

    /// Start a smooth (animated) scroll towards the given absolute scroll offset. The
    /// animation is advanced each frame in [`BaseDocument::resolve_scroll_animation`].
    fn start_scroll_animation(&mut self, target: ScrollTarget, end: Point<f64>) {
        let start = self.scroll_state(target, true).0;

        self.scroll_animation = ScrollAnimationState::ScrollTo(ScrollToState {
            target,
            start,
            end,
            start_time: None,
            duration: Self::SMOOTH_SCROLL_DURATION,
        });

        // Ensure the frame loop runs so the animation is driven to completion.
        self.shell_provider.request_redraw();
    }

    fn should_scroll_smoothly(&self, target: ScrollTarget, behavior: ScrollBehavior) -> bool {
        match behavior {
            ScrollBehavior::Auto => {
                let styled_node = match target {
                    ScrollTarget::Node(node_id) => self.nodes.get(node_id),
                    ScrollTarget::Viewport => self.try_root_element(),
                };
                styled_node.is_some_and(|node| {
                    node.primary_styles().is_some_and(|style| {
                        style.clone_scroll_behavior()
                            == style::computed_values::scroll_behavior::T::Smooth
                    })
                })
            }
            ScrollBehavior::Instant => false,
            ScrollBehavior::Smooth => true,
        }
    }

    /// Scroll an element to the given absolute scroll offset in CSS pixels.
    ///
    /// Unlike a user-initiated scroll, a programmatic scroll targets exactly one scroller:
    /// scroll the element cannot consume is discarded rather than transferred to an ancestor.
    pub fn scroll_to(&mut self, node_id: NodeId, x: f64, y: f64, behavior: ScrollBehavior) {
        self.scroll_programmatically(node_id, ScrollAmount::To(Point { x, y }), behavior);
    }

    /// Scroll an element by the given relative offset in CSS pixels.
    pub fn scroll_by(&mut self, node_id: NodeId, x: f64, y: f64, behavior: ScrollBehavior) {
        self.scroll_programmatically(node_id, ScrollAmount::By(Point { x, y }), behavior);
    }

    fn scroll_programmatically(
        &mut self,
        node_id: NodeId,
        amount: ScrollAmount,
        behavior: ScrollBehavior,
    ) {
        if self.nodes.get(node_id).is_none() {
            return;
        }

        self.scroll(ScrollRequest {
            target: ScrollTarget::Node(node_id),
            amount,
            overflow: ScrollOverflow::Clamp,
            source: ScrollSource::Programmatic,
            behavior,
            interrupt_animation: true,
            timestamp: self.frame_time(),
        });
    }

    fn aligned_scroll_offset(
        current: f64,
        viewport_size: f64,
        target_start: f64,
        target_size: f64,
        position: ScrollLogicalPosition,
    ) -> f64 {
        let target_end = target_start + target_size;
        match position {
            ScrollLogicalPosition::Start => target_start,
            ScrollLogicalPosition::Center => target_start - (viewport_size - target_size) / 2.0,
            ScrollLogicalPosition::End => target_end - viewport_size,
            ScrollLogicalPosition::Nearest => {
                let viewport_end = current + viewport_size;
                if (target_start >= current && target_end <= viewport_end)
                    || (target_start <= current && target_end >= viewport_end)
                {
                    current
                } else {
                    let start_offset = target_start;
                    let end_offset = target_end - viewport_size;
                    if (start_offset - current).abs() < (end_offset - current).abs() {
                        start_offset
                    } else {
                        end_offset
                    }
                }
            }
        }
    }

    /// The boxes that scroll `node_id`, from the inside out. They are found by containing block, so the
    /// scrollers that an out-of-flow box escapes from are left out, and the viewport for a fixed box.
    fn scrollers_around(&self, node_id: NodeId) -> Vec<ScrollTarget> {
        let mut scrollers = Vec::new();
        let mut current = node_id;
        loop {
            if self.nodes[current].is_fixed_to_viewport() {
                return scrollers;
            }
            let Some(ancestor) = self.layout_ancestor(current) else {
                break;
            };
            if self.nodes[ancestor].is_scroll_container() {
                scrollers.push(ScrollTarget::Node(ancestor));
            }
            current = ancestor;
        }
        scrollers.push(ScrollTarget::Viewport);
        scrollers
    }

    /// The offset of `scroller` that aligns `target` in its scrollport
    fn scroll_into_view_offset(
        &self,
        target: NodeId,
        scroller: ScrollTarget,
        vertical: ScrollLogicalPosition,
        horizontal: ScrollLogicalPosition,
    ) -> Option<Point<f64>> {
        let rect = self.get_client_bounding_rect(target)?;
        let mut rect = kurbo::Rect::from_origin_size((rect.x, rect.y), (rect.width, rect.height));
        let (current, min, max) = self.scroll_state(scroller, true);
        let port = match scroller {
            ScrollTarget::Viewport => {
                let scale = self.viewport.scale() as f64;
                let (width, height) = self.viewport.window_size;
                rect = rect + kurbo::Vec2::new(current.x, current.y);
                kurbo::Size::new(width as f64 / scale, height as f64 / scale)
            }
            ScrollTarget::Node(id) => {
                let node = &self.nodes[id];
                // Only the rects of sticky boxes and of what is in them include transforms
                if self.in_sticky_subtree(&self.nodes[target]) {
                    rect = (self.client_transform(node).inverse()).transform_rect_bbox(rect);
                }
                let (origin, layout) = self.physical_unrounded_geometry(id);
                let (page, inset) = (self.client_scroll_offset(node), node.scrollport_inset());
                rect = rect
                    + kurbo::Vec2::new(
                        page.x - (origin.x + inset.left) as f64,
                        page.y - (origin.y + inset.top) as f64,
                    );
                let size = layout.size - inset.sum_axes() - layout.scrollbar_size;
                kurbo::Size::new(size.width as f64, size.height as f64)
            }
        };
        let align = Self::aligned_scroll_offset;
        let x = align(current.x, port.width, rect.x0, rect.width(), horizontal);
        let y = align(current.y, port.height, rect.y0, rect.height(), vertical);
        rect.is_finite().then(|| Point {
            x: x.clamp(min.x, max.x),
            y: y.clamp(min.y, max.y),
        })
    }

    /// Scroll every scroller around the given element, so that it has the requested alignment in the
    /// block and in the inline axis of its own writing mode, as browsers do.
    pub fn scroll_into_view(
        &mut self,
        node_id: NodeId,
        behavior: ScrollBehavior,
        block: ScrollLogicalPosition,
        inline: ScrollLogicalPosition,
    ) {
        let Some(node) = self.nodes.get(node_id).filter(|node| node.has_boxes()) else {
            return;
        };
        let wm = node
            .primary_styles()
            .map_or(WritingMode::empty(), |style| style.writing_mode);
        let block = block.flipped_if(wm.block_left_is_end());
        let inline = inline.flipped_if(wm.direction().is_rtl());
        let (vertical, horizontal) = match wm.swaps_axes() {
            true => (inline, block),
            false => (block, inline),
        };

        // Each scroller moves the target in those around it, so go there and back to find out where all
        // of them end.
        let mut moves = Vec::new();
        for scroller in self.scrollers_around(node_id) {
            let (current, ..) = self.scroll_state(scroller, true);
            let end = self.scroll_into_view_offset(node_id, scroller, vertical, horizontal);
            if let Some(end) = end.filter(|end| *end != current) {
                self.place_scroller(scroller, end);
                moves.push((scroller, current, end));
            }
        }
        for &(scroller, start, _) in &moves {
            self.place_scroller(scroller, start);
        }

        if matches!(self.scroll_animation, ScrollAnimationState::ScrollTo(_)) {
            self.scroll_animation = ScrollAnimationState::None;
        }
        // There is one smooth scroll at a time. It goes to the outermost scroller that moves.
        let last = moves.len().saturating_sub(1);
        for (index, (target, _, end)) in moves.into_iter().enumerate() {
            self.scroll(ScrollRequest {
                target,
                amount: ScrollAmount::To(end),
                overflow: ScrollOverflow::Clamp,
                source: ScrollSource::Programmatic,
                behavior: match index == last {
                    true => behavior,
                    false => ScrollBehavior::Instant,
                },
                interrupt_animation: false,
                timestamp: self.frame_time(),
            });
        }
    }

    /// Put a scroller at an offset without any event, to look at the geometry. Sticky boxes in a node
    /// keep their shift, as in Chrome.
    fn place_scroller(&mut self, scroller: ScrollTarget, offset: Point<f64>) {
        match scroller {
            ScrollTarget::Viewport => self.set_viewport_scroll(offset),
            ScrollTarget::Node(id) => {
                *self.nodes[id].scroll_offset_mut() = offset;
                self.nodes.bump_geometry_generation();
            }
        }
    }

    /// Resolve a URL fragment (the `#...` part of a URL) to a scroll target.
    ///
    /// Returns `None` if the fragment matches no element and is not a top-of-document
    /// fragment. Otherwise returns `Some(target)`, where `target` is `Some(node_id)` for
    /// the element to scroll to, or `None` to scroll to the top of the document (matching
    /// browser behaviour for empty and `top` fragments).
    fn resolve_fragment_scroll_target(&self, fragment: &str) -> Option<Option<NodeId>> {
        if fragment.is_empty() {
            return Some(None);
        }

        // HTML looks up the literal fragment before trying its UTF-8 decoded form.
        // Avoid a second named-anchor search when decoding did not change it.
        if let Some(node_id) = self.get_fragment_target(fragment) {
            return Some(Some(node_id));
        }

        let decoded = percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
        if decoded != fragment
            && let Some(node_id) = self.get_fragment_target(&decoded)
        {
            return Some(Some(node_id));
        }

        decoded.eq_ignore_ascii_case("top").then_some(None)
    }

    fn scroll_to_fragment_with_behavior(
        &mut self,
        fragment: &str,
        behavior: ScrollBehavior,
    ) -> bool {
        match self.resolve_fragment_scroll_target(fragment) {
            Some(Some(node_id)) => {
                self.scroll_into_view(
                    node_id,
                    behavior,
                    ScrollLogicalPosition::Start,
                    ScrollLogicalPosition::Nearest,
                );
                true
            }
            Some(None) => {
                let root_id = self.root_element().id;
                self.scroll_to(root_id, 0.0, 0.0, behavior);
                true
            }
            None => false,
        }
    }

    /// Scroll to the element targeted by the given URL fragment (the `#...` part of a URL).
    ///
    /// An empty fragment (or a `top` fragment that matches no element) scrolls to the top
    /// of the document, matching browser behaviour. Returns `true` if a scroll target was
    /// found.
    pub fn scroll_to_fragment(&mut self, fragment: &str) -> bool {
        self.scroll_to_fragment_with_behavior(fragment, ScrollBehavior::Auto)
    }

    /// Like [`BaseDocument::scroll_to_fragment`], but animates the viewport towards the
    /// target instead of jumping instantly. Returns `true` if a scroll target was found.
    pub fn scroll_to_fragment_smooth(&mut self, fragment: &str) -> bool {
        self.scroll_to_fragment_with_behavior(fragment, ScrollBehavior::Smooth)
    }

    /// Advance the scroll animation in progress (if any) to the current frame time.
    pub fn resolve_scroll_animation(&mut self) {
        let now = self.frame_time();
        match &mut self.scroll_animation {
            ScrollAnimationState::Fling(fling_state) => {
                let time_diff_ms = (now - fling_state.last_seen_time).as_secs_f64() * 1000.0;
                if time_diff_ms == 0.0 {
                    return;
                }

                // 0.95 @ 60fps normalized to actual frame times
                let deceleration = 0.95f64.powf(time_diff_ms / 16.66666);

                fling_state.x_velocity *= deceleration;
                fling_state.y_velocity *= deceleration;
                fling_state.last_seen_time = now;
                let fling_state = fling_state.clone();

                let dx = fling_state.x_velocity * time_diff_ms;
                let dy = fling_state.y_velocity * time_diff_ms;

                self.scroll_chain_by(Some(fling_state.target), dx, dy, now);
                if fling_state.x_velocity.abs() < 0.1 && fling_state.y_velocity.abs() < 0.1 {
                    self.scroll_animation = ScrollAnimationState::None;
                }
            }
            ScrollAnimationState::ScrollTo(scroll_to) => {
                scroll_to.start_time.get_or_insert(now);
                let scroll_to = scroll_to.clone();
                // Normalised progress through the animation, clamped to [0, 1].
                let progress = scroll_to.progress(now);
                let eased = ease_in_out_cubic(progress);

                // Interpolate the target offset and move to it.
                let target = Point {
                    x: scroll_to.start.x + (scroll_to.end.x - scroll_to.start.x) * eased,
                    y: scroll_to.start.y + (scroll_to.end.y - scroll_to.start.y) * eased,
                };
                if self.write_scroll_offset(scroll_to.target, target, now) {
                    self.track_scroll(scroll_to.target);
                }

                if progress >= 1.0 {
                    self.scroll_animation = ScrollAnimationState::None;
                }
            }
            ScrollAnimationState::None => {
                // Do nothing
            }
        }
    }
}
