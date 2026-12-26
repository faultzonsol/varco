/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what a change to the page does to `:has()`.
//!
//! Stylo matches `:has()` and knows which elements a change reaches through
//! it, going up the tree and back among the siblings
//! ([`RelativeSelectorInvalidator`]); nothing in Servo asked it to, so
//! `:has()` was off. Asked here in two places, as Gecko does
//! (`Servo_StyleSet_MaybeInvalidateRelativeSelector*` in its glue.rs): for
//! the classes, ids, attributes and states that changed, at the restyle
//! ([`invalidate_for_snapshots`]), and for elements that come and go, when
//! they do ([`invalidate_for_mutation`]).

use std::cell::RefCell;

use layout_api::RelativeSelectorMutation;
use script::layout_dom::ServoDangerousStyleElement;
use selectors::Element as _;
use selectors::matching::{ElementSelectorFlags, QuirksMode};
use style::Atom;
use style::dom::{OpaqueNode, TElement, TNode};
use style::invalidation::element::element_wrapper::{ElementSnapshot, Snapshots};
use style::invalidation::element::invalidation_map::{Dependency, InvalidationMap};
use style::invalidation::element::invalidator::{InvalidationResult, SiblingTraversalMap};
use style::invalidation::element::relative_selector::{
    DomMutationOperation, RelativeSelectorDependencyCollector, RelativeSelectorInvalidator,
};
use style::selector_parser::SnapshotMap;
use style::stylist::Stylist;
use stylo_dom::ElementState;

thread_local! {
    /// The invalidator tells of the elements it reached through a plain
    /// function: they are gathered here.
    static REACHED: RefCell<Vec<OpaqueNode>> = const { RefCell::new(Vec::new()) };
}

fn has_invalidated(result: &InvalidationResult) -> bool {
    result.has_invalidated_self() ||
        result.has_invalidated_descendants() ||
        result.has_invalidated_siblings()
}

fn reached<'dom>(element: ServoDangerousStyleElement<'dom>, result: &InvalidationResult) {
    if has_invalidated(result) {
        REACHED.with_borrow_mut(|reached| reached.push(element.as_node().opaque()));
    }
}

/// The same for a restyle about to start: it gets to the element from the
/// document's root, down the paths marked here.
fn reached_in_restyle<'dom>(
    element: ServoDangerousStyleElement<'dom>,
    result: &InvalidationResult,
) {
    if has_invalidated(result) {
        reached(element, result);
        mark_path_to(element);
    }
}

/// Have a restyle from the document's root come to `element`.
#[expect(unsafe_code)]
pub(crate) fn mark_path_to(element: ServoDangerousStyleElement<'_>) {
    let mut ancestor = element.traversal_parent();
    while let Some(element) = ancestor {
        unsafe { element.set_dirty_descendants() };
        ancestor = element.traversal_parent();
    }
}

fn uses_relative_selectors(stylist: &Stylist, element: ServoDangerousStyleElement<'_>) -> bool {
    let mut used = false;
    stylist.for_each_cascade_data_with_scope(element, |data, _| {
        used |= data.relative_invalidation_map_attributes().used;
    });
    used
}

/// Mark for restyle what `:has()` makes depend on the elements with a
/// snapshot, and say whether there is any.
pub(crate) fn invalidate_for_snapshots<'dom>(
    stylist: &Stylist,
    elements: impl Iterator<Item = ServoDangerousStyleElement<'dom>>,
    snapshot_map: &SnapshotMap,
) -> bool {
    let snapshots = Snapshots::new(snapshot_map);
    for element in elements {
        // Outside the reach of every `:has()` seen when styles were matched.
        if element.relative_selector_search_direction().is_empty() {
            continue;
        }
        let Some(snapshot) = snapshot_map.get(&element) else {
            continue;
        };
        let states = snapshot
            .state()
            .map_or(ElementState::empty(), |old| old ^ element.state());
        let mut classes: Vec<Atom> = Vec::new();
        let mut ids: Vec<Atom> = Vec::new();
        if snapshot.class_changed() {
            let (mut old, mut new) = (Vec::new(), Vec::new());
            if snapshot.has_attrs() {
                snapshot.each_class(|class| old.push(class.0.clone()));
            }
            element.each_class(|class| new.push(class.0.clone()));
            classes.extend(old.iter().filter(|class| !new.contains(class)).cloned());
            classes.extend(new.iter().filter(|class| !old.contains(class)).cloned());
        }
        if snapshot.id_changed() {
            if snapshot.has_attrs() {
                ids.extend(snapshot.id_attr().cloned());
            }
            ids.extend(element.id().cloned());
        }

        RelativeSelectorInvalidator {
            element,
            quirks_mode: stylist.quirks_mode(),
            snapshots: Some(&snapshots),
            invalidated: reached_in_restyle,
            sibling_traversal_map: SiblingTraversalMap::default(),
        }
        .invalidate_relative_selectors_for_this(
            stylist,
            |element, host, data, quirks_mode, collector| {
                gather(
                    *element,
                    host,
                    data.relative_selector_invalidation_map(),
                    quirks_mode,
                    (&classes, &ids, states),
                    snapshot,
                    collector,
                );
            },
        );
    }
    !REACHED.take().is_empty()
}

