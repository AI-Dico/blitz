use blitz_traits::node_id::NodeId;
use markup5ever::local_name;
use parley::FontFamily;
use parley_web::{CaseTransform, InlineBuilder};
use style::computed_values::list_style_type::T as ListStyleType;
use style::values::specified::Display;
use style::{
    computed_values::list_style_position::T as ListStylePosition, counter_style::CounterStyle,
};
use stylo_taffy::CopyStyleGetters;

use super::damage::{ALL_DAMAGE, CONSTRUCT_BOX, CONSTRUCT_FC};
use crate::{
    BaseDocument, Node,
    node::{ListItemLayout, ListItemLayoutPosition, Marker},
    text::parley::stylo_to_parley,
};

pub(super) const BULLET_FONT_FAMILY: &str = "Bullet, monospace, sans-serif";

/// The `list-item` counter of a list: the next number and what is between two
struct ListCounter {
    next: i32,
    step: i32,
}

impl BaseDocument {
    /// Number the list items and make their markers. A list goes through all boxes in it, so its items
    /// can be in boxes that have no change. Returns whether damage has to be propagated again.
    pub(crate) fn number_list_items(&mut self, root_id: NodeId) -> bool {
        self.has_list_items = false;
        self.number_list_items_in(root_id, None)
    }

    /// Without a list around them, the items with the same parent are numbered together.
    fn number_list_items_in(&mut self, id: NodeId, mut list: Option<&mut ListCounter>) -> bool {
        let mut own = ListCounter { next: 1, step: 1 };
        let mut has_damage = false;
        let children = std::mem::take(&mut self.nodes[id].children);
        for &child in &children {
            let Some(display) = self.nodes[child].display_style() else {
                continue;
            };
            let Some(element) = self.nodes[child].element_data() else {
                continue;
            };
            if is_numbered(&self.nodes[child], display) {
                self.has_list_items = true;
                let list = list.as_deref_mut().unwrap_or(&mut own);
                let is_li = element.name.local == local_name!("li");
                let value = is_li.then(|| element.attr_parsed(local_name!("value")));
                let number = value.flatten().unwrap_or(list.next);
                list.next = number.saturating_add(list.step);
                has_damage |= self.set_list_marker(child, number);
            } else if element.list_item_data.is_some() {
                self.nodes[child].element_data_mut().unwrap().list_item_data = None;
            }
            has_damage |= match self.list_counter(child, display) {
                _ if display.is_none() => false,
                Some(mut list) => self.number_list_items_in(child, Some(&mut list)),
                None => self.number_list_items_in(child, list.as_deref_mut()),
            };
        }
        self.nodes[id].children = children;
        has_damage
    }

    /// The counter that an element starts for the items in it
    fn list_counter(&self, id: NodeId, display: Display) -> Option<ListCounter> {
        let element = self.nodes[id].element_data()?;
        let is_ol = element.name.local == local_name!("ol");
        let is_list =
            is_ol || matches!(element.name.local, local_name!("ul") | local_name!("menu"));
        if !is_list || display.is_contents() {
            return None;
        }
        let step = if is_ol && element.has_attr(local_name!("reversed")) {
            -1
        } else {
            1
        };
        let start = is_ol.then(|| element.attr_parsed(local_name!("start")));
        let next = start.flatten().unwrap_or_else(|| match step {
            1 => 1,
            _ => self.count_list_items(id),
        });
        Some(ListCounter { next, step })
    }

    /// How many items there are in a list, without those of the lists in it
    fn count_list_items(&self, id: NodeId) -> i32 {
        let count = |&child: &NodeId| {
            let node = &self.nodes[child];
            let Some(display) = node.display_style().filter(|display| !display.is_none()) else {
                return 0;
            };
            let is_list = node.element_data().is_some_and(|element| {
                let name = &element.name.local;
                matches!(
                    *name,
                    local_name!("ol") | local_name!("ul") | local_name!("menu")
                )
            });
            let in_it = if is_list && !display.is_contents() {
                0
            } else {
                self.count_list_items(child)
            };
            in_it + i32::from(is_numbered(node, display))
        };
        self.nodes[id].children.iter().map(count).sum()
    }

    /// Returns whether the item needs a new box for the marker.
    fn set_list_marker(&mut self, id: NodeId, number: i32) -> bool {
        let node = &self.nodes[id];
        let is_built = node
            .damage()
            .is_some_and(|damage| damage.intersects(CONSTRUCT_BOX | CONSTRUCT_FC));
        let old = node.element_data().unwrap().list_item_data.as_deref();
        let styles = node.primary_styles().unwrap();
        let marker = marker_for_style(styles.get_list_style_type(), number);
        drop(styles);
        if !is_built && old.map(|old| &old.marker) == marker.as_ref() {
            return false;
        }
        let is_inside =
            |layout: &ListItemLayout| matches!(layout.position, ListItemLayoutPosition::Inside);
        let was_inside = old.is_some_and(is_inside);
        let layout = marker.map(|marker| list_item_layout(self, id, marker));
        // A marker outside of the box has no effect on its layout
        let is_new_text = was_inside || layout.as_ref().is_some_and(is_inside);
        let node = &mut self.nodes[id];
        node.element_data_mut().unwrap().list_item_data = layout.map(Box::new);
        if is_built || !is_new_text {
            return false;
        }
        node.insert_damage(ALL_DAMAGE);
        true
    }
}

