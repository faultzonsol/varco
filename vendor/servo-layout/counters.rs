/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: CSS counters, <https://drafts.csswg.org/css-lists-3/>.
//!
//! The numbers of `<ol>` and of `counter()` come from everything before them
//! in the document, while boxes are built piece by piece and in parallel. So
//! before boxes are built the document is gone through in order, and each
//! element keeps the values that its `::marker`, `::before` and `::after`
//! show; one whose values are no longer those has its boxes built again.
//!
//! How a value is written is in [`crate::counter_styles`].

use layout_api::{LayoutDamage, LayoutElement, LayoutNode};
use malloc_size_of_derive::MallocSizeOf;
use rustc_hash::FxHashMap;
use script::layout_dom::{ServoLayoutElement, ServoLayoutNode};
use smallvec::{SmallVec, smallvec};
use style::Atom;
use style::data::ElementStyles;
use style::dom::{NodeInfo, TElement};
use style::properties::ComputedValues;
use style::selector_parser::{PseudoElement, RestyleDamage};
use style::values::generics::counters::{Content, ContentItem};

use crate::context::LayoutContext;
use crate::dom::NodeExt;
use crate::relative_selectors::mark_path_to;

/// The values of a counter from the outermost to the innermost.
type Values = SmallVec<[i32; 2]>;

/// The counters that a pseudo-element shows.
type Shown = Vec<(Atom, Values)>;

/// The counters that the pseudo-elements of an element show.
#[derive(Debug, Default, MallocSizeOf, PartialEq)]
pub(crate) struct ShownCounters {
    #[ignore_malloc_size_of = "small"]
    marker: Shown,
    #[ignore_malloc_size_of = "small"]
    before: Shown,
    #[ignore_malloc_size_of = "small"]
    after: Shown,
}

impl ShownCounters {
    fn is_empty(&self) -> bool {
        self.marker.is_empty() && self.before.is_empty() && self.after.is_empty()
    }
}

fn list_item() -> Atom {
    Atom::from("list-item")
}

/// local patch: a reset or increment alone cannot affect boxes. Once a marker
/// or generated text needs a value, count from the document root as usual,
/// including resets and increments on elements styled in earlier traversals.
pub(crate) fn reads_counters(styles: &ElementStyles) -> bool {
    if styles.get_primary().is_some_and(|style| style.get_box().display.is_list_item()) {
        return true;
    }
    styles.pseudos.as_optional_array().is_some_and(|pseudos| {
        pseudos.iter().flatten().any(|style| {
            if style.get_box().display.is_list_item() {
                return true;
            }
            let Content::Items(items) = &style.get_counters().content else {
                return false;
            };
            items.items.iter().any(|item| matches!(item, ContentItem::Counter(..) | ContentItem::Counters(..)))
        })
    })
}

/// The values of the counter `name` where the pseudo-element `node` is, never
/// empty: a counter that is nowhere is 0.
pub(crate) fn counter_values(node: ServoLayoutNode<'_>, name: &Atom) -> Values {
    let pseudo_element = node.pseudo_element_chain().primary;
    node.inner_layout_data()
        .and_then(|data| {
            let counters = data.counters.as_ref()?;
            let shown = match pseudo_element? {
                PseudoElement::Marker => &counters.marker,
                PseudoElement::Before => &counters.before,
                PseudoElement::After => &counters.after,
                _ => return None,
            };
            let (_, values) = shown.iter().find(|(shown, _)| shown == name)?;
            Some(values.clone())
        })
        .unwrap_or_else(|| smallvec![0])
}

pub(crate) fn list_item_value(marker: ServoLayoutNode<'_>) -> i32 {
    counter_values(marker, &list_item())
        .last()
        .copied()
        .unwrap_or(0)
}

/// Whether boxes are about to be built at `node` or below it.
#[expect(unsafe_code)]
pub(crate) fn boxes_will_be_built(node: ServoLayoutNode<'_>) -> bool {
    let Some(element) = node.as_element() else {
        return false;
    };
    if has_box_damage(element) {
        return true;
    }
    unsafe { element.dangerous_style_element() }.has_dirty_descendants() &&
        node.flat_tree_children()
            .any(|child| child.is_element() && boxes_will_be_built(child))
}

fn has_box_damage(element: ServoLayoutElement<'_>) -> bool {
    // What is not styled is in a `display: none` subtree.
    element.style_data().is_some() &&
        LayoutDamage::from(element.element_data().damage)
            .contains(LayoutDamage::DescendantHasBoxDamage)
}

