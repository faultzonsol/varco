/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use std::cell::Cell;
use std::default::Default;
use std::iter;

use dom_struct::dom_struct;
use embedder_traits::{EmbedderControlRequest, MouseButton, SelectElementRequest};
use embedder_traits::{SelectElementOption, SelectElementOptionOrOptgroup};
use html5ever::{local_name, LocalName, Prefix};
use js::context::{JSContext, NoGC};
use keyboard_types::{Key, NamedKey};
use js::rust::HandleObject;
use script_bindings::cell::{DomRefCell, Ref};
use script_bindings::dom::UnrootedDom;
use style::attr::AttrValue;
use style::selector_parser::PseudoElement;
use stylo_dom::ElementState;

use crate::dom::element::attributes::storage::AttrRef;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::bindings::codegen::Bindings::EventBinding::EventMethods;
use crate::dom::bindings::codegen::Bindings::HTMLCollectionBinding::HTMLCollectionMethods;
use crate::dom::bindings::codegen::Bindings::HTMLOptionElementBinding::HTMLOptionElementMethods;
use crate::dom::bindings::codegen::Bindings::HTMLOptionsCollectionBinding::HTMLOptionsCollectionMethods;
use crate::dom::bindings::codegen::Bindings::HTMLSelectElementBinding::HTMLSelectElementMethods;
use crate::dom::bindings::codegen::Bindings::HTMLSlotElementBinding::HTMLSlotElementMethods;
use crate::dom::bindings::codegen::Bindings::KeyboardEventBinding::KeyboardEventMethods;
use crate::dom::bindings::codegen::Bindings::MouseEventBinding::MouseEventMethods;
use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::codegen::Bindings::WindowBinding::ScrollBehavior;
use crate::dom::bindings::codegen::Bindings::ElementBinding::{
    ElementMethods, ScrollLogicalPosition,
};
use crate::dom::bindings::codegen::GenericBindings::CharacterDataBinding::CharacterData_Binding::CharacterDataMethods;
use crate::dom::bindings::codegen::GenericBindings::HTMLOptGroupElementBinding::HTMLOptGroupElement_Binding::HTMLOptGroupElementMethods;
use crate::dom::bindings::codegen::UnionTypes::{
    ElementOrText, HTMLElementOrLong, HTMLOptionElementOrHTMLOptGroupElement,
};
use crate::dom::bindings::error::{Error, ErrorResult};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::root::{Dom, DomRoot, MutNullableDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::characterdata::CharacterData;
use crate::dom::document::Document;
use crate::dom::document_embedder_controls::ControlElement;
use crate::dom::element::{AttributeMutation, Element};
use crate::dom::event::Event;
use crate::dom::event::{EventBubbles, EventCancelable, EventComposed};
use crate::dom::eventtarget::EventTarget;
use crate::dom::html::htmlcollection::{CollectionFilter, CollectionSource, HTMLCollection};
use crate::dom::html::htmlelement::HTMLElement;
use crate::dom::html::htmlformelement::{FormControl, FormDatum, FormDatumValue, HTMLFormElement};
use crate::dom::html::htmloptgroupelement::HTMLOptGroupElement;
use crate::dom::html::htmloptionelement::HTMLOptionElement;
use crate::dom::html::htmlhrelement::HTMLHRElement;
use crate::dom::html::htmloptionscollection::HTMLOptionsCollection;
use crate::dom::html::htmlslotelement::HTMLSlotElement;
use crate::dom::node::{BindContext, ChildrenMutation, Node, NodeDamage, NodeTraits, UnbindContext};
use crate::dom::nodelist::NodeList;
use crate::dom::shadowroot::ShadowRoot;
use crate::dom::window::scrolling_box::ScrollAxisState;
use crate::dom::shadowroot::ua_shadowroot::{CreateUAShadowRootForSelf, UAShadowRoot};
use crate::dom::text::Text;
use crate::dom::types::{FocusEvent, HTMLDataListElement, KeyboardEvent, MouseEvent};
use crate::dom::validation::{is_barred_by_datalist_ancestor, Validatable};
use crate::dom::validitystate::{ValidationFlags, ValidityState};
use crate::dom::node::virtualmethods::VirtualMethods;

const DEFAULT_SELECT_SIZE: u32 = 0;

const SELECT_BOX_STYLE: &str = "
    display: flex;
    align-items: center;
    height: 100%;
    appearance: inherit;
";

/// local patch: as wide as the widest option, and a line high with none; a menu that
/// the page makes narrower cuts its text.
const TEXT_CONTAINER_STYLE: &str =
    "flex: 1; min-width: 0; min-height: 1lh; overflow: hidden; white-space: pre;";

/// local patch: the labels of all options, a line each, only to be measured.
const LABELS_STYLE: &str = "height: 0; overflow: hidden; visibility: hidden;";

#[derive(JSTraceable, MallocSizeOf)]
struct OptionsFilter;
impl CollectionFilter for OptionsFilter {
    fn filter<'a>(&self, element: &'a Element, root: &'a Node) -> bool {
        let Some(option) = element.downcast::<HTMLOptionElement>() else {
            return false;
        };
        let Some(select) = option.cached_nearest_ancestor_select() else {
            return false;
        };
        root == select.upcast()
    }
}

/// Provides selected options directly via [`HTMLSelectElement::list_of_options`].
#[derive(JSTraceable, MallocSizeOf)]
struct SelectedOptionsSource;

impl CollectionSource for SelectedOptionsSource {
    fn iter<'b>(
        &'b self,
        no_gc: &'b NoGC,
        root: &'b Node,
    ) -> Box<dyn Iterator<Item = UnrootedDom<'b, Element>> + 'b> {
        let select = root
            .downcast::<HTMLSelectElement>()
            .expect("SelectedOptionsSource must be rooted on an HTMLSelectElement");
        Box::new(
            select
                .list_of_options(no_gc)
                .filter(|option| option.Selected())
                .map(UnrootedDom::upcast::<Element>),
        )
    }
}

#[dom_struct]
pub(crate) struct HTMLSelectElement {
    htmlelement: HTMLElement,
    options: MutNullableDom<HTMLOptionsCollection>,
    selected_options: MutNullableDom<HTMLCollection>,
    form_owner: MutNullableDom<HTMLFormElement>,
    labels_node_list: MutNullableDom<NodeList>,
    /// <https://html.spec.whatwg.org/multipage/#user-validity>
    user_validity: Cell<bool>,
    validity_state: MutNullableDom<ValidityState>,
    shadow_tree: DomRefCell<Option<ShadowTree>>,
    /// local patch: whether the next layout measures the options again.
    are_labels_stale: Cell<bool>,
    /// local patch: in an open list, the option last chosen and the one from which
    /// Shift chooses.
    current_option: Cell<usize>,
    first_option_of_range: Cell<usize>,
}

