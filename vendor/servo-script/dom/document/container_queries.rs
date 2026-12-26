/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: `@container` and the `cq*` units.
//!
//! Which rules match depends on the size of a box, known only after layout,
//! while styles come before it. So a query is answered with the size of the
//! last layout, and the answer is noted here; once a layout is done, whatever
//! asked about a container that is of another size now is styled and laid out
//! again, in the same reflow ([`Window::reflow`]), before anybody sees it.
//! It comes to an end because a query container is not sized by its contents.
//!
//! [`Window::reflow`]: crate::dom::window::Window::reflow

use js::context::NoGC;
use layout_api::{ContainerSize, TrustedNodeAddress};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use script_bindings::cell::DomRefCell;
use style::invalidation::element::restyle_hints::RestyleHint;

use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{Dom, LayoutDom};
use crate::dom::bindings::trace::NoTrace;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::node::Node;

#[derive(Default, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct ContainerQueries {
    /// The answers given while styling, on any of its threads, since they were
    /// last moved below.
    #[no_trace]
    #[ignore_malloc_size_of = "emptied after every reflow"]
    given: Mutex<FxHashMap<TrustedNodeAddress, ContainerSize>>,
    /// The answers that styles on the page were made with.
    #[ignore_malloc_size_of = "small"]
    answers: DomRefCell<FxHashMap<Dom<Element>, NoTrace<ContainerSize>>>,
}

impl<'dom> LayoutDom<'dom, Document> {
    #[expect(unsafe_code)]
    pub(crate) fn note_container_query_for_layout(
        self,
        container: LayoutDom<'dom, Element>,
        size: ContainerSize,
    ) {
        let container: *const Node = container.upcast::<Node>().unsafe_get();
        self.unsafe_get()
            .container_queries()
            .given
            .lock()
            .insert(TrustedNodeAddress(container as *const _), size);
    }
}

impl Document {
    /// Have styled again what asked about containers that are not of that size
    /// after the last layout. Returns whether there is any.
    #[expect(unsafe_code)]
    pub(crate) fn restyle_for_container_queries(&self, no_gc: &NoGC) -> bool {
        let queries = self.container_queries();
        let mut answers = queries.answers.borrow_mut();
        for (address, size) in queries.given.lock().drain() {
            // No garbage is collected during a reflow: it is still there.
            let node = unsafe { &*(address.0 as *const Node) };
            if let Some(element) = node.downcast::<Element>() {
                answers.insert(Dom::from_ref(element), NoTrace(size));
            }
        }

        let mut any = false;
        answers.retain(|container, NoTrace(answer)| {
            let node = container.upcast::<Node>();
            if !node.is_connected() || &*node.owner_doc() != self {
                return false;
            }
            let size = node
                .layout_data()
                .borrow()
                .as_ref()
                .map_or(ContainerSize::new(None, None), |data| data.container_size());
            if size == *answer {
                return true;
            }
            self.ensure_pending_restyle(container)
                .hint
                .insert(RestyleHint::restyle_subtree());
            self.note_dirty_element(no_gc, container);
            any = true;
            // Who still asks will be answered again.
            false
        });
        any
    }
}