/// Count again. Returns whether an element that was not to be touched has to
/// have its boxes built again; the way to it is marked from the root.
pub(crate) fn update_counters(context: &LayoutContext, root: ServoLayoutNode<'_>) -> bool {
    let mut counting = Counting {
        context,
        counters: FxHashMap::default(),
        created: vec![Vec::new()],
        list_item: list_item(),
        reached_more: false,
    };
    counting.element(root);
    counting.reached_more
}

struct Counter {
    /// How deep the element that made it is: it is in the scope of that, of the
    /// siblings after it, and of what they have inside.
    depth: usize,
    value: i32,
    is_reversed: bool,
}

struct Counting<'a, 'b> {
    context: &'a LayoutContext<'b>,
    /// The counters in scope, the innermost last.
    counters: FxHashMap<Atom, Vec<Counter>>,
    /// The names of the counters made at each depth down to here.
    created: Vec<Vec<Atom>>,
    list_item: Atom,
    reached_more: bool,
}

impl Counting<'_, '_> {
    #[expect(unsafe_code)]
    fn element(&mut self, node: ServoLayoutNode<'_>) {
        let Some(element) = node.as_element() else {
            return;
        };
        // What is not styled is in a `display: none` subtree.
        if element.style_data().is_none() || !element.element_data().has_styles() {
            return;
        }
        let style = element.style(&self.context.style_context);
        if style.get_box().display.is_none() {
            return;
        }
        self.apply(&style, Some(node));

        self.created.push(Vec::new());
        let mut shown = ShownCounters::default();
        if style.get_box().display.is_list_item() {
            shown.marker = self.marker(node, element);
        }
        shown.before = self.before_or_after(element, PseudoElement::Before);
        for child in node.flat_tree_children() {
            if child.is_element() {
                self.element(child);
            }
        }
        shown.after = self.before_or_after(element, PseudoElement::After);
        for name in self.created.pop().into_iter().flatten() {
            if let Some(counters) = self.counters.get_mut(&name) {
                counters.pop();
            }
        }

        let shown = (!shown.is_empty()).then(|| Box::new(shown));
        let mut layout_data = node.ensure_inner_layout_data();
        if layout_data.counters == shown {
            return;
        }
        layout_data.counters = shown;
        drop(layout_data);
        if !LayoutDamage::from(element.element_data().damage).contains(LayoutDamage::BoxDamage) {
            element
                .element_data_mut()
                .damage
                .insert(RestyleDamage::reconstruct());
            mark_path_to(unsafe { element.dangerous_style_element() });
            self.reached_more = true;
        }
    }

    /// What the counter properties of a style do.
    /// <https://drafts.csswg.org/css-lists-3/#auto-numbering>
    fn apply(&mut self, style: &ComputedValues, node: Option<ServoLayoutNode<'_>>) {
        let properties = style.get_counters();
        for reset in properties.counter_reset.iter() {
            let value = match node {
                // A `reversed()` with no value starts from as many as there are.
                Some(node) if reset.is_reversed && reset.value == i32::MIN => {
                    self.reversed_start(node, &reset.name.0)
                },
                _ if reset.value == i32::MIN => 0,
                _ => reset.value,
            };
            self.create(&reset.name.0, value, reset.is_reversed);
        }

        let mut counts_list_items = false;
        for increment in properties.counter_increment.iter() {
            counts_list_items |= increment.name.0 == self.list_item;
            let counter = self.innermost(&increment.name.0);
            counter.value = counter.value.saturating_add(increment.value);
        }
        // > list items automatically increment the special `list-item` counter
        if !counts_list_items && style.get_box().display.is_list_item() {
            let list_item = self.list_item.clone();
            let counter = self.innermost(&list_item);
            let step = if counter.is_reversed { -1 } else { 1 };
            counter.value = counter.value.saturating_add(step);
        }

        for set in properties.counter_set.iter() {
            self.innermost(&set.name.0).value = set.value;
        }
    }

    /// <https://drafts.csswg.org/css-lists-3/#instantiate-counter>
    fn create(&mut self, name: &Atom, value: i32, is_reversed: bool) {
        let depth = self.created.len() - 1;
        let counter = Counter {
            depth,
            value,
            is_reversed,
        };
        let counters = self.counters.entry(name.clone()).or_default();
        match counters.last_mut() {
            // It takes the place of one made by a sibling before it.
            Some(innermost) if innermost.depth == depth => *innermost = counter,
            _ => {
                counters.push(counter);
                self.created[depth].push(name.clone());
            },
        }
    }