fn is_numbered(node: &Node, display: Display) -> bool {
    display.is_list_item() && !node.is_fieldset()
}

fn list_item_layout(doc: &mut BaseDocument, child_id: NodeId, marker: Marker) -> ListItemLayout {
    let node = &doc.nodes[child_id];
    let styles = node.primary_styles().unwrap();
    let list_style_type = styles.get_list_style_type();
    let list_style_position = styles.clone_list_style_position();

    let position = match list_style_position {
        ListStylePosition::Inside => ListItemLayoutPosition::Inside,
        ListStylePosition::Outside => {
            let mut parley_style = stylo_to_parley::style(child_id, &styles);
            // The UA stylesheet gives `::marker` `white-space: pre` (CSS Lists 3
            // §3.1). Without it the builder collapses the trailing space of
            // "1. " away and an outside marker ends flush against the item text.
            parley_style.white_space_collapse = parley::WhiteSpaceCollapse::Preserve;

            if let Some(font_family) = font_for_bullet_style(list_style_type) {
                parley_style.font_family = font_family;
            }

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
                Marker::Char(char) => {
                    let mut buf = [0u8; 4];
                    builder.push_generated_text(marker_id, char.encode_utf8(&mut buf));
                }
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
    }
}

// Determine the marker to render for a given list style type
fn marker_for_style(list_style_type: &ListStyleType, number: i32) -> Option<Marker> {
    let decimal = || Marker::String(format!("{number}. "));
    // From 0, if the style has a marker for the number
    let index = usize::try_from(number).ok().and_then(|n| n.checked_sub(1));
    Some(match &list_style_type.0 {
        CounterStyle::None => return None,
        CounterStyle::Name(name) => match &*name.0 {
            "lower-alpha" | "upper-alpha" => {
                let Some(index) = index else {
                    return Some(decimal());
                };
                let mut marker = String::new();
                build_alpha_marker(index, &mut marker);
                if &*name.0 == "upper-alpha" {
                    marker.make_ascii_uppercase();
                }
                Marker::String(format!("{marker}. "))
            }
            "decimal" => decimal(),
            "cjk-decimal" => match usize::try_from(number) {
                Ok(number) => Marker::String(cjk_decimal_marker(number)),
                Err(_) => decimal(),
            },
            "disc" => Marker::Char('•'),
            "circle" => Marker::Char('◦'),
            "square" => Marker::Char('▪'),
            "disclosure-open" => Marker::Char('▾'),
            "disclosure-closed" => Marker::Char('▸'),
            _ => Marker::Char('□'),
        },
        CounterStyle::String(atom_string) => Marker::String(atom_string.as_ref().to_string()),
        CounterStyle::Symbols { symbols, .. } => {
            // Use symbols from counter-style definition
            let syms = &symbols.0;
            let len = syms.len();
            if len == 0 {
                Marker::Char('•')
            } else {
                // Cycle through symbols based on index: 1st, 2nd, 1st, 2nd, etc.
                let index = i64::from(number) - 1;
                let idx = index.rem_euclid(len as i64) as usize;
                // Symbol is String or Ident variant, extract the string value
                let sym = &syms[idx];
                let marker_str = match sym {
                    style::counter_style::Symbol::String(s) => s.to_string(),
                    style::counter_style::Symbol::Ident(id) => id.0.to_string(),
                };
                Marker::String(marker_str)
            }
        }
    })
}

fn cjk_decimal_marker(ordinal: usize) -> String {
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];

    let exponent = ordinal.checked_ilog10().unwrap_or(0);
    // The digits and suffix each occupy three UTF-8 bytes.
    let mut marker = String::with_capacity(3 * (exponent as usize + 2));
    let mut divisor = 10usize.pow(exponent);
    while divisor != 0 {
        marker.push(DIGITS[(ordinal / divisor) % 10]);
        divisor /= 10;
    }
    marker.push('、');
    marker
}

// Override the font to our specific bullet font when rendering bullets
fn font_for_bullet_style(list_style_type: &ListStyleType) -> Option<FontFamily<'static>> {
    if list_style_type.0.is_bullet() {
        return Some(BULLET_FONT_FAMILY.into());
    }

    None
}

const ALPHABET: [char; 26] = [
    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's',
    't', 'u', 'v', 'w', 'x', 'y', 'z',
];

// Construct alphanumeric marker from index, appending characters when index exceeds powers of 26
fn build_alpha_marker(index: usize, str: &mut String) {
    let rem = index % 26;
    let sym = ALPHABET[rem];
    str.insert(0, sym);
    let rest = (index - rem) as i64 / 26 - 1;
    if rest >= 0 {
        build_alpha_marker(rest as usize, str);
    }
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
