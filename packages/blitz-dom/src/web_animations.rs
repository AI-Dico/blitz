//! Script effects sampled on the document timeline, above CSS animations.

use crate::stylo::BlitzNode;
use crate::{BaseDocument, NodeId};
use cssparser::Parser;
use style::animation::AnimationSetKey;
use style::context::{CascadeInputs, SharedStyleContext, StyleContext, ThreadLocalStyleContext};
use style::dom::TNode;
use style::parser::Parse;
use style::properties::animated_properties::{AnimationValue as Value, AnimationValueMap};
use style::properties::{
    CascadeReparenting, ComputedValues, Importance, PropertyDeclarationBlock as Block, PropertyId,
    SourcePropertyDeclaration, parse_one_declaration_into,
};
use style::rule_tree::{CascadeLevel, CascadeOrigin};
use style::servo_arc::Arc;
use style::shared_lock::Locked;
use style::style_resolver::{PseudoElementResolution, StyleResolverForElement};
use style::stylesheets::{CssRuleType, Origin, layer_rule::LayerOrder};
use style::stylist::RuleInclusion;
use style::traversal::{UndisplayedStyleCache, resolve_style};
use style::values::animated::{Animate, Procedure, compare_property_priority};
use style::values::computed::TimingFunction;
use style::values::generics::easing::BeforeFlag::{Set, Unset};
use style::values::specified;
use style_traits::ParsingMode;

pub struct WebKeyframe {
    offset: f64,
    easing: TimingFunction,
    composite: Option<Procedure>,
    declarations: Block,
}

struct Timing {
    duration: f64,
    backwards: bool,
    forwards: bool,
    easing: TimingFunction,
}

#[derive(Clone, Copy)]
enum State {
    Running { start: f64 },
    Paused { hold: f64 },
    Idle,
}

pub(crate) struct WebAnimation {
    id: u64,
    pub(crate) target: NodeId,
    keyframes: Vec<WebKeyframe>,
    timing: Timing,
    state: State,
}

pub enum AnimationAction {
    Read,
    Pause,
    Seek(f64),
    Cancel,
}

impl BaseDocument {
    fn easing(&self, input: &str) -> Option<TimingFunction> {
        let context = self.stylo_parser_context(CssRuleType::Keyframe);
        Parser::new(input)
            .parse_entirely(|p| specified::TimingFunction::parse(&context, p))
            .ok()
            .map(|v| v.to_computed_value_without_context())
    }

    /// Offsets have already been distributed by the bindings.
    pub fn web_keyframe<'a>(
        &self,
        offset: f64,
        easing: &str,
        composite: &str,
        properties: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Option<WebKeyframe> {
        if !(0.0..=1.0).contains(&offset) {
            return None;
        }
        let context = self.stylo_parser_context(CssRuleType::Keyframe);
        let mut props: Vec<_> = properties
            .into_iter()
            .filter_map(|(name, value)| Some((PropertyId::parse(name, &context).ok()?, value)))
            .collect();
        props.sort_by(|(a, _), (b, _)| compare_property_priority(b, a));
        let mut declarations = Block::default();
        for (id, value) in props {
            let mut source = SourcePropertyDeclaration::default();
            if parse_one_declaration_into(
                &mut source,
                id,
                value,
                Origin::Author,
                self.url.url_data(),
                None,
                ParsingMode::DEFAULT,
                self.quirks_mode(),
                CssRuleType::Keyframe,
            )
            .is_ok()
            {
                declarations.extend(source.drain(), Importance::Normal);
            }
        }
        let composite = match composite {
            "add" => Some(Procedure::Add),
            "accumulate" => Some(Procedure::Accumulate { count: 1 }),
            "auto" | "replace" => None,
            _ => return None,
        };
        Some(WebKeyframe {
            offset,
            easing: self.easing(easing)?,
            composite,
            declarations,
        })
    }

    /// Times exposed to the bindings are in milliseconds.
    pub fn add_web_animation(
        &mut self,
        target: NodeId,
        keyframes: Vec<WebKeyframe>,
        duration: f64,
        fill: &str,
        easing: &str,
    ) -> Option<u64> {
        if !self.nodes.get(target)?.is_element()
            || !duration.is_finite()
            || duration < 0.0
            || !keyframes.is_sorted_by(|a, b| a.offset <= b.offset)
        {
            return None;
        }
        let timing = Timing {
            duration,
            backwards: matches!(fill, "backwards" | "both"),
            forwards: matches!(fill, "forwards" | "both"),
            easing: self.easing(easing)?,
        };
        let id = self.last_web_animation_id.checked_add(1)?;
        self.last_web_animation_id = id;
        let start = self.animation_time() * 1000.0;
        self.web_animations.push(WebAnimation {
            id,
            target,
            keyframes,
            timing,
            state: State::Running { start },
        });
        Some(id)
    }