    /// The innermost counter of this name, made here if there is none.
    fn innermost(&mut self, name: &Atom) -> &mut Counter {
        if self.counters.get(name).is_none_or(|all| all.is_empty()) {
            self.create(name, 0, false);
        }
        self.counters
            .get_mut(name)
            .and_then(|counters| counters.last_mut())
            .expect("just made")
    }

    /// <https://drafts.csswg.org/css-lists-3/#instantiating-counters>: the value
    /// from which counting down gets to 1 at the last item.
    fn reversed_start(&self, node: ServoLayoutNode<'_>, name: &Atom) -> i32 {
        // Whether to go on after this child.
        fn count(
            counting: &Counting<'_, '_>,
            node: ServoLayoutNode<'_>,
            name: &Atom,
            total: &mut i32,
        ) -> bool {
            for child in node.flat_tree_children() {
                let Some(element) = child.as_element() else {
                    continue;
                };
                if element.style_data().is_none() || !element.element_data().has_styles() {
                    continue;
                }
                let style = element.style(&counting.context.style_context);
                let properties = style.get_counters();
                if style.get_box().display.is_none() {
                    continue;
                }
                // One that makes such a counter of its own is no longer in this.
                if properties
                    .counter_reset
                    .iter()
                    .any(|reset| reset.name.0 == *name)
                {
                    continue;
                }
                match properties
                    .counter_increment
                    .iter()
                    .find(|increment| increment.name.0 == *name)
                {
                    Some(increment) => *total = total.saturating_sub(increment.value),
                    None if style.get_box().display.is_list_item() &&
                        *name == counting.list_item =>
                    {
                        *total = total.saturating_add(1)
                    },
                    None => {},
                }
                if let Some(set) = properties.counter_set.iter().find(|set| set.name.0 == *name) {
                    *total = total.saturating_add(set.value - 1);
                    return false;
                }
                if !count(counting, child, name, total) {
                    return false;
                }
            }
            true
        }
        let mut total = 1;
        count(self, node, name, &mut total);
        total
    }

    fn before_or_after(
        &mut self,
        element: ServoLayoutElement<'_>,
        pseudo_element: PseudoElement,
    ) -> Shown {
        let style = {
            let data = element.element_data();
            match data.styles.pseudos.get(&pseudo_element) {
                Some(style) => style.clone(),
                None => return Shown::new(),
            }
        };
        if style.get_box().display.is_none() ||
            !matches!(style.get_counters().content, Content::Items(_))
        {
            return Shown::new();
        }
        self.apply(&style, None);
        self.shown(self.names_in_content(&style))
    }

    fn marker(&self, node: ServoLayoutNode<'_>, element: ServoLayoutElement<'_>) -> Shown {
        // The style of a marker is computed when asked for: only if boxes are
        // to be built here, which is when it can have changed.
        let mut names = Vec::new();
        if has_box_damage(element) {
            if let Some(marker) = element.with_pseudo(PseudoElement::Marker) {
                names = self.names_in_content(&marker.style(&self.context.style_context));
            }
        } else if let Some(data) = node.inner_layout_data() &&
            let Some(counters) = data.counters.as_ref()
        {
            names.extend(counters.marker.iter().map(|(name, _)| name.clone()));
        }
        if !names.contains(&self.list_item) {
            names.push(self.list_item.clone());
        }
        self.shown(names)
    }

    fn names_in_content(&self, style: &ComputedValues) -> Vec<Atom> {
        let Content::Items(ref items) = style.get_counters().content else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for item in items.items.iter() {
            if let ContentItem::Counter(name, _) | ContentItem::Counters(name, _, _) = item &&
                !names.contains(&name.0)
            {
                names.push(name.0.clone());
            }
        }
        names
    }

    fn shown(&self, names: Vec<Atom>) -> Shown {
        names
            .into_iter()
            .map(|name| {
                let values: Values = self
                    .counters
                    .get(&name)
                    .map(|counters| counters.iter().map(|counter| counter.value).collect())
                    .unwrap_or_default();
                (name, if values.is_empty() { smallvec![0] } else { values })
            })
            .collect()
    }
}
