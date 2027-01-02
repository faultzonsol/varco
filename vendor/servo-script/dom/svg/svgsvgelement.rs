/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use atomic_refcell::AtomicRefCell;
use base64::Engine as _;
use cssparser::Parser;
use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix, local_name, ns};
use js::context::{JSContext, NoGC};
use js::rust::HandleObject;
use layout_api::{BoxAreaType, SVGElementData};
use script_bindings::num::Finite;
use net_traits::image_cache::ImageCacheResult;
use net_traits::request::RequestId;
use net_traits::smil::MovingDrawing;
use net_traits::{
    FetchMetadata, FetchResponseMsg, Metadata, ResourceFetchTiming, ResourceTimingType,
};
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_url::ServoUrl;
use style::attr::{AttrValue, parse_double};
use style::parser::ParserContext;
use style::properties::{LonghandId, PropertyDeclarationId};
use style::str::char_is_whitespace;
use style::stylesheets::Origin;
use style::values::specified::LengthPercentage;
use style_traits::ParsingMode;
use stylo_atoms::Atom;
use uuid::Uuid;
use xml5ever::serialize::TraversalScope;

use crate::dom::bindings::codegen::Bindings::DOMMatrixBinding::DOMMatrix2DInit;
use crate::dom::bindings::codegen::Bindings::DocumentBinding::DocumentMethods;
use crate::dom::bindings::codegen::Bindings::DocumentFragmentBinding::DocumentFragmentMethods;
use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::codegen::Bindings::SVGSVGElementBinding::SVGSVGElementMethods;
use crate::dom::bindings::codegen::Bindings::SelectionBinding::SelectionMethods;
use crate::dom::bindings::codegen::Bindings::ShadowRootBinding::ShadowRootMethods;
use crate::dom::bindings::error::Fallible;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{DomRoot, LayoutDom, MutNullableDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::characterdata::CharacterData;
use crate::dom::console::Console;
use crate::dom::document::Document;
use crate::dom::documentfragment::DocumentFragment;
use crate::dom::element::attributes::storage::AttrRef;
use crate::dom::element::{AttributeMutation, Element};
use crate::dom::geometry::dommatrix::DOMMatrix;
use crate::dom::geometry::dompoint::DOMPoint;
use crate::dom::geometry::dompointreadonly::DOMPointReadOnly;
use crate::dom::geometry::domrect::DOMRect;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::node::{
    BindContext, ChildrenMutation, CloneChildrenFlag, Node, NodeDamage, NodeTraits, UnbindContext,
};
use crate::dom::svg::external_documents::external_svg;
use crate::dom::svg::hit_test;
use crate::dom::svg::svgaelement::SVGAElement;
use crate::dom::svg::svganimationelement::SVGAnimationElement;
use crate::dom::svg::svgdata::{
    SVGAngle, SVGLength, SVGNumber, SVGTransform, svg_attributes,
};
use crate::dom::svg::svgelements::SVGForeignObjectElement;
use crate::dom::svg::svggraphicselement::SVGGraphicsElement;
use crate::dom::svg::svgrectelement::SVGRectElement;
use crate::dom::svg::svgtextcontentelement::SVGTextContentElement;
use crate::dom::svg::svgtextelement::SVGTextElement;
use crate::dom::text::Text;

/// local patch: what the id begins with that an element without one has in a copy; its place
/// in the `<svg>` follows.
const GIVEN_ID: &str = "engine-measure-";

/// local patch: of a `<text>`, the element that has the character with so many before it, blanks
/// aside. usvg keeps no `<a>` or `<tspan>` in a text.
fn element_with_character(text: DomRoot<Element>, mut before: usize) -> DomRoot<Element> {
    for node in text.upcast::<Node>().traverse_preorder(ShadowIncluding::No) {
        let Some(characters) = node.downcast::<CharacterData>() else {
            continue;
        };
        let Some(parent) = node.GetParentNode().and_then(DomRoot::downcast::<Element>) else {
            continue;
        };
        // (A `<title>` in it is not drawn.)
        if !node.is::<Text>() ||
            !(parent.is::<SVGTextContentElement>() || parent.is::<SVGAElement>())
        {
            continue;
        }
        let has = characters.data().chars().filter(|c| !c.is_whitespace()).count();
        if before < has {
            return parent;
        }
        before -= has;
    }
    text
}

#[dom_struct]
pub(crate) struct SVGSVGElement {
    svggraphicselement: SVGGraphicsElement,
    #[no_trace]
    uuid: Uuid,
    viewbox_ratio: Cell<Option<f32>>,
    // The XML source of subtree rooted at this SVG element, serialized into
    // a base64 encoded `data:` url. This is cached to avoid recomputation
    // on each layout and must be invalidated when the subtree changes.
    #[no_trace]
    cached_serialized_data_url: AtomicRefCell<Option<Result<ServoUrl, ()>>>,
    /// local patch: the cached copy took values from the page's
    /// CSS ([`Self::resolve_page_styles`]), so a new theme redoes it.
    uses_page_styles: std::cell::Cell<bool>,
    /// local patch: the copy usvg laid out for getBBox() and the
    /// text measures, keyed by a hash of the XML it was made from.
    #[no_trace]
    #[ignore_malloc_size_of = "usvg tree"]
    measured: std::cell::RefCell<Option<(u64, std::rc::Rc<resvg::usvg::Tree>)>>,
    /// local patch: the copy that says what is at a point of it
    /// ([`Self::element_at`]) and its size; no copy, when nothing in it is a link.
    #[no_trace]
    #[ignore_malloc_size_of = "usvg tree"]
    pointed: std::cell::RefCell<Option<((f32, f32), Option<std::rc::Rc<resvg::usvg::Tree>>)>>,
    /// local patch: the files its copy takes elements from
    /// ([`external_svg`]), so that it is made again when one arrives.
    #[no_trace]
    files: std::cell::RefCell<Vec<ServoUrl>>,
    /// local patch: the styles its copy was made with
    /// ([`Self::styles_of_copy`]).
    copied_styles: Cell<u64>,
    /// local patch: the clip paths that the page's CSS draws
    /// (`clip-path: path(…)`), which its copy refers to.
    drawn_clip_paths: std::cell::RefCell<String>,
    /// local patch.
    current_translate: MutNullableDom<DOMPointReadOnly>,
    /// local patch: its copy, when `<animate>` and the like move something in it.
    #[no_trace]
    #[ignore_malloc_size_of = "about as large as the copy"]
    moving: std::cell::RefCell<Option<MovingDrawing>>,
    /// local patch: when something in it moves again, in its own time.
    moves_at: Cell<Option<f64>>,
    /// local patch: when its time began, in that of the page, and where it was stopped.
    started_at: Cell<f64>,
    paused_at: Cell<Option<f64>>,
    /// local patch: whether anybody sees it.
    is_seen: Cell<bool>,
}

impl SVGSVGElement {
    fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGSVGElement {
        SVGSVGElement {
            svggraphicselement: SVGGraphicsElement::new_inherited(local_name, prefix, document),
            uuid: Uuid::new_v4(),
            viewbox_ratio: Default::default(),
            cached_serialized_data_url: Default::default(),
            uses_page_styles: Default::default(),
            measured: Default::default(),
            pointed: Default::default(),
            files: Default::default(),
            copied_styles: Default::default(),
            drawn_clip_paths: Default::default(),
            current_translate: Default::default(),
            moving: Default::default(),
            moves_at: Default::default(),
            started_at: Default::default(),
            paused_at: Default::default(),
            is_seen: Cell::new(true),
        }
    }

    #[cfg_attr(crown, allow(crown::unrooted_must_root))]
    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<SVGSVGElement> {
        Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(SVGSVGElement::new_inherited(local_name, prefix, document)),
            document,
            proto,
        )
    }

    /// local patch: layout asks for a copy, for want of one or because
    /// something in this `<svg>` was styled again (an icon with its button's
    /// color, pointed at). Whether there is a new one.
    pub(crate) fn update_copy(&self, cx: &mut JSContext) -> bool {
        let styles = self.styles_of_copy();
        let old = self.cached_serialized_data_url.borrow().clone();
        if old.is_some() && self.copied_styles.get() == styles {
            return false;
        }
        self.serialize_and_cache_subtree(cx);
        self.copied_styles.set(styles);
        self.has_other_copy(old)
    }

    /// Whether its copy is another one than this, which is forgotten.
    fn has_other_copy(&self, old: Option<Result<ServoUrl, ()>>) -> bool {
        let new = self.cached_serialized_data_url.borrow().clone();
        if old == new {
            return false;
        }
        if let Some(Ok(url)) = old {
            let window = self.owner_window();
            window.layout_mut().remove_cached_image(&url);
            window
                .image_cache()
                .evict_completed_image(&url, window.origin().immutable(), &None);
        }
        true
    }

    /// local patch: the time of what `<animate>` and the like move in it, in seconds.
    pub(crate) fn time(&self) -> f64 {
        self.paused_at.get().unwrap_or_else(|| {
            let now = self.owner_document().current_animation_timeline_value();
            (now - self.started_at.get()).max(0.)
        })
    }

    /// local patch: the same for a script. With nothing that moves no frame brings the time on:
    /// what it began then would be halfway already.
    pub(crate) fn time_of_now(&self) -> f64 {
        self.owner_document().bring_time_on();
        self.time()
    }

    /// local patch: whether this one may still move, and so is in the document's list.
    pub(crate) fn has_moving_parts(&self) -> bool {
        self.moving.borrow().is_some()
    }

    /// local patch: when something in it moves again, in the time of the page.
    pub(crate) fn next_move(&self) -> Option<f64> {
        if self.paused_at.get().is_some() || !self.is_seen.get() {
            return None;
        }
        Some(self.started_at.get() + self.moves_at.get()?)
    }

    /// local patch. Returns whether it was not seen before, and now is.
    pub(crate) fn set_seen(&self, is_seen: bool) -> bool {
        !self.is_seen.replace(is_seen) && is_seen
    }

    /// local patch: draws it as it is now, if it is another than before.
    pub(crate) fn move_on(&self, cx: &mut JSContext, was_moved: bool) {
        let time = self.time();
        if !was_moved &&
            (!self.is_seen.get() || self.moves_at.get().is_none_or(|next| next > time))
        {
            return;
        }
        // Without a copy there will be one.
        let Some(old) = self.cached_serialized_data_url.borrow().clone() else {
            return;
        };
        let Some(source) = self.source_at(time) else {
            return;
        };
        self.set_copy(&source);
        if self.has_other_copy(Some(old)) {
            self.load_copy();
            self.upcast::<Node>().dirty(cx.no_gc(), NodeDamage::Other);
        }
    }

    fn source_at(&self, time: f64) -> Option<String> {
        let mut moving = self.moving.borrow_mut();
        let moving = moving.as_mut()?;
        let source = moving.at(time);
        self.moves_at.set(moving.moves_after(time));
        Some(source)
    }

    /// local patch: when this one of its elements began, if it is going.
    pub(crate) fn began(&self, cx: &mut JSContext, animation: &SVGAnimationElement) -> Option<f64> {
        if self.cached_serialized_data_url.borrow().is_none() {
            self.serialize_and_cache_subtree(cx);
        }
        self.source_at(self.time())?;
        let order = self
            .upcast::<Node>()
            .traverse_preorder(ShadowIncluding::No)
            .filter_map(DomRoot::downcast::<SVGAnimationElement>)
            .position(|other| &*other == animation)?;
        self.moving.borrow().as_ref()?.began(order)
    }

    /// local patch: an attribute of something in it was changed.
    pub(crate) fn has_other_parts(&self, no_gc: &NoGC) {
        self.invalidate_cached_serialized_subtree_and_rasterization_result(no_gc);
    }

    fn outermost(&self) -> DomRoot<SVGSVGElement> {
        let outermost = self.upcast::<SVGGraphicsElement>().outermost_svg();
        outermost.unwrap_or_else(|| DomRoot::from_ref(self))
    }

    /// Have the image cache read the copy now, as if it had been fetched: the
    /// layout that is about to be done again finds it there.
    pub(crate) fn load_copy(&self) {
        let Some(Ok(url)) = self.cached_serialized_data_url.borrow().clone() else {
            return;
        };
        let Some(source) = url
            .as_str()
            .split_once(";base64,")
            .and_then(|(_, source)| base64::engine::general_purpose::STANDARD.decode(source).ok())
        else {
            return;
        };
        let window = self.owner_window();
        let image_cache = window.image_cache();
        let ImageCacheResult::ReadyForRequest(id) =
            image_cache.get_cached_image_status(url.clone(), window.origin().immutable(), None)
        else {
            return;
        };
        let mut metadata = Metadata::default(url);
        metadata.set_content_type(Some(&mime::IMAGE_SVG));
        let request = RequestId::default();
        for message in [
            FetchResponseMsg::ProcessResponse(request, Ok(FetchMetadata::Unfiltered(metadata))),
            FetchResponseMsg::ProcessResponseChunk(request, source.into()),
            FetchResponseMsg::ProcessResponseEOF(
                request,
                Ok(()),
                ResourceFetchTiming::new(ResourceTimingType::None),
            ),
        ] {
            image_cache.notify_pending_response(id, message);
        }
    }

    /// The styles the copy takes from: those of its elements by their
    /// address, as an element styled again has new ones, and its own by what
    /// it hands down, since asking for a layout styles it again.
    fn styles_of_copy(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for (index, node) in self
            .upcast::<Node>()
            .traverse_preorder(ShadowIncluding::No)
            .enumerate()
        {
            let Some(style) = node
                .downcast::<Element>()
                .and_then(|element| element.style_without_reflow())
            else {
                continue;
            };
            if index == 0 {
                srgb(style.get_inherited_text().get_color()).hash(&mut hasher);
                painting(&style, false).hash(&mut hasher);
            } else {
                (&*style as *const style::properties::ComputedValues as usize).hash(&mut hasher);
            }
        }
        if self.viewbox_ratio.get().is_none() {
            let area = self.upcast::<Node>().padding_box_without_reflow();
            area.map(|area| (area.size.width.0, area.size.height.0))
                .hash(&mut hasher);
        }
        hasher.finish()
    }

    fn serialize_and_cache_subtree(&self, cx: &mut js::context::JSContext) {
        let document_fragment = self.owner_document().CreateDocumentFragment(cx);
        let cloned_node = Node::clone(
            cx,
            self.upcast(),
            None,
            CloneChildrenFlag::CloneChildren,
            None,
        );
        if document_fragment
            .upcast::<Node>()
            .AppendChild(cx, &cloned_node)
            .is_err()
        {
            error!("Unable to clone SVG tree");
            *self.cached_serialized_data_url.borrow_mut() = Some(Err(()));
            return;
        }

        self.uses_page_styles
            .set(self.resolve_page_styles(cx, self.upcast(), &cloned_node, false));
        self.fit_to_box(cx, &cloned_node);
        // local patch
        SVGAnimationElement::write_times(cx, self.upcast(), &cloned_node);
        let Some(xml_source) = self.xml_with_references(cx, &cloned_node) else {
            *self.cached_serialized_data_url.borrow_mut() = Some(Err(()));
            return;
        };

        // local patch: with `<animate>` and the like, as it is now.
        *self.moving.borrow_mut() = MovingDrawing::new(&xml_source);
        self.moves_at.set(None);
        if self.has_moving_parts() {
            self.owner_document().animation_manager().add_drawing(self);
        }
        let xml_source = self.source_at(self.time()).unwrap_or(xml_source);
        self.set_copy(&xml_source);
    }

    fn set_copy(&self, xml_source: &str) {
        let base64_encoded_source = base64::engine::general_purpose::STANDARD.encode(xml_source);
        let data_url = format!("data:image/svg+xml;base64,{base64_encoded_source}");
        match ServoUrl::parse(&data_url) {
            Ok(url) => *self.cached_serialized_data_url.borrow_mut() = Some(Ok(url)),
            Err(error) => error!("Unable to parse serialized SVG data url: {error}"),
        };
    }

    /// local patch: the tree usvg makes of a copy of this `<svg>`,
    /// as Servo draws it, for what SVG measures (getBBox(), getCTM(),
    /// getComputedTextLength() and the like), and the id `target` has in it
    /// (empty for this element). Every element of the copy without an id
    /// gets one, so that usvg keeps it findable. Firefox and Chrome answer
    /// these from their layout; upstream Servo did not have them, and pages
    /// that measure text with them stopped there.
    pub(crate) fn measured_tree(
        &self,
        cx: &mut JSContext,
        target: &Node,
    ) -> Option<(std::rc::Rc<resvg::usvg::Tree>, String)> {
        self.tree_with_ids(cx, target, None)
    }

    /// local patch: the element of the drawing at this point of its border box, where the
    /// drawing has links: layout knows the `<svg>` alone. `None` between its shapes.
    pub(crate) fn element_at(
        &self,
        cx: &mut JSContext,
        point: euclid::default::Point2D<f32>,
    ) -> Option<DomRoot<Element>> {
        use style::computed_values::pointer_events::T as PointerEvents;

        use crate::dom::bindings::codegen::Bindings::ElementBinding::ElementMethods;

        let root = self.upcast::<Node>();
        let window = self.owner_window();
        let border = window.box_area_query(cx, root, BoxAreaType::Border, true)?;
        let content = window.box_area_query(cx, root, BoxAreaType::Content, true)?;
        let size = (content.size.width.to_f32_px(), content.size.height.to_f32_px());
        let point = (
            point.x - (content.origin.x - border.origin.x).to_f32_px(),
            point.y - (content.origin.y - border.origin.y).to_f32_px(),
        );
        let known = self.pointed.borrow().clone();
        let tree = match known {
            Some((known, tree)) if known == size => tree,
            _ => {
                let has_links = root
                    .traverse_preorder(ShadowIncluding::No)
                    .any(|node| node.is::<SVGAElement>());
                let tree = has_links
                    .then(|| self.tree_with_ids(cx, root, Some(size)))
                    .flatten()
                    .map(|(tree, _)| tree);
                *self.pointed.borrow_mut() = Some((size, tree.clone()));
                tree
            },
        }?;

        // Each id is looked for in the element of the one before: what a `<use>` draws is not
        // in it, and the `<use>` is what is hit.
        let element_of = |ids: &[&str]| {
            let mut found = DomRoot::from_ref(root);
            for id in ids {
                let position = id
                    .strip_prefix(GIVEN_ID)
                    .and_then(|position| position.parse::<usize>().ok());
                let mut nodes = root.traverse_preorder(ShadowIncluding::No);
                let next = match position {
                    Some(position) => nodes.nth(position),
                    None => nodes.find(|node| {
                        found.is_ancestor_of(node) &&
                            node.downcast::<Element>().is_some_and(|element| element.Id().to_string() == **id)
                    }),
                };
                match next {
                    Some(next) if found.is_ancestor_of(&next) => found = next,
                    _ => break,
                }
            }
            DomRoot::downcast::<Element>(found)
        };
        let mut hit = None;
        hit_test::look(tree.root(), point, &mut Vec::new(), &mut |ids, text| {
            let Some(mut element) = element_of(ids) else {
                return false;
            };
            if let Some((text, point)) = text {
                let before = hit_test::characters_before(text, point);
                element = element_with_character(element, before);
            }
            let is_for_pointer = element.style_without_reflow().is_none_or(|style| {
                style.get_inherited_ui().pointer_events != PointerEvents::None
            });
            if is_for_pointer {
                hit = Some(element);
            }
            is_for_pointer
        });
        hit.filter(|element| element.upcast::<Node>() != root)
    }

    fn tree_with_ids(
        &self,
        cx: &mut JSContext,
        target: &Node,
        size: Option<(f32, f32)>,
    ) -> Option<(std::rc::Rc<resvg::usvg::Tree>, String)> {
        use std::hash::{Hash, Hasher};

        use net_traits::image_cache::FontResolver as _;
        use resvg::usvg;

        use crate::dom::bindings::codegen::Bindings::ElementBinding::ElementMethods;

        // Up-to-date styles, which the copy takes its fonts from.
        let _ = self.upcast::<Element>().style(cx);
        let index = self
            .upcast::<Node>()
            .traverse_preorder(ShadowIncluding::No)
            .position(|node| &*node == target)?;
        let document_fragment = self.owner_document().CreateDocumentFragment(cx);
        let cloned_node = Node::clone(
            cx,
            self.upcast(),
            None,
            CloneChildrenFlag::CloneChildren,
            None,
        );
        document_fragment
            .upcast::<Node>()
            .AppendChild(cx, &cloned_node)
            .ok()?;
        self.uses_page_styles
            .set(self.resolve_page_styles(cx, self.upcast(), &cloned_node, false));
        let copies: Vec<DomRoot<Node>> =
            cloned_node.traverse_preorder(ShadowIncluding::No).collect();
        let mut target_id = String::new();
        for (position, copy) in copies.iter().enumerate() {
            let Some(element) = copy.downcast::<Element>() else {
                continue;
            };
            let mut id = element.Id().to_string();
            if id.is_empty() {
                id = format!("{GIVEN_ID}{position}");
                element.SetId(cx, DOMString::from(id.clone()));
            }
            if position == index && position != 0 {
                target_id = id;
            }
        }
        if let Some((width, height)) = size &&
            let Some(copy) = cloned_node.downcast::<Element>()
        {
            // Layout moves the box.
            copy.remove_attribute(cx, &ns!(), &local_name!("transform"));
            for (name, size) in [(local_name!("width"), width), (local_name!("height"), height)] {
                let value = copy.parse_attribute(&ns!(), &name, DOMString::from(size.to_string()));
                copy.set_attribute(cx, &name, value);
            }
        }
        let xml_source = self.xml_with_references(cx, &cloned_node)?;

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        xml_source.hash(&mut hasher);
        let key = hasher.finish();
        if let Some((cached_key, tree)) = &*self.measured.borrow() &&
            *cached_key == key
        {
            return Some((tree.clone(), target_id));
        }

        let resolver = std::sync::Arc::new(crate::event_loop::svg_font::SvgFontResolver::new(
            self.owner_window().font_context(),
        ));
        let fallback = resolver.clone();
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
                resolve_string: Box::new(|_: &str, _: &usvg::Options| None),
            },
            font_resolver: usvg::FontResolver {
                select_font: Box::new(move |font, database| resolver.resolve(font, database)),
                select_fallback: Box::new(move |character, ids, database| {
                    fallback.resolve_fallback(character, ids, database)
                }),
            },
            fontdb: std::sync::Arc::new(usvg::fontdb::Database::new()),
            ..usvg::Options::default()
        };
        let tree = std::rc::Rc::new(usvg::Tree::from_str(&xml_source, &options).ok()?);
        if size.is_none() {
            *self.measured.borrow_mut() = Some((key, tree.clone()));
        }
        Some((tree, target_id))
    }

    /// local patch: the copy handed to resvg carries what the
    /// page's CSS gives its elements, which resvg cannot see. Upstream a
    /// drawing whose colors are variables came out black: `var(--…)` in
    /// `fill`, `stroke`, `stop-color` and `style`, and a class sets its
    /// blend mode. On the copy, each `var()` becomes the value the page
    /// computes for that element (a plain `calc()` of numbers is worked
    /// out), `color` is written where it changes (`currentColor`, which
    /// icons use, was black) and a `mix-blend-mode` other than normal is
    /// written into `style`. The painting CSS rules give (fill,
    /// stroke and the like, by class or selector) goes into `style` too.
    /// `original_root` is this element, or one its copy `refers` to:
    /// that one inherits from the `<use>` it is drawn in, so only what it
    /// sets itself is written on it. Whether anything was written.
    fn resolve_page_styles(
        &self,
        cx: &mut JSContext,
        original_root: &Node,
        cloned_root: &Node,
        referred: bool,
    ) -> bool {
        let originals: Vec<DomRoot<Node>> =
            original_root.traverse_preorder(ShadowIncluding::No).collect();
        let copies: Vec<DomRoot<Node>> =
            cloned_root.traverse_preorder(ShadowIncluding::No).collect();
        if originals.len() != copies.len() {
            return false;
        }
        let key = |node: &Node| node as *const Node as usize;
        let mut colors: std::collections::HashMap<usize, String> = Default::default();
        let mut paints: std::collections::HashMap<usize, Vec<(&'static str, Option<String>)>> =
            Default::default();
        // local patch: the page's font too, for an `<svg>` with text.
        let has_text = originals.iter().any(|node| node.is::<SVGTextElement>());
        let mut fonts: std::collections::HashMap<usize, Vec<String>> = Default::default();
        let mut used = false;
        if referred &&
            let Some(parent) = original_root.GetParentNode() &&
            let Some(style) = parent
                .downcast::<Element>()
                .and_then(|parent| parent.style_without_reflow())
        {
            colors.insert(
                key(&parent),
                srgb(style.get_inherited_text().get_color()),
            );
            paints.insert(key(&parent), painting(&style, referred));
            fonts.insert(key(&parent), font(&style));
        }
        for (original, copy) in originals.iter().zip(&copies) {
            let (Some(original), Some(copy)) =
                (original.downcast::<Element>(), copy.downcast::<Element>())
            else {
                continue;
            };
            // What is not rendered (a gradient's stops in `<defs>`) has no
            // style of its own: its variables are its nearest styled
            // ancestor's, as custom properties inherit.
            let own = original.style_without_reflow();
            let Some(vars) = own.clone().or_else(|| {
                original
                    .upcast::<Node>()
                    .ancestors()
                    .filter_map(DomRoot::downcast::<Element>)
                    .find_map(|e| e.style_without_reflow())
            }) else {
                continue;
            };
            let lookup = |name: &str| -> Option<String> {
                let name = name.strip_prefix("--")?;
                let value = vars.computed_value_to_string(PropertyDeclarationId::Custom(
                    &style::Atom::from(name),
                ));
                (!value.trim().is_empty()).then_some(value)
            };
            let attrs = copy.attrs().borrow();
            let mut changes: Vec<(LocalName, String)> = attrs
                .iter()
                .filter(|attr| *attr.namespace() == ns!())
                .filter_map(|attr| {
                    let value = attr.value();
                    let value: &str = value.as_ref();
                    if !value.contains("var(") {
                        return None;
                    }
                    let resolved = resolve_calc(&substitute_vars(value, &lookup, 0));
                    Some((attr.local_name().clone(), resolved))
                })
                .filter(|(name, _)| !name.chars().any(|c| c.is_ascii_uppercase()))
                .collect();
            drop(attrs);

            let Some(style) = own else {
                used |= !changes.is_empty();
                for (name, value) in changes {
                    let value = copy.parse_attribute(&ns!(), &name, DOMString::from(value));
                    copy.set_attribute(cx, &name, value);
                }
                continue;
            };
            let mut extra = String::new();
            let blend = style
                .computed_value_to_string(PropertyDeclarationId::Longhand(LonghandId::MixBlendMode));
            // what the `<svg>` itself is (not what it passes down) layout paints,
            // as for any box: in the copy too it would count twice.
            let is_root = original.upcast::<Node>() == self.upcast::<Node>();
            if !is_root && !blend.is_empty() && blend != "normal" {
                extra.push_str(&format!("mix-blend-mode:{blend};"));
            }

            // resvg knows no clip path but an element.
            let clip = style
                .computed_value_to_string(PropertyDeclarationId::Longhand(LonghandId::ClipPath));
            if is_root {
                // Layout's too.
            } else if let Some((id, element)) = drawn_clip_path(&clip) {
                extra.push_str(&format!("clip-path:url(#{id});"));
                self.drawn_clip_paths.borrow_mut().push_str(&element);
            } else if let Some((_, id)) = clip.split_once('#') &&
                clip.starts_with("url(") &&
                !copy.has_attribute(&LocalName::from("clip-path"))
            {
                let id = id.trim_end_matches([')', '"', '\'']);
                extra.push_str(&format!("clip-path:url(#{id});"));
            }

            if !is_root &&
                let Some(matrix) = css_transform(&style, self.view_box_size(), || fill_box(copy))
            {
                extra.push_str(&format!("transform:matrix({matrix});transform-origin:0 0;"));
            }

            // In sRGB: resvg reads no `oklch()` or `color()` (as many pages have).
            let color = srgb(style.get_inherited_text().get_color());
            let parent = original.upcast::<Node>().GetParentNode();
            let inherited = parent.as_deref().and_then(|parent| colors.get(&key(parent)));
            if !copy.has_attribute(&local_name!("color")) && inherited != Some(&color) {
                changes.push((local_name!("color"), color.clone()));
            }
            colors.insert(key(original.upcast::<Node>()), color);

            // the painting CSS rules give (a class's `fill`, a
            // `fill: currentColor`), which resvg cannot match. Servo
            // folds the presentation attributes into the computed style, so
            // what it computes is the whole answer: it goes into `style`
            // where resvg would not get it anyway, by inheritance in the copy.
            let values = painting(&style, referred);
            let above = parent.as_deref().and_then(|parent| paints.get(&key(parent)));
            for (i, (name, value)) in values.iter().enumerate() {
                let Some(value) = value else { continue };
                // An attribute with `var()`: Servo drops
                // it as a presentation hint, so its computed value is wrong;
                // the attribute resolved above is the answer.
                if changes.iter().any(|(attr, _)| &**attr == *name) {
                    continue;
                }
                let (_, initial, inherits) = PAINTING[i];
                if is_root && *name == "opacity" {
                    if *value != initial {
                        extra.push_str("opacity:1;");
                    }
                    continue;
                }
                let given = if !inherits {
                    *value == initial
                } else if copy.has_attribute(&LocalName::from(*name)) {
                    // A rule may beat the attribute: say it.
                    false
                } else {
                    match above {
                        Some(above) => above[i].1.as_deref() == Some(value.as_str()),
                        None => *value == initial,
                    }
                };
                if !given {
                    extra.push_str(&format!("{name}:{value};"));
                }
            }
            paints.insert(key(original.upcast::<Node>()), values);

            // usvg sets text without a `font-family` in 12px Times
            // New Roman, and drops it where that font is missing. Servo
            // does not fold the font's presentation attributes into the
            // style: they stand unless a rule changes the value here.
            if has_text {
                let values = font(&style);
                let above = parent.as_deref().and_then(|parent| fonts.get(&key(parent)));
                for (i, (name, _)) in FONT.iter().enumerate() {
                    let given = match above {
                        Some(above) => above[i] == values[i],
                        None => copy.has_attribute(&LocalName::from(*name)),
                    };
                    if !given && !values[i].is_empty() {
                        extra.push_str(&format!("{name}:{};", values[i]));
                    }
                }
                fonts.insert(key(original.upcast::<Node>()), values);
            }

            let current = changes
                .iter()
                .find(|(name, _)| *name == local_name!("style"))
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| copy.get_string_attribute(&local_name!("style")).into());
            if !extra.is_empty() || current.contains("--") {
                let current = without_custom_properties(&current);
                let current = current.trim().trim_end_matches(';');
                let joined = if current.is_empty() { extra } else { format!("{current};{extra}") };
                changes.retain(|(name, _)| *name != local_name!("style"));
                changes.push((local_name!("style"), joined));
            }

            used |= !changes.is_empty();
            for (name, value) in changes {
                let value = copy.parse_attribute(&ns!(), &name, DOMString::from(value));
                copy.set_attribute(cx, &name, value);
            }
        }
        used
    }

    /// local patch: the page changed what its CSS gives (a theme on
    /// `<html>` or `<body>`): the copies that took from it are made again.
    pub(crate) fn page_styles_changed(document: &Document, no_gc: &NoGC) {
        for node in document.upcast::<Node>().traverse_preorder(ShadowIncluding::Yes) {
            if let Some(svg) = node.downcast::<SVGSVGElement>() &&
                svg.uses_page_styles.get()
            {
                svg.uses_page_styles.set(false);
                svg.invalidate_cached_serialized_subtree_and_rasterization_result(no_gc);
            }
        }
    }

    /// local patch: the texts in the copies are drawn with it.
    pub(crate) fn web_font_loaded(document: &Document, no_gc: &NoGC) {
        for node in document
            .upcast::<Node>()
            .traverse_preorder(ShadowIncluding::Yes)
        {
            if let Some(svg) = node.downcast::<SVGSVGElement>() &&
                svg.cached_serialized_data_url.borrow().is_some() &&
                node.traverse_preorder(ShadowIncluding::No)
                    .any(|node| node.is::<SVGTextElement>())
            {
                svg.invalidate_cached_serialized_subtree_and_rasterization_result(no_gc);
            }
        }
    }

    /// local patch: the size the copy is drawn at. With a
    /// `viewBox` the drawing is fitted into whatever box the page's CSS
    /// gives (`rasterize_vector_image` in the image cache), so the size
    /// written on the element says nothing and goes. Without one a unit is a
    /// CSS pixel and percentages are of the box: its size is written, where
    /// the attributes do not say it.
    fn fit_to_box(&self, cx: &mut JSContext, copy: &Node) {
        let Some(copy) = copy.downcast::<Element>() else {
            return;
        };
        // Layout moves the box (`SVGElement`'s presentational hints).
        copy.remove_attribute(cx, &ns!(), &local_name!("transform"));
        if self.viewbox_ratio.get().is_some() {
            copy.remove_attribute(cx, &ns!(), &local_name!("width"));
            copy.remove_attribute(cx, &ns!(), &local_name!("height"));
            return;
        }
        let Some(area) = self.upcast::<Node>().padding_box_without_reflow() else {
            return;
        };
        for (name, size) in [
            (local_name!("width"), area.size.width),
            (local_name!("height"), area.size.height),
        ] {
            let value: String = copy.get_string_attribute(&name).into();
            let absolute = !value.trim().is_empty() && !value.contains('%');
            if !absolute && size.to_f32_px() > 0. {
                let value = DOMString::from(size.to_f32_px().to_string());
                let value = copy.parse_attribute(&ns!(), &name, value);
                copy.set_attribute(cx, &name, value);
            }
        }
    }

    /// local patch: the XML of `copy` with what it refers to by id
    /// and does not hold itself: the symbol of a `<use>`, a gradient, a clip
    /// path that the page keeps in another `<svg>` (a hidden one with all
    /// its icons), in the shadow tree this one is in, or in a file of their
    /// own (`<use href="/icons.svg#home">`). They go in a `<defs>`, so that
    /// only the references draw them.
    fn xml_with_references(&self, cx: &mut JSContext, copy: &Node) -> Option<String> {
        let document = self.owner_document();
        let base = document.base_url();
        self.files.borrow_mut().clear();
        without_foreign_objects(cx, copy);

        let mut have = HashSet::new();
        let mut references = String::new();
        let mut wanted = take_references(cx, copy, &mut have);
        // A page cannot make a copy grow without end.
        let mut left = 500;
        while let Some(reference) = wanted.pop() {
            left -= 1;
            if left == 0 {
                break;
            }
            let id = match reference {
                Reference::Id(id) => id,
                Reference::File(element, href) => {
                    let Some((file, id)) = href.split_once('#') else {
                        continue;
                    };
                    let Ok(url) = base.join(file) else {
                        continue;
                    };
                    if url.as_str() == document.url().as_str().split('#').next().unwrap_or("") {
                        set_href(cx, &element, format!("#{id}"));
                        id.to_owned()
                    } else {
                        if !url.origin().same_origin(&*document.origin()) {
                            continue;
                        }
                        let file = external_svg(&document, &url);
                        self.files.borrow_mut().push(url);
                        if let Some(file) = file {
                            set_href(cx, &element, format!("#{}", file.id_in_copy(id)));
                            references.push_str(&file.element(id, &mut have));
                        }
                        continue;
                    }
                },
            };
            if have.contains(&id) {
                continue;
            }
            let Some(original) = self.element_in_scope(cx, &id) else {
                continue;
            };
            let original = original.upcast::<Node>();
            // Only what is SVG, and never this element in itself.
            if !original
                .inclusive_ancestors_unrooted(cx.no_gc(), ShadowIncluding::No)
                .any(|ancestor| ancestor.is::<SVGSVGElement>()) ||
                self.upcast::<Node>()
                    .inclusive_ancestors_unrooted(cx.no_gc(), ShadowIncluding::No)
                    .any(|ancestor| *ancestor == original)
            {
                continue;
            }
            let referred = Node::clone(
                cx,
                original,
                None,
                CloneChildrenFlag::CloneChildren,
                None,
            );
            if self.resolve_page_styles(cx, original, &referred, true) {
                self.uses_page_styles.set(true);
            }
            wanted.extend(take_references(cx, &referred, &mut have));
            have.insert(id);
            if let Ok(source) = referred.xml_serialize(TraversalScope::IncludeNode) {
                references.push_str(&String::from(source));
            }
        }

        references.push_str(&self.drawn_clip_paths.take());
        let mut source: String = copy.xml_serialize(TraversalScope::IncludeNode).ok()?.into();
        if !references.is_empty() &&
            let Some(end) = source.rfind("</svg>")
        {
            source.insert_str(
                end,
                &format!(
                    "<defs xmlns=\"http://www.w3.org/2000/svg\" \
                     xmlns:xlink=\"http://www.w3.org/1999/xlink\">{references}</defs>"
                ),
            );
        }
        Some(source)
    }

    /// The element `id` names for this one: in its own tree, or in those of
    /// the shadow trees' hosts up to the document.
    pub(crate) fn element_in_scope(&self, cx: &mut JSContext, id: &str) -> Option<DomRoot<Element>> {
        let mut root = self.upcast::<Node>().containing_shadow_root();
        while let Some(shadow_root) = root {
            if let Some(element) = shadow_root
                .upcast::<DocumentFragment>()
                .GetElementById(cx, DOMString::from(id))
            {
                return Some(element);
            }
            root = shadow_root.Host().upcast::<Node>().containing_shadow_root();
        }
        self.owner_document()
            .GetElementById(cx, DOMString::from(id))
    }

    /// The file at `url` arrived: a copy that needs it is made again.
    pub(crate) fn external_svg_loaded(&self, no_gc: &NoGC, url: &ServoUrl) {
        if self.files.borrow().contains(url) {
            self.invalidate_cached_serialized_subtree_and_rasterization_result(no_gc);
        }
    }

    fn invalidate_cached_serialized_subtree_and_rasterization_result(&self, no_gc: &NoGC) {
        let owner_window = self.owner_window();
        if let Some(Ok(url)) = &*self.cached_serialized_data_url.borrow() {
            owner_window.layout_mut().remove_cached_image(url);
            owner_window.image_cache().evict_completed_image(
                url,
                owner_window.origin().immutable(),
                &None,
            );
        }

        *self.cached_serialized_data_url.borrow_mut() = None;
        *self.pointed.borrow_mut() = None;
        self.upcast::<Node>().dirty(no_gc, NodeDamage::Other);
    }

    /// The size of the `viewBox`, or of the box when there is none: what the
    /// percentages of its shapes are of.
    fn view_box_size(&self) -> (f32, f32) {
        let view_box = self
            .upcast::<Element>()
            .get_attribute_string_value_with_namespace(&ns!(), &local_name!("viewBox"))
            .unwrap_or_default();
        let numbers: Vec<f32> = view_box
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter_map(|number| number.parse().ok())
            .collect();
        match numbers[..] {
            [_, _, width, height] => (width, height),
            _ => self
                .upcast::<Node>()
                .padding_box_without_reflow()
                .map_or((0., 0.), |area| {
                    (area.size.width.to_f32_px(), area.size.height.to_f32_px())
                }),
        }
    }

    /// <https://www.w3.org/TR/SVG11/coords.html#ViewBoxAttribute>
    pub fn ratio_from_view_box(&self, view_box: Option<&DOMString>) -> Option<f32> {
        let view_box = view_box?;

        let view_box_str = view_box.str();
        let mut iter = view_box_str
            .split(|c| char_is_whitespace(c) || c == ',')
            .filter(|part| !part.is_empty());
        let _min_x = iter.next().and_then(|string| parse_double(string).ok())?;
        let _min_y = iter.next().and_then(|string| parse_double(string).ok())?;

        let width = iter.next().and_then(|string| parse_double(string).ok())?;
        if width == 0f64 {
            return None;
        }
        let height = iter.next().and_then(|string| parse_double(string).ok())?;
        if height == 0f64 {
            return None;
        }
        if width < 0f64 || height < 0f64 {
            Console::error_to_console(
                &self.global(),
                "ViewBox does not have valid dimension".into(),
            );
            return None;
        }

        if iter.next().is_none() {
            Some(width as f32 / height as f32)
        } else {
            None
        }
    }
}