    pub fn web_animation(
        &mut self,
        id: u64,
        action: AnimationAction,
    ) -> Option<(Option<f64>, &'static str)> {
        use AnimationAction::*;
        let now = self.animation_time();
        let effects = &mut self.web_animations;
        let i = effects.binary_search_by_key(&id, |a| a.id).ok()?;
        let effect = &mut effects[i];
        self.nodes.get(effect.target)?;
        effect.state = match action {
            Read => effect.state,
            Pause => State::Paused {
                hold: effect.time(now).unwrap_or(0.0),
            },
            Seek(t) if !t.is_finite() => return None,
            Seek(t) if matches!(effect.state, State::Running { .. }) => State::Running {
                start: now * 1000.0 - t,
            },
            Seek(hold) => State::Paused { hold },
            Cancel => State::Idle,
        };
        let state = match effect.state {
            State::Running { .. } if effect.running(now) => "running",
            State::Running { .. } => "finished",
            State::Paused { .. } => "paused",
            State::Idle => "idle",
        };
        Some((effect.time(now), state))
    }

    pub fn remove_web_animation(&mut self, id: u64) {
        if let Ok(i) = self.web_animations.binary_search_by_key(&id, |a| a.id) {
            let target = self.web_animations.remove(i).target;
            if !self.web_animations.iter().any(|a| a.target == target)
                && let Some(node) = self.nodes.get_mut(target)
            {
                set_values(node, None);
            }
        }
    }
}

impl WebAnimation {
    fn time(&self, now: f64) -> Option<f64> {
        match self.state {
            State::Running { start } => Some(now * 1000.0 - start),
            State::Paused { hold } => Some(hold),
            State::Idle => None,
        }
    }

    pub(crate) fn running(&self, seconds: f64) -> bool {
        matches!(self.state, State::Running { start } if seconds * 1000.0 - start < self.timing.duration)
    }

    fn progress(&self, now: f64) -> Option<(f64, bool)> {
        let t = self.time(now)?;
        let timing = &self.timing;
        let p = if t < 0.0 {
            timing.backwards.then_some(0.0)?
        } else if t >= timing.duration {
            timing.forwards.then_some(1.0)?
        } else {
            t / timing.duration
        };
        Some((ease(&timing.easing, p, t < 0.0), t < 0.0))
    }

    fn apply(
        &self,
        values: &mut AnimationValueMap,
        base: &ComputedValues,
        p: f64,
        before: bool,
        mut cascade: impl FnMut(Block) -> Arc<ComputedValues>,
    ) {
        let mut tracks: style::FxHashMap<_, Vec<_>> = Default::default();
        for frame in &self.keyframes {
            let mut block = Block::default();
            for decl in frame.declarations.declarations() {
                if decl.is_animatable() {
                    block.push(decl.to_physical(base.writing_mode), Importance::Normal);
                }
            }
            if block.is_empty() {
                continue;
            }
            let ids = block.property_ids().clone();
            let computed = cascade(block);
            for id in ids.iter() {
                if let Some(value) = Value::from_computed_values(id, &computed) {
                    let track = tracks.entry(id.to_owned()).or_default();
                    track.push((frame, value));
                }
            }
        }
        for (id, track) in tracks {
            let base_value = || Value::from_computed_values(id.as_borrowed(), base);
            if let Some(under) = values.get(&id).cloned().or_else(base_value) {
                values.insert(id, sample(&track, &under, p, before));
            }
        }
    }
}

fn ease(function: &TimingFunction, p: f64, before: bool) -> f64 {
    function.calculate_output(p, if before { Set } else { Unset }, 1e-7)
}

fn interpolate(a: &Value, b: &Value, progress: f64) -> Value {
    if let (Value::Display(from), Value::Display(to)) = (a, b)
        && from.is_none() != to.is_none()
        && progress > 0.0
        && progress < 1.0
    {
        return if from.is_none() { b } else { a }.clone();
    }
    a.animate(b, Procedure::Interpolate { progress })
        .unwrap_or_else(|()| if progress < 0.5 { a } else { b }.clone())
}