/// Holds handles to all elements in the UA shadow tree
#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct ShadowTree {
    selected_option: Dom<Text>,
    /// local patch: see [`LABELS_STYLE`].
    labels: Dom<Text>,
    /// local patch: the closed menu, and what holds the options when they are open in
    /// the page: `multiple` or a `size`. One of the two is there.
    menu: Dom<Element>,
    list: Dom<Element>,
}

impl UAShadowRoot<ShadowTree> for HTMLSelectElement {
    fn store_for_shadow_tree(&self, cx: &mut JSContext, shadow_root: DomRoot<ShadowRoot>) {
        let document = self.owner_document();

        let select_box = self.create_element_in_ua_shadowroot(cx, local_name!("div"));
        select_box.set_string_attribute(cx, &local_name!("style"), SELECT_BOX_STYLE.into());
        shadow_root
            .upcast::<Node>()
            .AppendChild(cx, select_box.upcast::<Node>())
            .unwrap();

        let text_container = self.create_element_in_ua_shadowroot(cx, local_name!("div"));
        text_container.set_string_attribute(cx, &local_name!("style"), TEXT_CONTAINER_STYLE.into());
        select_box
            .upcast::<Node>()
            .AppendChild(cx, text_container.upcast::<Node>())
            .unwrap();

        // local patch: see `update_shadow_tree`, which only comes with the first option.
        let text = Text::new(cx, "\u{200B}".into(), &document);
        text_container
            .upcast::<Node>()
            .AppendChild(cx, text.upcast::<Node>())
            .unwrap();

        let labels_container = self.create_element_in_ua_shadowroot(cx, local_name!("div"));
        labels_container.set_string_attribute(cx, &local_name!("style"), LABELS_STYLE.into());
        text_container
            .upcast::<Node>()
            .AppendChild(cx, labels_container.upcast::<Node>())
            .unwrap();
        let labels = Text::new(cx, DOMString::new(), &document);
        labels_container
            .upcast::<Node>()
            .AppendChild(cx, labels.upcast::<Node>())
            .unwrap();

        let chevron_container = self.create_element_in_ua_shadowroot(cx, local_name!("div"));
        select_box
            .upcast::<Node>()
            .AppendChild(cx, chevron_container.upcast::<Node>())
            .unwrap();
        // local patch: styled in servo.css; not there with `appearance: none`.
        chevron_container
            .upcast::<Node>()
            .set_implemented_pseudo_element(PseudoElement::ServoSelectArrow);

        let list = self.create_element_in_ua_shadowroot(cx, local_name!("div"));
        list.set_string_attribute(cx, &local_name!("style"), "display: none;".into());
        shadow_root
            .upcast::<Node>()
            .AppendChild(cx, list.upcast::<Node>())
            .unwrap();

        let _ = self
            .shadow_tree
            .safe_borrow_mut(cx.no_gc())
            .insert(ShadowTree {
                selected_option: text.as_traced(),
                labels: labels.as_traced(),
                menu: select_box.as_traced(),
                list: list.as_traced(),
            });
    }

    fn borrow_for_shadow_tree(&self) -> Ref<'_, Option<ShadowTree>> {
        self.shadow_tree.borrow()
    }
}

impl HTMLSelectElement {
    fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> HTMLSelectElement {
        HTMLSelectElement {
            htmlelement: HTMLElement::new_inherited_with_state(
                ElementState::ENABLED | ElementState::VALID | ElementState::OPTIONAL_,
                local_name,
                prefix,
                document,
            ),
            options: Default::default(),
            selected_options: Default::default(),
            form_owner: Default::default(),
            labels_node_list: Default::default(),
            user_validity: Cell::new(false),
            validity_state: Default::default(),
            shadow_tree: Default::default(),
            are_labels_stale: Cell::new(false),
            current_option: Default::default(),
            first_option_of_range: Default::default(),
        }
    }

    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<HTMLSelectElement> {
        let n = Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(HTMLSelectElement::new_inherited(
                local_name, prefix, document,
            )),
            document,
            proto,
        );