impl<'dom> LayoutDom<'dom, SVGSVGElement> {
    pub(crate) fn data(self) -> SVGElementData<'dom> {
        let svg_id = self.unsafe_get().uuid;
        let element = self.upcast::<Element>();
        let width = element.get_attr_for_layout(&ns!(), &local_name!("width"));
        let height = element.get_attr_for_layout(&ns!(), &local_name!("height"));
        let view_box_ratio = self.unsafe_get().viewbox_ratio.get();
        SVGElementData {
            source: self
                .unsafe_get()
                .cached_serialized_data_url
                .borrow()
                .clone(),
            width,
            height,
            view_box_ratio,
            svg_id,
        }
    }
}

// local patch: the SVG DOM.
impl SVGSVGElementMethods<crate::DomTypeHolder> for SVGSVGElement {
    svg_attributes!(
        X, SVGAnimatedLength("x", "0");
        Y, SVGAnimatedLength("y", "0");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        ViewBox, SVGAnimatedRect("viewBox");
        PreserveAspectRatio, SVGAnimatedPreserveAspectRatio("preserveAspectRatio");
    );

    /// <https://svgwg.org/specs/animations/#__svg__SVGSVGElement__pauseAnimations>
    fn PauseAnimations(&self) {
        let svg = self.outermost();
        svg.paused_at.set(Some(svg.time_of_now()));
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGSVGElement__unpauseAnimations>
    fn UnpauseAnimations(&self) {
        let svg = self.outermost();
        let Some(time) = svg.paused_at.take() else {
            return;
        };
        let document = svg.owner_document();
        document.bring_time_on();
        svg.started_at.set(document.current_animation_timeline_value() - time);
        document.visibility_of_animations_changed();
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGSVGElement__animationsPaused>
    fn AnimationsPaused(&self) -> bool {
        self.outermost().paused_at.get().is_some()
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGSVGElement__getCurrentTime>
    fn GetCurrentTime(&self) -> Finite<f32> {
        Finite::wrap(self.outermost().time_of_now() as f32)
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGSVGElement__setCurrentTime>
    fn SetCurrentTime(&self, cx: &mut JSContext, seconds: Finite<f32>) {
        let svg = self.outermost();
        let time = f64::from(*seconds).max(0.);
        if svg.paused_at.get().is_some() {
            svg.paused_at.set(Some(time));
        }
        let document = svg.owner_document();
        document.bring_time_on();
        svg.started_at.set(document.current_animation_timeline_value() - time);
        svg.move_on(cx, true);
        document.visibility_of_animations_changed();
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__currentScale>
    /// Only a document that is an `<svg>` can be magnified, and here none is.
    fn CurrentScale(&self) -> Finite<f32> {
        Finite::wrap(1.)
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__currentScale>
    fn SetCurrentScale(&self, _cx: &mut JSContext, _value: Finite<f32>) {}

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__currentTranslate>
    fn CurrentTranslate(&self, cx: &mut JSContext) -> DomRoot<DOMPointReadOnly> {
        self.current_translate
            .or_init(|| DOMPointReadOnly::new(cx, self.owner_window().upcast(), 0., 0., 0., 1.))
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__deselectAll>
    fn DeselectAll(&self, cx: &mut JSContext) {
        if let Some(selection) = self.owner_document().GetSelection(cx) {
            selection.RemoveAllRanges(cx.no_gc());
        }
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__createSVGNumber>
    fn CreateSVGNumber(&self, cx: &mut JSContext) -> DomRoot<SVGNumber> {
        SVGNumber::new(cx, self.owner_window().upcast())
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__createSVGLength>
    fn CreateSVGLength(&self, cx: &mut JSContext) -> DomRoot<SVGLength> {
        SVGLength::new(cx, self.owner_window().upcast())
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__createSVGAngle>
    fn CreateSVGAngle(&self, cx: &mut JSContext) -> DomRoot<SVGAngle> {
        SVGAngle::new(cx, self.owner_window().upcast())
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__createSVGPoint>
    fn CreateSVGPoint(&self, cx: &mut JSContext) -> DomRoot<DOMPoint> {
        DOMPoint::new(cx, self.owner_window().upcast(), 0., 0., 0., 1.)
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__createSVGMatrix>
    fn CreateSVGMatrix(&self, cx: &mut JSContext) -> DomRoot<DOMMatrix> {
        DOMMatrix::new(cx, self.owner_window().upcast(), true, Default::default())
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__createSVGRect>
    fn CreateSVGRect(&self, cx: &mut JSContext) -> DomRoot<DOMRect> {
        DOMRect::new(cx, self.owner_window().upcast(), 0., 0., 0., 0.)
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__createSVGTransform>
    fn CreateSVGTransform(&self, cx: &mut JSContext) -> DomRoot<SVGTransform> {
        SVGTransform::new(cx, self.owner_window().upcast())
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__createSVGTransformFromMatrix>
    fn CreateSVGTransformFromMatrix(
        &self,
        cx: &mut JSContext,
        matrix: &DOMMatrix2DInit,
    ) -> Fallible<DomRoot<SVGTransform>> {
        SVGTransform::from_matrix(cx, self.owner_window().upcast(), matrix)
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__getElementById>
    fn GetElementById(&self, id: DOMString) -> Option<DomRoot<Element>> {
        let id = Atom::from(&*id.str());
        self.upcast::<Node>()
            .traverse_preorder(ShadowIncluding::No)
            .filter_map(DomRoot::downcast::<Element>)
            .find(|element| element.get_id().is_some_and(|own| own == id))
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__suspendRedraw>
    fn SuspendRedraw(&self, _: u32) -> u32 {
        1
    }

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__unsuspendRedraw>
    fn UnsuspendRedraw(&self, _: u32) {}

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__unsuspendRedrawAll>
    fn UnsuspendRedrawAll(&self) {}

    /// <https://svgwg.org/svg2-draft/struct.html#__svg__SVGSVGElement__forceRedraw>
    fn ForceRedraw(&self) {}
}

impl VirtualMethods for SVGSVGElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGGraphicsElement>() as &dyn VirtualMethods)
    }

    fn attribute_mutated(
        &self,
        cx: &mut js::context::JSContext,
        attr: AttrRef<'_>,
        mutation: AttributeMutation,
    ) {
        self.super_type()
            .unwrap()
            .attribute_mutated(cx, attr, mutation);

        // local patch: here and not where the attribute is parsed, which
        // does not happen for a copy: the icons of `cloneNode()` and of
        // `<template>`s had no `viewBox`, and stayed at the size written on them.
        if *attr.namespace() == ns!() && *attr.local_name() == local_name!("viewBox") {
            let view_box = mutation
                .new_value(attr)
                .map(|value| DOMString::from(&**value));
            self.viewbox_ratio
                .set(self.ratio_from_view_box(view_box.as_ref()));
        }

        self.invalidate_cached_serialized_subtree_and_rasterization_result(cx.no_gc());
    }

    fn attribute_affects_presentational_hints(&self, attr: AttrRef<'_>) -> bool {
        match attr.local_name() {
            &local_name!("width") | &local_name!("height") => true,
            _ => self
                .super_type()
                .unwrap()
                .attribute_affects_presentational_hints(attr),
        }
    }

    fn parse_plain_attribute(&self, name: &LocalName, value: DOMString) -> AttrValue {
        match *name {
            local_name!("width") | local_name!("height") => {
                let value = &value.str();
                let parser = &mut Parser::new(value);
                let doc = self.owner_document();
                let url = doc.url().into_url().into();
                let context = ParserContext::new(
                    Origin::Author,
                    &url,
                    None,
                    ParsingMode::ALLOW_UNITLESS_LENGTH,
                    doc.quirks_mode(),
                    /* namespaces = */ Default::default(),
                    None,
                    None,
                    /* attr_taint = */ Default::default(),
                );
                let val = LengthPercentage::parse_quirky(
                    &context,
                    parser,
                    style::values::specified::AllowQuirks::Always,
                );
                AttrValue::LengthPercentage(value.to_string(), val.ok())
            },

            _ => self
                .super_type()
                .unwrap()
                .parse_plain_attribute(name, value),
        }
    }

    fn children_changed(&self, cx: &mut JSContext, mutation: &ChildrenMutation) {
        if let Some(super_type) = self.super_type() {
            super_type.children_changed(cx, mutation);
        }

        self.invalidate_cached_serialized_subtree_and_rasterization_result(cx.no_gc());
    }

    /// local patch: the time of what moves in it begins.
    fn bind_to_tree(&self, cx: &mut JSContext, context: &BindContext) {
        if let Some(s) = self.super_type() {
            s.bind_to_tree(cx, context);
        }
        if context.tree_connected {
            let start = self.owner_window().navigation_start();
            let now = (CrossProcessInstant::now() - start).as_seconds_f64();
            self.started_at.set(now);
        }
    }

    fn unbind_from_tree(&self, cx: &mut js::context::JSContext, context: &UnbindContext<'_>) {
        if let Some(s) = self.super_type() {
            s.unbind_from_tree(cx, context);
        }
        // local patch: it is out of the document's list too.
        *self.moving.borrow_mut() = None;

        // local patch: only now; when the copy changes, the old
        // picture stays until the new one is drawn.
        self.owner_window()
            .image_cache()
            .evict_rasterized_image(&self.uuid);
        self.invalidate_cached_serialized_subtree_and_rasterization_result(cx.no_gc());
    }
}

/// local patch: what an element of a copy refers to.
enum Reference {
    /// `#id`: an element of the page.
    Id(String),
    /// `file.svg#id` on this `<use>`.
    File(DomRoot<Element>, String),
}

/// What the elements of `copy` refer to; their own ids go into `have`. An
/// `xlink:href` becomes the plain `href` that means the same.
fn take_references(cx: &mut JSContext, copy: &Node, have: &mut HashSet<String>) -> Vec<Reference> {
    let elements: Vec<DomRoot<Element>> = copy
        .traverse_preorder(ShadowIncluding::No)
        .filter_map(DomRoot::downcast::<Element>)
        .collect();
    let mut references = Vec::new();
    for element in elements {
        let id = element.get_string_attribute(&local_name!("id"));
        if !id.is_empty() {
            have.insert(id.into());
        }
        if let Some(href) = element
            .get_attribute_string_value_with_namespace(&ns!(xlink), &local_name!("href"))
        {
            element.remove_attribute(cx, &ns!(xlink), &local_name!("href"));
            if !element.has_attribute(&local_name!("href")) {
                set_href(cx, &element, href);
            }
        }
        // An `<image>`'s address is not a reference, nor is a link's.
        let names_an_element = !matches!(&**element.local_name(), "a" | "image");
        let values: Vec<(bool, String)> = element
            .attrs()
            .borrow()
            .iter()
            .map(|attr| {
                let value = attr.value();
                (*attr.local_name() == local_name!("href"), String::from(&**value))
            })
            .filter(|(href, value)| (*href && names_an_element) || value.contains("url("))
            .collect();
        for (href, value) in values {
            if href {
                if let Some(id) = value.strip_prefix('#') {
                    references.push(Reference::Id(id.to_owned()));
                } else if element.local_name() == &local_name!("use") && value.contains('#') {
                    references.push(Reference::File(element.clone(), value));
                }
                continue;
            }
            for after in value.split("url(").skip(1) {
                let after = after.trim_start().trim_start_matches(['"', '\'']);
                if let Some(id) = after.strip_prefix('#') {
                    let end = id.find(['"', '\'', ')']).unwrap_or(id.len());
                    references.push(Reference::Id(id[..end].to_owned()));
                }
            }
        }
    }
    references
}

/// local patch: the page itself lays out the HTML in a `<foreignObject>`, over the picture: the
/// copy has the place it takes, for getBBox(), and as the choice of a `<switch>`.
fn without_foreign_objects(cx: &mut JSContext, copy: &Node) {
    let found: Vec<DomRoot<Element>> = copy
        .traverse_preorder(ShadowIncluding::No)
        .filter(|node| node.is::<SVGForeignObjectElement>())
        .filter_map(DomRoot::downcast)
        .collect();
    for object in found {
        // It may be in one that is out already.
        let Some(parent) = object.upcast::<Node>().GetParentNode() else {
            continue;
        };
        let document = object.owner_document();
        let place = SVGRectElement::new(cx, local_name!("rect"), None, &document, None);
        let place = place.upcast::<Element>();
        for name in ["id", "x", "y", "width", "height", "transform", "style"] {
            let name = LocalName::from(name);
            if !object.has_attribute(&name) && name != local_name!("style") {
                continue;
            }
            let mut value = String::from(object.get_string_attribute(&name));
            if name == local_name!("style") {
                // An empty declaration would end the list for resvg.
                let own = value.trim_matches([';', ' ']);
                let end = if own.is_empty() { "" } else { ";" };
                value = format!("{own}{end}fill:none;stroke:none");
            }
            let value = place.parse_attribute(&ns!(), &name, DOMString::from(value));
            place.set_attribute(cx, &name, value);
        }
        let _ = parent.ReplaceChild(cx, place.upcast(), object.upcast());
    }
}

fn set_href(cx: &mut JSContext, element: &Element, href: String) {
    element.set_attribute(cx, &local_name!("href"), AttrValue::String(href));
}

/// local patch: the painting properties carried into the copy for
/// resvg, with their initial value as [`painting`] writes it and whether
/// they inherit. Of `display`, only `none` (a class that hides a path).
const PAINTING: [(&str, &str, bool); 19] = [
    ("fill", "rgb(0, 0, 0)", true),
    ("fill-opacity", "1", true),
    ("fill-rule", "nonzero", true),
    ("stroke", "none", true),
    ("stroke-width", "1px", true),
    ("stroke-opacity", "1", true),
    ("stroke-linecap", "butt", true),
    ("stroke-linejoin", "miter", true),
    ("stroke-miterlimit", "4", true),
    ("stroke-dasharray", "none", true),
    ("stroke-dashoffset", "0px", true),
    ("visibility", "visible", true),
    ("opacity", "1", false),
    ("display", "inline", false),
    // local patch
    ("stop-color", "rgb(0, 0, 0)", false),
    ("stop-opacity", "1", false),
    ("clip-rule", "nonzero", true),
    ("text-anchor", "start", true),
    ("paint-order", "normal", true),
];

/// local patch: a `clip-path: path(…)` as an element, and its id.
fn drawn_clip_path(computed: &str) -> Option<(String, String)> {
    use std::hash::{Hash, Hasher};

    let shape = computed.strip_prefix("path(")?;
    let (rule, path) = shape.split_once('"')?;
    let path = path.split('"').next()?;
    let rule = match rule.contains("evenodd") {
        true => "evenodd",
        false => "nonzero",
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (rule, path).hash(&mut hasher);
    let id = format!("engine-clip-{:x}", hasher.finish());
    let element =
        format!("<clipPath id=\"{id}\"><path clip-rule=\"{rule}\" d=\"{path}\"/></clipPath>");
    Some((id, element))
}

/// local patch: the font properties usvg reads, all inherited.
const FONT: [(&str, LonghandId); 6] = [
    ("font-family", LonghandId::FontFamily),
    ("font-size", LonghandId::FontSize),
    ("font-style", LonghandId::FontStyle),
    ("font-weight", LonghandId::FontWeight),
    ("letter-spacing", LonghandId::LetterSpacing),
    ("word-spacing", LonghandId::WordSpacing),
];

/// An element's computed font, in [`FONT`]'s order.
fn font(style: &style::properties::ComputedValues) -> Vec<String> {
    FONT.iter()
        .map(|(name, id)| {
            let value = style.computed_value_to_string(PropertyDeclarationId::Longhand(*id));
            if name.ends_with("spacing") && value == "normal" {
                "0".into()
            } else {
                value
            }
        })
        .collect()
}

/// local patch: the six numbers of the matrix by which the page's CSS
/// moves an element of a drawing (`transform`, and `translate`, `rotate` and
/// `scale` by themselves), if it does. resvg reads only what is written as an
/// attribute wants it, and no `transform-box`.
/// <https://drafts.csswg.org/css-transforms-2/#ctm>
fn css_transform(
    style: &style::properties::ComputedValues,
    view_box: (f32, f32),
    fill_box: impl FnOnce() -> Option<resvg::usvg::Rect>,
) -> Option<String> {
    use euclid::default::{Point2D, Rect, Size2D, Transform3D};
    use style::values::computed::Length;
    use style::values::generics::transform::{Rotate, Scale, Translate};
    use style::values::specified::transform::TransformBox;

    let style = style.get_box();
    let list = &style.transform;
    if list.0.is_empty() &&
        matches!(style.translate, Translate::None) &&
        matches!(style.rotate, Rotate::None) &&
        matches!(style.scale, Scale::None)
    {
        return None;
    }

    let (x, y, width, height) = match style.transform_box {
        TransformBox::ContentBox | TransformBox::FillBox => {
            let fill_box = fill_box()?;
            (fill_box.x(), fill_box.y(), fill_box.width(), fill_box.height())
        },
        _ => (0., 0., view_box.0, view_box.1),
    };
    let (width, height) = (Length::new(width), Length::new(height));
    let area = Rect::new(Point2D::zero(), Size2D::new(width, height));
    let mut matrix = list.to_transform_3d_matrix(Some(&area)).ok()?.0;
    if let Scale::Scale(x, y, z) = style.scale {
        matrix = matrix.then_scale(x, y, z);
    }
    if let Rotate::Rotate(angle) | Rotate::Rotate3D(_, _, _, angle) = style.rotate {
        matrix = matrix.then_rotate(0., 0., 1., euclid::Angle::radians(angle.radians()));
    }
    if let Translate::Translate(x, y, _) = &style.translate {
        matrix = matrix.then_translate(euclid::default::Vector3D::new(
            x.resolve(width).px(),
            y.resolve(height).px(),
            0.,
        ));
    }
    let origin = &style.transform_origin;
    let x = x + origin.horizontal.resolve(width).px();
    let y = y + origin.vertical.resolve(height).px();
    let matrix = Transform3D::translation(-x, -y, 0.)
        .then(&matrix)
        .then_translate(euclid::default::Vector3D::new(x, y, 0.));
    Some(format!(
        "{},{},{},{},{},{}",
        matrix.m11, matrix.m12, matrix.m21, matrix.m22, matrix.m41, matrix.m42
    ))
}

/// A `style` attribute without its `--custom` properties: resvg stops reading
/// at the first of them, and the colors after it are lost.
fn without_custom_properties(style: &str) -> String {
    let (mut depth, mut quote) = (0, None);
    style
        .split(|c| {
            match (quote, c) {
                (Some(open), _) if c == open => quote = None,
                (Some(_), _) => {},
                (None, '"' | '\'') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => depth -= 1,
                (None, ';') => return depth <= 0,
                _ => {},
            }
            false
        })
        .filter(|declaration| !declaration.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join(";")
}

/// The box of what `element` draws, without its stroke.
fn fill_box(element: &Element) -> Option<resvg::usvg::Rect> {
    let source: String = element
        .upcast::<Node>()
        .xml_serialize(TraversalScope::IncludeNode)
        .ok()?
        .into();
    let source = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{source}</svg>");
    let tree = resvg::usvg::Tree::from_str(&source, &Default::default()).ok()?;
    tree.root().bounding_box()
}

/// An element's computed painting, in [`PAINTING`]'s order; `None` where
/// resvg has no way to say it (`context-fill`) or nothing to change.
/// `referred`: it is drawn where something refers to it, and `currentColor` is
/// the color there.
fn painting(
    style: &style::properties::ComputedValues,
    referred: bool,
) -> Vec<(&'static str, Option<String>)> {
    let text = |id: LonghandId| Some(style.computed_value_to_string(PropertyDeclarationId::Longhand(id)));
    let paint = |paint: style::values::computed::SVGPaint, id: LonghandId| -> Option<String> {
        use style::values::generics::svg::SVGPaintKind;
        match paint.kind {
            SVGPaintKind::None => Some("none".into()),
            SVGPaintKind::Color(color) if referred && color.is_currentcolor() => {
                Some("currentColor".into())
            },
            SVGPaintKind::Color(color) => Some(srgb(&style.resolve_color(&color))),
            // `url(#id)` as the page wrote it, which resvg resolves in the copy.
            SVGPaintKind::PaintServer(_) => {
                let value = text(id)?;
                let id: String = value
                    .split_once('#')?
                    .1
                    .chars()
                    .take_while(|c| !matches!(c, '"' | '\'' | ')' | ' '))
                    .collect();
                (!id.is_empty()).then(|| format!("url(#{id})"))
            },
            _ => None,
        }
    };
    let svg = style.get_inherited_svg();
    let display = text(LonghandId::Display).filter(|d| d == "none");
    PAINTING
        .iter()
        .map(|(name, _, _)| {
            let value = match *name {
                "fill" => paint(svg.get_fill().clone(), LonghandId::Fill),
                "fill-opacity" => text(LonghandId::FillOpacity),
                "fill-rule" => text(LonghandId::FillRule),
                "stroke" => paint(svg.get_stroke().clone(), LonghandId::Stroke),
                "stroke-width" => text(LonghandId::StrokeWidth),
                "stroke-opacity" => text(LonghandId::StrokeOpacity),
                "stroke-linecap" => text(LonghandId::StrokeLinecap),
                "stroke-linejoin" => text(LonghandId::StrokeLinejoin),
                "stroke-miterlimit" => text(LonghandId::StrokeMiterlimit),
                "stroke-dasharray" => text(LonghandId::StrokeDasharray),
                "stroke-dashoffset" => text(LonghandId::StrokeDashoffset),
                "visibility" => text(LonghandId::Visibility),
                "opacity" => text(LonghandId::Opacity),
                "stop-color" => Some(srgb(&style.resolve_color(&style.get_svg().stop_color))),
                "stop-opacity" => text(LonghandId::StopOpacity),
                "clip-rule" => text(LonghandId::ClipRule),
                "text-anchor" => text(LonghandId::TextAnchor),
                "paint-order" => text(LonghandId::PaintOrder),
                _ => display.clone(),
            };
            (*name, value.filter(|v| !v.trim().is_empty()))
        })
        .collect()
}

/// A computed color as resvg reads it: `rgb()` or `rgba()`.
fn srgb(color: &style::color::AbsoluteColor) -> String {
    let c = color.to_color_space(style::color::ColorSpace::Srgb);
    let channel = |v: f32| if v.is_nan() { 0 } else { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
    let (r, g, b) = (channel(c.components.0), channel(c.components.1), channel(c.components.2));
    let alpha = if c.alpha.is_nan() { 1.0 } else { c.alpha.clamp(0.0, 1.0) };
    if alpha >= 1.0 {
        format!("rgb({r}, {g}, {b})")
    } else {
        format!("rgba({r}, {g}, {b}, {alpha})")
    }
}


/// `value` with each `var(--name, fallback)` replaced by `lookup(name)`,
/// else by its fallback (itself resolved), else by nothing.
fn substitute_vars(value: &str, lookup: &dyn Fn(&str) -> Option<String>, depth: u8) -> String {
    if depth > 8 {
        return value.to_owned();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find("var(") {
        out.push_str(&rest[..at]);
        let inner_start = at + 4;
        let bytes = rest.as_bytes();
        let (mut level, mut end, mut comma) = (1, inner_start, None);
        while end < bytes.len() {
            match bytes[end] {
                b'(' => level += 1,
                b')' => {
                    level -= 1;
                    if level == 0 {
                        break;
                    }
                },
                b',' if level == 1 && comma.is_none() => comma = Some(end),
                _ => {},
            }
            end += 1;
        }
        if level != 0 {
            out.push_str(&rest[at..]);
            return out;
        }
        let name = &rest[inner_start..comma.unwrap_or(end)];
        let fallback = comma.map(|c| &rest[c + 1..end]);
        let resolved = lookup(name.trim())
            .or_else(|| fallback.map(|f| substitute_vars(f.trim(), lookup, depth + 1)));
        out.push_str(resolved.as_deref().unwrap_or(""));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Each `calc()` of plain numbers in `value` worked out ("calc(0.6 / 3)"
/// → "0.2"); any other one left as it is.
fn resolve_calc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find("calc(") {
        out.push_str(&rest[..at]);
        let bytes = rest.as_bytes();
        let (mut level, mut end) = (1, at + 5);
        while end < bytes.len() {
            match bytes[end] {
                b'(' => level += 1,
                b')' => {
                    level -= 1;
                    if level == 0 {
                        break;
                    }
                },
                _ => {},
            }
            end += 1;
        }
        if level != 0 {
            break;
        }
        let mut parser = Arithmetic { text: rest[at + 5..end].as_bytes(), at: 0 };
        match parser.sum() {
            Some(n) if n.is_finite() && parser.done() => out.push_str(&format!("{n}")),
            _ => out.push_str(&rest[at..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

struct Arithmetic<'a> {
    text: &'a [u8],
    at: usize,
}

impl Arithmetic<'_> {
    fn skip(&mut self) {
        while self.at < self.text.len() && self.text[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn done(&mut self) -> bool {
        self.skip();
        self.at == self.text.len()
    }

    fn sum(&mut self) -> Option<f64> {
        let mut n = self.product()?;
        loop {
            self.skip();
            match self.text.get(self.at) {
                Some(b'+') => {
                    self.at += 1;
                    n += self.product()?;
                },
                Some(b'-') => {
                    self.at += 1;
                    n -= self.product()?;
                },
                _ => return Some(n),
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut n = self.atom()?;
        loop {
            self.skip();
            match self.text.get(self.at) {
                Some(b'*') => {
                    self.at += 1;
                    n *= self.atom()?;
                },
                Some(b'/') => {
                    self.at += 1;
                    n /= self.atom()?;
                },
                _ => return Some(n),
            }
        }
    }

    fn atom(&mut self) -> Option<f64> {
        self.skip();
        if self.text.get(self.at) == Some(&b'(') {
            self.at += 1;
            let n = self.sum()?;
            self.skip();
            (self.text.get(self.at) == Some(&b')')).then(|| self.at += 1)?;
            return Some(n);
        }
        let start = self.at;
        while self.at < self.text.len() &&
            (self.text[self.at].is_ascii_digit() ||
                self.text[self.at] == b'.' ||
                (self.at == start && self.text[self.at] == b'-'))
        {
            self.at += 1;
        }
        std::str::from_utf8(&self.text[start..self.at]).ok()?.parse().ok()
    }
}