fn sample(track: &[(&WebKeyframe, Value)], under: &Value, p: f64, before: bool) -> Value {
    // Keep extrapolation on the outer segment, including repeated endpoints.
    let mut i = track.partition_point(|(f, _)| f.offset <= p);
    if i == 0 && track.first().is_some_and(|(f, _)| f.offset == 0.0) {
        i += 1;
    } else if i == track.len() && track.last().is_some_and(|(f, _)| f.offset == 1.0) {
        i -= 1;
    }
    let (left, right) = track.split_at(i);
    let from = left.last();
    let to = right.first();
    let start = from.map_or(0.0, |(f, _)| f.offset);
    let end = to.map_or(1.0, |(f, _)| f.offset);
    let composite = |(frame, v): &(&WebKeyframe, Value)| {
        frame
            .composite
            .and_then(|op| under.animate(v, op).ok())
            .unwrap_or_else(|| v.clone())
    };
    let a = from.map_or_else(|| under.clone(), composite);
    let b = to.map_or_else(|| under.clone(), composite);
    if start == end {
        return if p < start { a } else { b };
    }
    let local = (p - start) / (end - start);
    interpolate(
        &a,
        &b,
        from.map_or(local, |(f, _)| ease(&f.easing, local, before)),
    )
}

pub(crate) fn set_values(node: &mut crate::node::Node, values: Option<AnimationValueMap>) {
    use style::invalidation::element::restyle_hints::RestyleHint as Hint;
    if let Some(data) = node.element_data_mut() {
        data.web_animation_values = values.map(std::sync::Arc::new);
        if node.primary_styles().is_some() {
            node.set_restyle_hint(Hint::RESTYLE_CSS_ANIMATIONS | Hint::RESTYLE_CSS_TRANSITIONS);
        }
    }
}

// CSS updates can replace both rules even when our sampled values haven't changed.
pub(crate) fn rules_match(
    el: BlitzNode,
    style: &ComputedValues,
    shared: &SharedStyleContext,
) -> bool {
    use style::dom::TElement;
    let guard = shared.guards.author;
    let matches = |origin, expected: Option<Arc<Locked<Block>>>| {
        let rule = style
            .rules()
            .self_and_ancestors()
            .find(|n| n.cascade_level().origin() == origin);
        rule.and_then(|n| n.style_source()).map(|s| s.read(guard))
            == expected.as_ref().map(|b| b.read_with(guard))
    };
    matches(CascadeOrigin::Animations, el.animation_rule(shared))
        && matches(CascadeOrigin::Transitions, el.transition_rule(shared))
}

pub(crate) fn compose(
    el: BlitzNode,
    effects: &[&WebAnimation],
    shared: &SharedStyleContext,
) -> Option<AnimationValueMap> {
    let now = shared.current_time_for_animations;
    let active = effects.iter().filter_map(|a| Some((*a, a.progress(now)?)));
    let mut active = active.peekable();
    active.peek()?;
    let mut local = ThreadLocalStyleContext::new();
    local.current_dom_depth = el.depth();
    let mut context = StyleContext {
        shared,
        thread_local: &mut local,
    };
    let mut cache = UndisplayedStyleCache::default();
    let style = el.primary_styles().map(|s| s.clone()).unwrap_or_else(|| {
        resolve_style(&mut context, el, RuleInclusion::All, None, Some(&mut cache))
            .primary()
            .clone()
    });
    let parent = el
        .traversal_parent()
        .and_then(|p| cache.get(&selectors::Element::opaque(&p)));
    let tree = shared.stylist.rule_tree();
    let base_rules = tree.remove_transition_rule_if_applicable(style.rules());
    let mut cascade = |block: Option<&Arc<Locked<Block>>>| {
        let mut inputs = CascadeInputs::new_from_style(&style);
        let mut rules = base_rules.as_ref().unwrap_or(style.rules()).clone();
        tree.replace_single_rule_at_level(
            CascadeLevel::new(CascadeOrigin::Animations),
            LayerOrder::root(),
            block.map(|b| b.borrow_arc()),
            &mut rules,
        );
        inputs.rules = Some(rules);
        // An undisplayed parent has no stored style for the default resolver.
        if let Some(parent) = parent {
            return shared.stylist.cascade_style_and_visited(
                Some(el),
                None,
                &inputs,
                &shared.guards,
                Some(parent),
                Some(parent),
                CascadeReparenting::No,
                &Default::default(),
                None,
                &mut Default::default(),
                &mut context.thread_local.tree_counting_caches,
            );
        }
        StyleResolverForElement::new(
            el,
            &mut context,
            RuleInclusion::All,
            PseudoElementResolution::IfApplicable,
        )
        .cascade_style_and_visited_with_default_parents(inputs)
        .0
    };
    let key = AnimationSetKey::new_for_non_pseudo(el.0.opaque());
    let css = shared
        .animations
        .get_animation_declarations(&key, now, el.guard());
    let base = cascade(css.as_ref());
    let mut values = AnimationValueMap::default();
    for (effect, (p, before)) in active {
        effect.apply(&mut values, &base, p, before, |block| {
            cascade(Some(&Arc::new(el.guard().wrap(block))))
        });
    }
    (!values.is_empty()).then_some(values)
}

#[cfg(test)]
thread_local! {
    pub(crate) static TRAVERSALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;