        n.upcast::<Node>().set_weird_parser_insertion_mode();
        n
    }

    /// <https://html.spec.whatwg.org/multipage/#concept-select-option-list>
    pub(crate) fn list_of_options<'b>(
        &self,
        no_gc: &'b NoGC,
    ) -> impl Iterator<Item = UnrootedDom<'b, HTMLOptionElement>> + use<'b> {
        let self_node = self.upcast::<Node>();

        // Step 1. Let options be « ».
        let mut iterator = self_node.traverse_preorder_unrooted(no_gc, ShadowIncluding::No);

        // Step 2. Let node be the first child of select in tree order.
        iterator.next();

        // Step 3. While node is not null:
        iter::from_fn(move || {
            loop {
                let node = iterator.peek()?.clone();

                // Step 3.2. If any of the following conditions are true:
                //   - node is a select element;
                //   - node is an hr element;
                //   - node is an option element;
                //   - node is a datalist element;
                //   - node is an optgroup element and node has an ancestor optgroup in between itself
                //     and select,
                // then set node to the next descendant of select in tree order, excluding node's
                // descendants, if any such node exists; otherwise null.
                if skip_descendants_for_list_of_options(no_gc, &node) {
                    iterator.next_skipping_children();
                } else {
                    // Step 3.3. Otherwise, set node to the next descendant of select in tree order, if any
                    // such node exists; otherwise null.
                    iterator.next();
                }

                // Step 3.1. If node is an option element, then append node to options.
                if let Some(option) = UnrootedDom::downcast::<HTMLOptionElement>(node) {
                    return Some(option);
                }
            }
        })
    }

    /// <https://html.spec.whatwg.org/multipage/#placeholder-label-option>
    /// > If a select element has a required attribute specified, and has a display size of 1; and
    /// > if the value of the first option element in the select element's list of options (if any) is
    /// > the empty string, and that option element does not have an ancestor optgroup in between
    /// > itself and the select element, then that option is the select element's placeholder label
    /// > option.
    /// >
    /// > If a select element has a required attribute specified, does not have a multiple attribute
    /// > specified, and has a display size of 1, then the select element must have a placeholder label
    /// > option.
    fn get_placeholder_label_option(&self, no_gc: &NoGC) -> Option<DomRoot<HTMLOptionElement>> {
        if self.Required() && !self.Multiple() && self.display_size() == 1 {
            self.list_of_options(no_gc)
                .next()
                .filter(|node| {
                    node.Value().is_empty() &&
                        !has_ancestor_optgroup_between_self_and_select(no_gc, node.upcast())
                })
                .map(|node| node.as_rooted())
        } else {
            None
        }
    }

    fn update_related_validity_states(&self, cx: &mut JSContext) {
        self.validity_state(cx)
            .perform_validation_and_update(cx, ValidationFlags::VALUE_MISSING);
        self.update_user_valid_state(cx.no_gc());
    }

    pub(crate) fn set_user_validity(&self, no_gc: &NoGC, value: bool) {
        if self.user_validity.get() != value {
            self.user_validity.set(value);
            self.update_user_valid_state(no_gc);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#selector-user-valid>
    /// <https://html.spec.whatwg.org/multipage/#selector-user-invalid>
    pub(crate) fn update_user_valid_state(&self, no_gc: &NoGC) {
        if self.user_validity.get() {
            let satisfies_constraints =
                self.is_instance_validatable(no_gc) && self.satisfies_constraints();
            let element = self.upcast::<Element>();
            element.set_state(no_gc, ElementState::USER_VALID, satisfies_constraints);
            element.set_state(no_gc, ElementState::USER_INVALID, !satisfies_constraints);
        } else {
            // Avoid computing constraint validation if user validity is false
            let element = self.upcast::<Element>();
            element.set_state(no_gc, ElementState::USER_VALID, false);
            element.set_state(no_gc, ElementState::USER_INVALID, false);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#the-select-element:concept-form-reset-control>
    pub(crate) fn reset(&self, cx: &mut JSContext) {
        // Step 1. Set selectElement's user validity to false.
        self.set_user_validity(cx.no_gc(), false);
        // Step 2. For each optionElement of selectElement's list of options:
        for opt in self.list_of_options(cx) {
            // Step 2.1. If optionElement has a selected attribute, then set
            // optionElement's selectedness to true; otherwise set it to false.
            opt.set_selectedness(cx, opt.DefaultSelected());
            // Step 2.2. Set optionElement's dirtiness to false.
            opt.set_dirtiness(false);
        }
        // Step 3. Run the selectedness setting algorithm given selectElement.
        self.selectedness_setting_algorithm(cx);
        // Step 4. Update a select's descendant selectedcontent elements
        // given selectElement.
        self.update_a_selects_descendant_selectedcontent_elements(cx);
    }

    /// <https://html.spec.whatwg.org/multipage/#selectedness-setting-algorithm>
    pub(crate) fn selectedness_setting_algorithm(&self, no_gc: &NoGC) -> bool {
        // Step 1. If select has the multiple attribute, then return false.
        if self.Multiple() {
            return false;
        }

        // Step 2. Let hasChanged be false.
        let mut has_changed = false;
        // Step 3. Let firstEnabledOption be null.
        let mut first_enabled: Option<DomRoot<HTMLOptionElement>> = None;
        // Step 4. Let lastSelectedOption be null.
        let mut last_selected: Option<DomRoot<HTMLOptionElement>> = None;

        // Step 5. For each option of select's list of options:
        for option in self.list_of_options(no_gc) {
            // Step 5.1. If option's selectedness is true:
            if option.Selected() {
                // Step 5.1.1. If lastSelectedOption is not null:
                if let Some(last_selected) = &last_selected {
                    // Step 5.1.1.1. Set lastSelectedOption's selectedness to false.
                    last_selected.set_selectedness(no_gc, false);
                    // Step 5.1.1.2. Set hasChanged to true.
                    has_changed = true;
                }
                // Step 5.1.2. Set lastSelectedOption to option.
                last_selected = Some(option.as_rooted());
            }
            // Step 5.2 If firstEnabledOption is null and option is not disabled, then set
            // firstEnabledOption to option.
            if first_enabled.is_none() && !option.is_option_disabled(no_gc) {
                first_enabled = Some(option.as_rooted());
            }
        }

        // Step 6. If lastSelectedOption is null, firstEnabledOption is not null, and select's
        // display size is 1:
        if last_selected.is_none() &&
            let Some(first_enabled) = first_enabled &&
            self.display_size() == 1
        {
            // Step 6.1. Set firstEnabledOption's selectedness to true.
            first_enabled.set_selectedness(no_gc, true);
            // Step 6.2 Set hasChanged to true.
            has_changed = true;
        }

        // Step 7. Return hasChanged.
        has_changed
    }

    /// <https://html.spec.whatwg.org/multipage/#constructing-the-form-data-set>
    /// Step 5.6 (specific to HTMLSelectElement)
    pub(crate) fn push_form_data(&self, no_gc: &NoGC, data_set: &mut Vec<FormDatum>) {
        if self.Name().is_empty() {
            return;
        }
        // 5.6. If the field element is a select element, then for each option element in the select
        // element's list of options whose selectedness is true and that is not disabled, create an
        // entry with name and the value of the option element, and append it to entry list.
        for opt in self.list_of_options(no_gc) {
            if opt.Selected() && !opt.is_option_disabled(no_gc) {
                data_set.push(FormDatum {
                    ty: self.Type(),
                    name: self.Name(),
                    value: FormDatumValue::String(opt.Value()),
                });
            }
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#concept-select-pick>
    pub(crate) fn pick_option(&self, no_gc: &NoGC, picked: &HTMLOptionElement) {
        if !self.Multiple() {
            let picked = picked.upcast();
            for opt in self.list_of_options(no_gc) {
                if opt.upcast::<HTMLElement>() != picked {
                    opt.set_selectedness(no_gc, false);
                }
            }
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#concept-select-size>
    fn display_size(&self) -> u32 {
        if self.Size() == 0 {
            if self.Multiple() { 4 } else { 1 }
        } else {
            self.Size()
        }
    }

    /// local patch: an option came, went or changed its label. The labels are
    /// measured again before the next layout, once for all that has changed by then.
    pub(crate) fn labels_changed(&self, no_gc: &NoGC) {
        if !self.upcast::<Node>().is_connected() || self.are_labels_stale.replace(true) {
            return;
        }
        self.upcast::<Node>().dirty(no_gc, NodeDamage::Other);
        self.owner_document().add_select_to_measure(self);
    }

    /// local patch: what [`Self::labels_changed`] asked for.
    pub(crate) fn update_labels(&self, cx: &mut JSContext) {
        self.are_labels_stale.set(false);
        let labels = itertools::join(
            self.list_of_options(cx.no_gc()).map(|option| {
                itertools::join(option.displayed_label().str().split_whitespace(), " ")
            }),
            "\n",
        );
        let shadow_tree = self.shadow_tree(cx);
        shadow_tree
            .labels
            .upcast::<CharacterData>()
            .SetData(cx, labels.into());
    }

    /// local patch: whether the options are open in the page and not in a menu.
    fn is_list(&self) -> bool {
        self.Multiple() || self.display_size() > 1
    }

    /// local patch: show the options in the page, as many rows as asked for, or the
    /// closed menu. The options are styled in servo.css.
    fn update_list(&self, cx: &mut JSContext) {
        let shadow_tree = self.shadow_tree(cx);
        let list = &shadow_tree.list;
        let is_list = self.is_list();
        let slot = list.upcast::<Node>().GetFirstChild();
        if is_list == slot.is_some() && !is_list {
            return;
        }
        let (menu_style, list_style) = if is_list {
            // A row is a line and the padding of the option.
            let rows = self.display_size();
            (
                "display: none;".to_owned(),
                format!("height: calc({rows} * (1lh + 4px));"),
            )
        } else {
            (SELECT_BOX_STYLE.to_owned(), "display: none;".to_owned())
        };
        for (element, style) in [(&shadow_tree.menu, menu_style), (list, list_style)] {
            if element.get_string_attribute(&local_name!("style")) != style.as_str() {
                element.set_string_attribute(cx, &local_name!("style"), style.into());
            }
        }
        if !is_list {
            if let Some(slot) = slot {
                let _ = list.upcast::<Node>().RemoveChild(cx, &slot);
            }
            return;
        }
        let slot = slot.unwrap_or_else(|| {
            let slot = self.create_element_in_ua_shadowroot(cx, local_name!("slot"));
            list.upcast::<Node>()
                .AppendChild(cx, slot.upcast::<Node>())
                .unwrap();
            DomRoot::upcast(slot)
        });
        let children = self
            .upcast::<Node>()
            .children()
            .filter_map(DomRoot::downcast::<Element>)
            .map(ElementOrText::Element)
            .collect();
        slot.downcast::<HTMLSlotElement>()
            .expect("what is in it is a slot")
            .Assign(cx, children);
    }

    /// local patch: choose `picked` in an open list: alone, from the last one chosen
    /// to it (`extend`), or besides the others (`toggle`).
    fn pick_in_list(&self, cx: &mut JSContext, picked: usize, extend: bool, toggle: bool) {
        let options: Vec<DomRoot<HTMLOptionElement>> = self
            .list_of_options(cx.no_gc())
            .map(|option| option.as_rooted())
            .collect();
        let extend = extend && self.Multiple();
        let toggle = toggle && self.Multiple() && !extend;
        if !extend {
            self.first_option_of_range.set(picked);
        }
        self.current_option.set(picked);
        let first = self.first_option_of_range.get();
        let range = first.min(picked)..=first.max(picked);

        let mut has_changed = false;
        for (index, option) in options.iter().enumerate() {
            let selected = if toggle {
                option.Selected() != (index == picked)
            } else {
                range.contains(&index) && !option.is_option_disabled(cx.no_gc())
            };
            if option.set_selectedness(cx.no_gc(), selected) {
                option.set_dirtiness(true);
                has_changed = true;
            }
        }
        if has_changed {
            self.validity_state(cx)
                .perform_validation_and_update(cx, ValidationFlags::all());
            self.update_shadow_tree(cx);
            self.send_update_notifications();
        }
    }

    /// local patch: the mouse on an option of an open list.
    pub(crate) fn handle_event_on_option(
        &self,
        cx: &mut JSContext,
        option: &HTMLOptionElement,
        event: &Event,
    ) {
        let Some(mouse_event) = event.downcast::<MouseEvent>() else {
            return;
        };
        if !event.IsTrusted() ||
            *event.type_() != *"mousedown" ||
            mouse_event.button() != MouseButton::Primary ||
            !self.is_list() ||
            self.upcast::<HTMLElement>()
                .is_form_element_disabled(cx.no_gc()) ||
            option.is_option_disabled(cx.no_gc())
        {
            return;
        }
        let picked = self
            .list_of_options(cx.no_gc())
            .position(|other| *other == option);
        if let Some(picked) = picked {
            let toggle = mouse_event.CtrlKey() || mouse_event.MetaKey();
            self.pick_in_list(cx, picked, mouse_event.ShiftKey(), toggle);
        }
    }

    /// local patch: the arrows in an open list.
    fn handle_key_in_list(&self, cx: &mut JSContext, event: &KeyboardEvent) {
        if !event.upcast::<Event>().IsTrusted() ||
            *event.upcast::<Event>().type_() != *"keydown" ||
            event.CtrlKey() ||
            event.AltKey() ||
            event.MetaKey() ||
            self.upcast::<HTMLElement>()
                .is_form_element_disabled(cx.no_gc())
        {
            return;
        }
        let options: Vec<DomRoot<HTMLOptionElement>> = self
            .list_of_options(cx.no_gc())
            .map(|option| option.as_rooted())
            .collect();
        let Some(last) = options.len().checked_sub(1) else {
            return;
        };
        // With nothing chosen yet the first one is.
        let current = options
            .iter()
            .any(|option| option.Selected())
            .then(|| {
                let current = self.current_option.get().min(last);
                let selected = || options.iter().position(|option| option.Selected());
                match options[current].Selected() {
                    true => current,
                    false => selected().unwrap_or(current),
                }
            });
        let page = self.display_size().max(2) as usize - 1;
        let (target, forward) = match event.key() {
            Key::Named(NamedKey::ArrowDown) => (current.map_or(0, |current| current + 1), true),
            Key::Named(NamedKey::ArrowUp) => (current.map_or(0, |at| at.saturating_sub(1)), false),
            Key::Named(NamedKey::PageDown) => (current.map_or(0, |current| current + page), true),
            Key::Named(NamedKey::PageUp) => (current.map_or(0, |at| at.saturating_sub(page)), false),
            Key::Named(NamedKey::Home) => (0, true),
            Key::Named(NamedKey::End) => (last, false),
            _ => return,
        };
        event.upcast::<Event>().mark_as_handled();
        let target = target.min(last);
        let is_enabled = |index: &usize| !options[*index].is_option_disabled(cx.no_gc());
        let target = if forward {
            (target..=last).find(is_enabled)
        } else {
            (0..=target).rev().find(is_enabled)
        };
        if let Some(target) = target {
            self.pick_in_list(cx, target, event.ShiftKey(), false);
            options[target].upcast::<Element>().scroll_into_view_with_options(
                cx,
                ScrollBehavior::Auto,
                ScrollAxisState::new_always_scroll_position(ScrollLogicalPosition::Nearest),
                ScrollAxisState::new_always_scroll_position(ScrollLogicalPosition::Nearest),
                None,
                None,
            );
        }
    }

    pub(crate) fn update_shadow_tree(&self, cx: &mut JSContext) {
        self.update_list(cx);
        let shadow_tree = self.shadow_tree(cx);

        let selected_options = self.selected_options(cx.no_gc());
        let selected_options_count = selected_options.len();

        let displayed_text = if selected_options_count == 1 {
            let first_selected_option = self
                .selected_option(cx.no_gc())
                .or_else(|| self.list_of_options(cx.no_gc()).next());

            let first_selected_option_text = first_selected_option
                .map(|option| option.displayed_label())
                .unwrap_or_default();

            // Replace newlines with whitespace, then collapse and trim whitespace
            itertools::join(first_selected_option_text.str().split_whitespace(), " ")
        } else if selected_options_count == 0 && !self.Multiple() {
            // local patch: "0 selected" upstream, in a menu with nothing in it too.
            String::new()
        } else {
            format!("{selected_options_count} selected")
        };

        shadow_tree
            .selected_option
            .upcast::<CharacterData>()
            .SetData(
                cx,
                // local patch: an invisible character for no text, or there would be no
                // line and so no baseline.
                match displayed_text.trim() {
                    "" => "\u{200B}".into(),
                    text => text.into(),
                },
            );
    }

    pub(crate) fn selected_option<'b>(
        &self,
        no_gc: &'b NoGC,
    ) -> Option<UnrootedDom<'b, HTMLOptionElement>> {
        self.list_of_options(no_gc)
            .find(|opt_elem| opt_elem.Selected())
            .or_else(|| self.list_of_options(no_gc).next())
    }

    pub(crate) fn selected_options<'b>(
        &self,
        no_gc: &'b NoGC,
    ) -> Vec<UnrootedDom<'b, HTMLOptionElement>> {
        self.list_of_options(no_gc)
            .filter(|opt_elem| opt_elem.Selected())
            .collect()
    }

    pub(crate) fn show_menu(&self, cx: &mut JSContext) {
        // Collect list of optgroups and options
        let mut index = 0;
        let mut embedder_option_from_option = |no_gc: &NoGC, option: &HTMLOptionElement| {
            let embedder_option = SelectElementOption {
                id: index,
                label: option.displayed_label().into(),
                is_disabled: option.is_option_disabled(no_gc),
            };
            index += 1;
            embedder_option
        };
        let options = self
            .upcast::<Node>()
            .children()
            .flat_map(|child| {
                if let Some(option) = child.downcast::<HTMLOptionElement>() {
                    return Some(embedder_option_from_option(cx.no_gc(), option).into());
                }

                if let Some(optgroup) = child.downcast::<HTMLOptGroupElement>() {
                    let options = optgroup
                        .upcast::<Node>()
                        .children()
                        .flat_map(DomRoot::downcast::<HTMLOptionElement>)
                        .map(|option| embedder_option_from_option(cx.no_gc(), &option))
                        .collect();
                    let label = optgroup.Label().into();

                    return Some(SelectElementOptionOrOptgroup::Optgroup { label, options });
                }

                None
            })
            .collect();

        let selected_options = self
            .list_of_options(cx.no_gc())
            .enumerate()
            .filter(|(_, option)| option.Selected())
            .map(|(index, _)| index)
            .collect();

        self.owner_document()
            .embedder_controls()
            .show_embedder_control(
                cx,
                ControlElement::Select(Dom::from_ref(self)),
                EmbedderControlRequest::SelectElement(SelectElementRequest {
                    options,
                    selected_options,
                    allow_select_multiple: self.Multiple(),
                }),
                None,
            );
        self.upcast::<Element>().set_open_state(cx.no_gc(), true);
    }

    pub(crate) fn handle_embedder_response(&self, cx: &mut JSContext, selected_values: Vec<usize>) {
        self.upcast::<Element>().set_open_state(cx.no_gc(), false);

        let selected_values = if self.Multiple() {
            selected_values
        } else {
            selected_values.into_iter().take(1).collect()
        };

        let mut selection_did_change = false;
        for (index, option) in self.list_of_options(cx.no_gc()).enumerate() {
            let should_be_selected = selected_values.contains(&index);
            let option_selected_did_change = option.Selected() != should_be_selected;

            if option_selected_did_change {
                selection_did_change = true;
            }

            option.set_selectedness(cx.no_gc(), should_be_selected);

            if option_selected_did_change {
                option.set_dirtiness(true);
            }
        }

        if selection_did_change {
            self.update_shadow_tree(cx);
            self.send_update_notifications();
        }
    }

    fn multiple_attribute_mutated(&self, cx: &mut JSContext, mutation: AttributeMutation) {
        if mutation.is_removal() {
            let mut first_enabled: Option<DomRoot<HTMLOptionElement>> = None;
            let mut first_selected: Option<DomRoot<HTMLOptionElement>> = None;

            for option in self.list_of_options(cx.no_gc()) {
                if first_selected.is_none() && option.Selected() {
                    first_selected = Some(DomRoot::from_ref(&option));
                }
                option.set_selectedness(cx.no_gc(), false);
                if first_enabled.is_none() && !option.is_option_disabled(cx.no_gc()) {
                    first_enabled = Some(DomRoot::from_ref(&option));
                }
            }

            if let Some(first_selected) = first_selected {
                first_selected.set_selectedness(cx.no_gc(), true);
            } else if self.display_size() == 1 &&
                let Some(first_enabled) = first_enabled
            {
                first_enabled.set_selectedness(cx.no_gc(), true);
            }
        }
        // local patch: with the attribute the menu becomes a list.
        self.update_shadow_tree(cx);
    }

    /// <https://html.spec.whatwg.org/multipage/#send-select-update-notifications>
    fn send_update_notifications(&self) {
        // > When the user agent is to send select update notifications, queue an element task on the
        // > user interaction task source given the select element to run these steps:
        let this = Trusted::new(self);
        self.owner_global()
            .task_manager()
            .user_interaction_task_source()
            .queue(task!(send_select_update_notification: move |cx| {
                let this = this.root();

                // Step 1. Set the select element's user validity to true.
                this.set_user_validity(cx.no_gc(), true);

                // Step 2. Fire an event named input at the select element, with the bubbles and composed
                // attributes initialized to true.
                this.upcast::<EventTarget>()
                    .fire_event_with_params(
                        cx,
                        atom!("input"),
                        EventBubbles::Bubbles,
                        EventCancelable::NotCancelable,
                        EventComposed::Composed,
                    );

                // Step 3. Fire an event named change at the select element, with the bubbles attribute initialized
                // to true.
                this.upcast::<EventTarget>()
                    .fire_bubbling_event(cx, atom!("change"));
            }));
    }

    fn may_have_embedder_control(&self) -> bool {
        !self.is_form_element_disabled()
    }

    /// <https://html.spec.whatwg.org/multipage/#select-enabled-selectedcontent>
    pub(crate) fn get_enabled_selectedcontent(&self) -> Option<DomRoot<Element>> {
        // Step 1. If select has the multiple attribute, then return null.
        if self.Multiple() {
            return None;
        }

        // Step 2. Let selectedcontent be the first selectedcontent element descendant
        // of select in tree order if any such element exists; otherwise return null.
        // TODO: Step 3. If selectedcontent's disabled is true, then return null.
        // NOTE: We don't actually implement selectedcontent yet
        // Step 4. Return selectedcontent.
        self.upcast::<Node>()
            .traverse_preorder(ShadowIncluding::No)
            .skip(1)
            .filter_map(DomRoot::downcast::<Element>)
            .find(|element| element.local_name() == &local_name!("selectedcontent"))
    }

    /// <https://html.spec.whatwg.org/multipage/#update-a-select's-descendant-selectedcontent-elements>
    pub(crate) fn update_a_selects_descendant_selectedcontent_elements(&self, cx: &mut JSContext) {
        // Step 1. If select has the multiple attribute, then return.
        if self.Multiple() {
            return;
        }

        // Step 2. Let descendantSelectedcontents be a list of select's descendants, in tree order,
        // that are selectedcontent elements whose disabled is false.
        let descendant_selected_contents = self.get_enabled_selectedcontent();

        // Step 3. For each selectedcontent of descendantSelectedcontents: update a selectedcontent
        // given select and selectedcontent.
        //
        // Note: This is a bit different than the specification, because we do not yet support
        // `selectedcontent`.
        if let Some(selected_content) = descendant_selected_contents {
            self.update_a_selected_content(cx, &selected_content);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#update-a-selectedcontent>
    fn update_a_selected_content(&self, cx: &mut JSContext, selected_content: &Element) {
        // Step 1. If selectedcontent's disabled is true, then return.
        // TODO: We do not yet calculate the selectedcontent's disabledness and it is
        // different than the form control disabled state.

        // Step 2. Let option be the first option in select's list of options whose selectedness is
        // true, if any such option exists; otherwise null.
        let option = self
            .list_of_options(cx.no_gc())
            .find(|option| option.Selected())
            .map(|option| option.as_rooted());

        match option {
            None => {
                // Step 3. If option is null, then clear a selectedcontent given selectedcontent.
                // This is <https://html.spec.whatwg.org/multipage/#clear-a-selectedcontent>
                // Step 1. Replace all with null within selectedcontent.
                Node::replace_all(cx, None, selected_content.upcast());
            },
            Some(option) => {
                // Step 4. Otherwise, clone an option into a selectedcontent given option and
                // selectedcontent.
                option.clone_an_option_into_selectedcontent(cx, selected_content);
            },
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#concept-fe-disabled>
    /// <https://html.spec.whatwg.org/multipage/#concept-element-disabled>
    pub(crate) fn is_form_element_disabled(&self) -> bool {
        // For select elements, the form element disabled concept is aligned with the disabled state.
        self.upcast::<Element>()
            .state()
            .contains(ElementState::DISABLED)
    }
}

impl HTMLSelectElementMethods<crate::DomTypeHolder> for HTMLSelectElement {
    /// <https://html.spec.whatwg.org/multipage/#dom-select-add>
    fn Add(
        &self,
        cx: &mut JSContext,
        element: HTMLOptionElementOrHTMLOptGroupElement,
        before: Option<HTMLElementOrLong>,
    ) -> ErrorResult {
        self.Options(cx).Add(cx, element, before)
    }

    // https://html.spec.whatwg.org/multipage/#dom-fe-disabled
    make_bool_getter!(Disabled, "disabled");

    // https://html.spec.whatwg.org/multipage/#dom-fe-disabled
    make_bool_setter!(SetDisabled, "disabled");

    /// <https://html.spec.whatwg.org/multipage/#dom-fae-form>
    fn GetForm(&self) -> Option<DomRoot<HTMLFormElement>> {
        self.form_owner()
    }

    // https://html.spec.whatwg.org/multipage/#dom-select-multiple
    make_bool_getter!(Multiple, "multiple");

    // https://html.spec.whatwg.org/multipage/#dom-select-multiple
    make_bool_setter!(SetMultiple, "multiple");

    // https://html.spec.whatwg.org/multipage/#dom-fe-name
    make_getter!(Name, "name");

    // https://html.spec.whatwg.org/multipage/#dom-fe-name
    make_atomic_setter!(SetName, "name");

    // https://html.spec.whatwg.org/multipage/#dom-select-required
    make_bool_getter!(Required, "required");

    // https://html.spec.whatwg.org/multipage/#dom-select-required
    make_bool_setter!(SetRequired, "required");

    // https://html.spec.whatwg.org/multipage/#dom-select-size
    make_uint_getter!(Size, "size", DEFAULT_SELECT_SIZE);

    // https://html.spec.whatwg.org/multipage/#dom-select-size
    make_uint_setter!(SetSize, "size", DEFAULT_SELECT_SIZE);

    /// <https://html.spec.whatwg.org/multipage/#dom-select-type>
    fn Type(&self) -> DOMString {
        DOMString::from(if self.Multiple() {
            "select-multiple"
        } else {
            "select-one"
        })
    }

    // https://html.spec.whatwg.org/multipage/#dom-lfe-labels
    make_labels_getter!(Labels, labels_node_list);

    /// <https://html.spec.whatwg.org/multipage/#dom-select-options>
    fn Options(&self, cx: &mut JSContext) -> DomRoot<HTMLOptionsCollection> {
        self.options.or_init(|| {
            let window = self.owner_window();
            HTMLOptionsCollection::new(cx, &window, self, Box::new(OptionsFilter))
        })
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-selectedoptions>
    fn SelectedOptions(&self, cx: &mut JSContext) -> DomRoot<HTMLCollection> {
        self.selected_options.or_init(|| {
            let window = self.owner_window();
            HTMLCollection::new_with_source(
                cx,
                &window,
                self.upcast(),
                Box::new(SelectedOptionsSource),
            )
        })
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-length>
    fn Length(&self, cx: &mut JSContext) -> u32 {
        self.Options(cx).Length(cx)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-length>
    fn SetLength(&self, cx: &mut JSContext, length: u32) {
        self.Options(cx).SetLength(cx, length)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-item>
    fn Item(&self, cx: &mut JSContext, index: u32) -> Option<DomRoot<Element>> {
        self.Options(cx).upcast().Item(cx, index)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-item>
    fn IndexedGetter(&self, cx: &mut JSContext, index: u32) -> Option<DomRoot<Element>> {
        self.Options(cx).IndexedGetter(cx, index)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-setter>
    fn IndexedSetter(
        &self,
        cx: &mut JSContext,
        index: u32,
        value: Option<&HTMLOptionElement>,
    ) -> ErrorResult {
        self.Options(cx).IndexedSetter(cx, index, value)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-nameditem>
    fn NamedItem(&self, cx: &mut JSContext, name: DOMString) -> Option<DomRoot<HTMLOptionElement>> {
        self.Options(cx)
            .NamedGetter(cx, name)
            .and_then(DomRoot::downcast::<HTMLOptionElement>)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-remove>
    fn Remove_(&self, cx: &mut JSContext, index: i32) {
        self.Options(cx).Remove(cx, index)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-remove>
    fn Remove(&self, cx: &mut JSContext) {
        self.upcast::<Element>().Remove(cx)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-value>
    fn Value(&self, cx: &JSContext) -> DOMString {
        self.list_of_options(cx.no_gc())
            .find(|opt_elem| opt_elem.Selected())
            .map(|opt_elem| opt_elem.Value())
            .unwrap_or_default()
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-value>
    fn SetValue(&self, cx: &mut JSContext, value: DOMString) {
        let mut opt_iter = self.list_of_options(cx.no_gc());
        // Reset until we find an <option> with a matching value
        for opt in opt_iter.by_ref() {
            if opt.Value() == value {
                opt.set_selectedness(cx.no_gc(), true);
                opt.set_dirtiness(true);
                break;
            }
            opt.set_selectedness(cx.no_gc(), false);
        }
        // Reset remaining <option> elements
        for opt in opt_iter {
            opt.set_selectedness(cx.no_gc(), false);
        }

        self.update_related_validity_states(cx);
        self.update_shadow_tree(cx);
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-selectedindex>
    fn SelectedIndex(&self, cx: &JSContext) -> i32 {
        self.list_of_options(cx.no_gc())
            .enumerate()
            .filter(|(_, opt_elem)| opt_elem.Selected())
            .map(|(i, _)| i as i32)
            .next()
            .unwrap_or(-1)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-selectedindex>
    fn SetSelectedIndex(&self, cx: &mut JSContext, index: i32) {
        let mut selection_did_change = false;

        {
            let mut opt_iter = self.list_of_options(cx.no_gc());
            for opt in opt_iter.by_ref().take(index as usize) {
                selection_did_change |= opt.Selected();
                opt.set_selectedness(cx.no_gc(), false);
            }
            if let Some(selected_option) = opt_iter.next() {
                selection_did_change |= !selected_option.Selected();
                selected_option.set_selectedness(cx.no_gc(), true);
                selected_option.set_dirtiness(true);

                // Reset remaining <option> elements
                for opt in opt_iter {
                    selection_did_change |= opt.Selected();
                    opt.set_selectedness(cx.no_gc(), false);
                }
            }
        }

        if selection_did_change {
            self.update_shadow_tree(cx);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-cva-willvalidate>
    fn WillValidate(&self, no_gc: &NoGC) -> bool {
        self.is_instance_validatable(no_gc)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-cva-validity>
    fn Validity(&self, cx: &mut JSContext) -> DomRoot<ValidityState> {
        self.validity_state(cx)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-cva-checkvalidity>
    fn CheckValidity(&self, cx: &mut JSContext) -> bool {
        self.check_validity(cx)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-cva-reportvalidity>
    fn ReportValidity(&self, cx: &mut JSContext) -> bool {
        self.report_validity(cx)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-cva-validationmessage>
    fn ValidationMessage(&self, cx: &mut JSContext) -> DOMString {
        self.validation_message(cx)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-cva-setcustomvalidity>
    fn SetCustomValidity(&self, cx: &mut JSContext, error: DOMString) {
        self.validity_state(cx).set_custom_error_message(cx, error);
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-select-showpicker>
    /// local patch.
    fn ShowPicker(&self, cx: &mut JSContext) -> ErrorResult {
        if self.Disabled() {
            return Err(Error::InvalidState(None));
        }
        let document = self.owner_document();
        if Some(document.origin().immutable()) != document.top_level_origin().as_ref() {
            return Err(Error::Security(None));
        }
        if !self.owner_window().has_transient_activation() {
            return Err(Error::NotAllowed(None));
        }
        if !self.upcast::<Node>().is_being_rendered(None) {
            return Err(Error::NotSupported(None));
        }
        // One that shows its options as a list has no menu.
        if !self.is_list() {
            self.show_menu(cx);
        }
        Ok(())
    }
}

impl VirtualMethods for HTMLSelectElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<HTMLElement>() as &dyn VirtualMethods)
    }

    fn attribute_mutated(
        &self,
        cx: &mut js::context::JSContext,
        attr: AttrRef<'_>,
        mutation: AttributeMutation,
    ) {
        let could_have_had_embedder_control = self.may_have_embedder_control();
        self.super_type()
            .unwrap()
            .attribute_mutated(cx, attr, mutation);
        match *attr.local_name() {
            local_name!("multiple") => {
                self.multiple_attribute_mutated(cx, mutation);
            },
            // local patch
            local_name!("size") => self.update_shadow_tree(cx),
            local_name!("required") => {
                self.update_related_validity_states(cx);

                // https://html.spec.whatwg.org/multipage/#selector-required
                // > The :required pseudo-class must match any element falling into one of the following categories:
                // > - select elements that have a required attribute
                let element = self.upcast::<Element>();
                let required = matches!(mutation, AttributeMutation::Set(_));
                element.set_state(cx.no_gc(), ElementState::REQUIRED, required);

                // https://html.spec.whatwg.org/multipage/#selector-optional
                // > The :optional pseudo-class must match any element falling into one of the following categories:
                // > - select elements that do not have a required attribute
                element.set_state(cx.no_gc(), ElementState::OPTIONAL_, !required);
            },
            local_name!("form") => {
                self.form_attribute_mutated(cx, mutation);
            },
            local_name!("disabled") => {
                // Only invalidate when the disabled attribute got added or removed, changing the
                // value does not affect the disabledness.
                if !matches!(mutation, AttributeMutation::Set(Some(_))) {
                    // Invalidate optgroup and option elements whose nearest ancestor select
                    // disabledness might have changed
                    self.upcast::<Element>()
                        .invalidate_descendants_disabled_state(cx);
                    self.update_related_validity_states(cx);
                }
            },
            _ => {},
        }
        if could_have_had_embedder_control && !self.may_have_embedder_control() {
            self.owner_document()
                .embedder_controls()
                .hide_embedder_control_for_element(self.upcast());
        }
    }

    fn unbind_from_tree(&self, cx: &mut JSContext, context: &UnbindContext) {
        self.super_type().unwrap().unbind_from_tree(cx, context);
        self.owner_document_unrooted(cx.no_gc())
            .embedder_controls()
            .hide_embedder_control_for_element(self.upcast());
    }

    fn children_changed(&self, cx: &mut JSContext, mutation: &ChildrenMutation) {
        if let Some(s) = self.super_type() {
            s.children_changed(cx, mutation);
        }

        self.update_shadow_tree(cx);
    }

    /// local patch: with no option too, it has a line and an arrow; and what was
    /// asked of another document is asked again of this one.
    fn bind_to_tree(&self, cx: &mut JSContext, context: &BindContext) {
        self.super_type().unwrap().bind_to_tree(cx, context);
        self.are_labels_stale.set(false);
        self.labels_changed(cx.no_gc());
    }

    fn parse_plain_attribute(&self, local_name: &LocalName, value: DOMString) -> AttrValue {
        match *local_name {
            local_name!("size") => AttrValue::from_u32(value.into(), DEFAULT_SELECT_SIZE),
            _ => self
                .super_type()
                .unwrap()
                .parse_plain_attribute(local_name, value),
        }
    }

    fn handle_event(&self, cx: &mut js::context::JSContext, event: &Event) {
        self.super_type().unwrap().handle_event(cx, event);
        // local patch: only when the focus leaves. Upstream closed the menu when it arrived
        // too, just after the click that opens it, and the first choice was lost.
        if let Some(event) = event.downcast::<FocusEvent>() &&
            *event.upcast::<Event>().type_() == *"focusout"
        {
            self.owner_document()
                .embedder_controls()
                .hide_embedder_control_for_element(self.upcast());
        }

        // local patch: an open list has no menu to show.
        if self.is_list() {
            if let Some(event) = event.downcast::<KeyboardEvent>() {
                self.handle_key_in_list(cx, event);
            }
            return;
        }

        // https://html.spec.whatwg.org/multipage/#select-open-picker
        if event.IsTrusted() &&
            !self
                .upcast::<HTMLElement>()
                .is_form_element_disabled(cx.no_gc()) &&
            let Some(mouse_event) = event.downcast::<MouseEvent>() &&
            mouse_event.button() == MouseButton::Primary &&
            *event.type_() == *"mousedown"
        {
            self.show_menu(cx);
        }
    }
}

impl FormControl for HTMLSelectElement {
    fn form_owner(&self) -> Option<DomRoot<HTMLFormElement>> {
        self.form_owner.get()
    }

    fn set_form_owner(&self, _cx: &mut JSContext, form: Option<&HTMLFormElement>) {
        self.form_owner.set(form);
    }

    fn to_html_element(&self) -> &HTMLElement {
        self.upcast::<HTMLElement>()
    }
}

impl Validatable for HTMLSelectElement {
    fn as_element(&self) -> &Element {
        self.upcast()
    }

    fn validity_state(&self, cx: &mut JSContext) -> DomRoot<ValidityState> {
        self.validity_state
            .or_init(|| ValidityState::new(cx, &self.owner_window(), self.upcast()))
    }

    fn satisfies_constraints(&self) -> bool {
        let Some(validity_state) = self.validity_state.get() else {
            return true;
        };
        validity_state.invalid_flags().is_empty()
    }

    fn is_instance_validatable(&self, no_gc: &NoGC) -> bool {
        // https://html.spec.whatwg.org/multipage/#enabling-and-disabling-form-controls%3A-the-disabled-attribute%3Abarred-from-constraint-validation
        // https://html.spec.whatwg.org/multipage/#the-datalist-element%3Abarred-from-constraint-validation
        !self.is_form_element_disabled() && !is_barred_by_datalist_ancestor(no_gc, self.upcast())
    }

    fn perform_validation(
        &self,
        cx: &mut JSContext,
        validate_flags: ValidationFlags,
    ) -> ValidationFlags {
        let mut failed_flags = ValidationFlags::empty();

        // https://html.spec.whatwg.org/multipage/#suffering-from-being-missing
        // https://html.spec.whatwg.org/multipage/#the-select-element%3Asuffering-from-being-missing
        if validate_flags.contains(ValidationFlags::VALUE_MISSING) && self.Required() {
            let placeholder = self.get_placeholder_label_option(cx.no_gc());
            let is_value_missing = !self.list_of_options(cx.no_gc()).any(|e| {
                e.Selected() &&
                    placeholder
                        .as_ref()
                        .map(|placeholder| **placeholder != **e)
                        .unwrap_or(true)
            });
            failed_flags.set(ValidationFlags::VALUE_MISSING, is_value_missing);
        }

        failed_flags
    }
}

/// Implements Step 3.2 of <https://html.spec.whatwg.org/multipage/#concept-select-option-list>.
fn skip_descendants_for_list_of_options(no_gc: &NoGC, node: &Node) -> bool {
    // Step 3.2. If any of the following conditions are true:
    //   - node is a select element;
    //   - node is an hr element;
    //   - node is an option element;
    //   - node is a datalist element;
    if node.is::<HTMLSelectElement>() ||
        node.is::<HTMLHRElement>() ||
        node.is::<HTMLOptionElement>() ||
        node.is::<HTMLDataListElement>()
    {
        return true;
    }

    //   - node is an optgroup element and node has an ancestor optgroup in between itself
    //     and select,
    //
    // We shouldn't recurse into them because of the check above and `select` here is the
    // originating select element of this call.
    if node.is::<HTMLOptGroupElement>() &&
        has_ancestor_optgroup_between_self_and_select(no_gc, node)
    {
        return true;
    }

    false
}

fn has_ancestor_optgroup_between_self_and_select(no_gc: &NoGC, node: &Node) -> bool {
    for ancestor in node.ancestors_unrooted(no_gc) {
        if ancestor.is::<HTMLSelectElement>() {
            return false;
        }
        if ancestor.is::<HTMLOptGroupElement>() {
            return true;
        }
    }
    false
}