/// The dependencies on what changed on `element`.
fn gather<'a, 'b, 'dom>(
    element: ServoDangerousStyleElement<'dom>,
    host: Option<selectors::OpaqueElement>,
    map: &'a InvalidationMap,
    quirks_mode: QuirksMode,
    (classes, ids, states): (&[Atom], &[Atom], ElementState),
    snapshot: &style::selector_parser::ServoElementSnapshot,
    collector: &mut RelativeSelectorDependencyCollector<'a, 'b, ServoDangerousStyleElement<'dom>>,
) {
    let mut add = |dependencies: &'a [Dependency]| {
        for dependency in dependencies {
            collector.add_dependency(dependency, element, host);
        }
    };
    for class in classes {
        if let Some(dependencies) = map.class_to_selector.get(class, quirks_mode) {
            add(dependencies);
        }
    }
    for id in ids {
        if let Some(dependencies) = map.id_to_selector.get(id, quirks_mode) {
            add(dependencies);
        }
    }
    snapshot.each_attr_changed(|name| {
        if let Some(dependencies) = map.other_attribute_affecting_selectors.get(name) {
            add(dependencies);
        }
    });
    if states.is_empty() {
        return;
    }
    map.state_affecting_selectors.lookup_with_additional(
        element,
        quirks_mode,
        None,
        &[],
        states,
        |dependency| {
            if dependency.state.intersects(states) {
                collector.add_dependency(&dependency.dep, element, host);
            }
            true
        },
    );
}

/// Mark for restyle what `:has()` makes depend on `element` being there, now
/// that it was put in the tree or is about to leave it.
pub(crate) fn invalidate_for_mutation(
    stylist: &Stylist,
    element: ServoDangerousStyleElement<'_>,
    mutation: RelativeSelectorMutation,
) -> Vec<OpaqueNode> {
    let previous = element.prev_sibling_element();
    let next = element.next_sibling_element();
    // An element that comes takes the search directions of what is around it,
    // which was styled; one that goes has its own.
    let (inherited, operation) = match mutation {
        RelativeSelectorMutation::Inserted => {
            let mut inherited = ElementSelectorFlags::empty();
            if let Some(parent) = element.parent_element() {
                inherited |= parent.relative_selector_search_direction() &
                    ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR;
            }
            for sibling in [previous, next].into_iter().flatten() {
                inherited |= sibling.relative_selector_search_direction();
            }
            (inherited, DomMutationOperation::Insert)
        },
        RelativeSelectorMutation::Removed => (
            element.relative_selector_search_direction(),
            DomMutationOperation::Remove,
        ),
    };
    if inherited.is_empty() || !uses_relative_selectors(stylist, element) {
        return Vec::new();
    }

    let invalidator = |element, sibling_traversal_map| RelativeSelectorInvalidator {
        element,
        quirks_mode: stylist.quirks_mode(),
        snapshots: None,
        invalidated: reached,
        sibling_traversal_map,
    };
    invalidator(element, SiblingTraversalMap::default())
        .invalidate_relative_selectors_for_dom_mutation(true, stylist, inherited, operation);
    // `:has(.a + .b)`, `:has(:first-child)`: the siblings on the two sides
    // are now next to something else.
    for (sibling, operation) in [
        (previous, DomMutationOperation::SideEffectPrevSibling),
        (next, DomMutationOperation::SideEffectNextSibling),
    ] {
        if let Some(sibling) = sibling {
            invalidator(sibling, SiblingTraversalMap::default())
                .invalidate_relative_selectors_for_dom_mutation(
                    false,
                    stylist,
                    ElementSelectorFlags::empty(),
                    operation,
                );
        }
    }
    REACHED.take()
}
