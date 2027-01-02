/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use dom_struct::dom_struct;
use script_bindings::cell::DomRefCell;
use html5ever::{LocalName, Prefix, local_name, ns};
use js::context::JSContext;
use js::rust::HandleObject;
use script_bindings::codegen::GenericBindings::ElementBinding::ScrollLogicalPosition;
use script_bindings::codegen::GenericBindings::WindowBinding::ScrollBehavior;
use script_bindings::str::DOMString;
use style::attr::AttrValue;
use style::parser::ParserContext;
use style::properties::{PropertyDeclaration, longhands};
use style::stylesheets::{CssRuleType, Origin, UrlExtraData};
use style::values::generics::NonNegative;
use style::values::specified;
use style_traits::ParsingMode;
use stylo_dom::ElementState;

use crate::dom::bindings::codegen::Bindings::HTMLOrSVGOrMathMLElementBinding::FocusOptions;
use crate::dom::bindings::codegen::Bindings::SVGElementBinding::SVGElementMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{Dom, DomRoot, LayoutDom, MutNullableDom};
use crate::dom::css::cssstyledeclaration::{
    CSSModificationAccess, CSSStyleDeclaration, CSSStyleOwner,
};
use crate::dom::document::Document;
use crate::dom::document::focus::FocusableArea;
use crate::dom::domstringmap::DOMStringMap;
use crate::dom::element::attributes::storage::AttrRef;
use crate::dom::element::{AttributeMutation, Element};
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::focus::FocusTrigger;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::node::{Node, NodeDamage, NodeTraits};
use crate::dom::svg::svganimationelement::SVGAnimationElement;
use crate::dom::svg::svgcircleelement::SVGCircleElement;
use crate::dom::svg::svgdata::{AttributeObject, svg_attributes};
use crate::dom::svg::svgellipseelement::SVGEllipseElement;
use crate::dom::svg::svgforeignobjectelement::SVGForeignObjectElement;
use crate::dom::svg::svgimageelement::SVGImageElement;
use crate::dom::svg::svgpathelement::SVGPathElement;
use crate::dom::svg::svgrectelement::SVGRectElement;
use crate::dom::svg::svgsvgelement::SVGSVGElement;
use crate::dom::svg::svgsymbolelement::SVGSymbolElement;
use crate::dom::window::scrolling_box::{ScrollAxisState, ScrollRequirement};

#[dom_struct]
pub(crate) struct SVGElement {
    element: Element,
    style_decl: MutNullableDom<CSSStyleDeclaration>,
    dataset: MutNullableDom<DOMStringMap>,
    /// local patch: the objects of its attributes that a page has.
    attribute_objects: DomRefCell<Vec<AttributeObject>>,
}

impl SVGElement {
    pub(crate) fn attribute_objects(&self) -> &DomRefCell<Vec<AttributeObject>> {
        &self.attribute_objects
    }

    pub(crate) fn new_inherited(
        tag_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGElement {
        SVGElement::new_inherited_with_state(ElementState::empty(), tag_name, prefix, document)
    }

    pub(crate) fn new_inherited_with_state(
        state: ElementState,
        tag_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGElement {
        SVGElement {
            element: Element::new_inherited_with_state(state, tag_name, ns!(svg), prefix, document),
            style_decl: Default::default(),
            dataset: Default::default(),
            attribute_objects: Default::default(),
        }
    }

    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        tag_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<SVGElement> {
        Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(SVGElement::new_inherited(tag_name, prefix, document)),
            document,
            proto,
        )
    }

    fn as_element(&self) -> &Element {
        self.upcast::<Element>()
    }
}

impl VirtualMethods for SVGElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.as_element() as &dyn VirtualMethods)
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
        // local patch: the picture is made again. Upstream did so only for a `fill` and the like,
        // which are CSS too.
        let name = attr.local_name();
        let is_drawn = !matches!(name, &local_name!("class") | &local_name!("style")) &&
            !["data-", "aria-", "on"]
                .iter()
                .any(|start| name.starts_with(start));
        if is_drawn &&
            let Some(svg) = self
                .upcast::<Node>()
                .ancestors()
                .filter_map(DomRoot::downcast::<SVGSVGElement>)
                .last()
        {
            svg.has_other_parts(cx.no_gc());
        }
        // local patch: the HTML in a `<foreignObject>` is not in the picture, which stays the
        // same when it moves: its box is made again.
        let node = self.upcast::<Node>();
        if node
            .traverse_preorder(ShadowIncluding::No)
            .any(|node| node.is::<SVGForeignObjectElement>()) &&
            let Some(svg) = node
                .inclusive_ancestors(ShadowIncluding::No)
                .filter_map(DomRoot::downcast::<SVGSVGElement>)
                .last()
        {
            svg.upcast::<Node>().dirty(cx.no_gc(), NodeDamage::Other);
        }
        let element = self.as_element();
        if let (&local_name!("nonce"), mutation) = (attr.local_name(), mutation) {
            match mutation {
                AttributeMutation::Set(_) => {
                    let nonce = &**attr.value();
                    element.update_nonce_internal_slot(nonce.to_owned(), cx.no_gc());
                },
                AttributeMutation::Removed => {
                    element.update_nonce_internal_slot(String::new(), cx.no_gc());
                },
            }
        }
    }

    fn attribute_affects_presentational_hints(&self, attr: AttrRef<'_>) -> bool {
        matches!(
            attr.local_name(),
            &local_name!("fill") |
                &local_name!("fill-opacity") |
                &local_name!("fill-rule") |
                &local_name!("stroke") |
                &local_name!("stroke-width") |
                &local_name!("stroke-linecap") |
                &local_name!("stroke-linejoin") |
                &local_name!("stroke-dasharray") |
                &local_name!("stroke-dashoffset") |
                &local_name!("stroke-miterlimit") |
                &local_name!("stroke-opacity") |
                &local_name!("display") |
                &local_name!("visibility") |
                &local_name!("opacity") |
                &local_name!("cx") |
                &local_name!("cy") |
                &local_name!("r") |
                &local_name!("rx") |
                &local_name!("ry") |
                &local_name!("x") |
                &local_name!("y") |
                &local_name!("width") |
                &local_name!("height") |
                &local_name!("d")
        ) || matches!(
            // local patch
            &**attr.local_name(),
            "stop-color" | "stop-opacity" | "clip-rule" | "text-anchor" | "paint-order" | "transform" |
                "pointer-events" | "cursor"
        ) || self
            .super_type()
            .unwrap()
            .attribute_affects_presentational_hints(attr)
    }
}

impl SVGElementMethods<crate::DomTypeHolder> for SVGElement {
    // local patch: the SVG DOM, here and below.
    svg_attributes!(
        ClassName, SVGAnimatedString("class");
    );

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGElement__ownerSVGElement>
    fn GetOwnerSVGElement(&self) -> Option<DomRoot<SVGSVGElement>> {
        self.upcast::<Node>()
            .ancestors()
            .take_while(|node| node.is::<SVGElement>())
            .find_map(DomRoot::downcast::<SVGSVGElement>)
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGElement__viewportElement>
    fn GetViewportElement(&self) -> Option<DomRoot<SVGElement>> {
        self.upcast::<Node>()
            .ancestors()
            .take_while(|node| node.is::<SVGElement>())
            .find(|node| node.is::<SVGSVGElement>() || node.is::<SVGSymbolElement>())
            .and_then(DomRoot::downcast::<SVGElement>)
    }

    /// <https://html.spec.whatwg.org/multipage/#the-style-attribute>
    fn Style(&self, cx: &mut JSContext) -> DomRoot<CSSStyleDeclaration> {
        self.style_decl.or_init(|| {
            let global = self.owner_window();
            CSSStyleDeclaration::new(
                cx,
                &global,
                CSSStyleOwner::Element(Dom::from_ref(self.upcast())),
                None,
                CSSModificationAccess::ReadWrite,
            )
        })
    }

    // https://html.spec.whatwg.org/multipage/#globaleventhandlers
    global_event_handlers!();

    /// <https://html.spec.whatwg.org/multipage/#dom-dataset>
    fn Dataset(&self, cx: &mut JSContext) -> DomRoot<DOMStringMap> {
        self.dataset
            .or_init(|| DOMStringMap::new(cx, self.upcast()))
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-noncedelement-nonce>
    fn Nonce(&self) -> DOMString {
        self.as_element().nonce_value().into()
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-noncedelement-nonce>
    fn SetNonce(&self, cx: &mut JSContext, value: DOMString) {
        self.as_element()
            .update_nonce_internal_slot(String::from(value), cx.no_gc())
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-fe-autofocus>
    fn Autofocus(&self) -> bool {
        self.element.has_attribute(&local_name!("autofocus"))
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-fe-autofocus>
    fn SetAutofocus(&self, cx: &mut JSContext, autofocus: bool) {
        self.element
            .set_bool_attribute(cx, &local_name!("autofocus"), autofocus);
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-focus>
    fn Focus(&self, cx: &mut js::context::JSContext, options: &FocusOptions) {
        // 1. If the allow focus steps given this's node document return false, then return.
        // TODO: Implement this.

        // 2. Run the focusing steps for this.
        if !self
            .upcast::<Node>()
            .run_the_focusing_steps(cx, None, FocusTrigger::Script)
        {
            // The specification seems to imply we should scroll into view even if this element
            // is not a focusable area. No browser does this, so we return early in that case.
            // See https://github.com/whatwg/html/issues/12231.
            return;
        }

        // > 3. If options["focusVisible"] is true, or does not exist but in an
        // >    implementation-defined  way the user agent determines it would be best to do so,
        // >    then indicate focus. TODO: Implement this.
        // TODO: Implement this.

        // > 4. If options["preventScroll"] is false, then scroll a target into view given this,
        // >    "auto", "center", and "center".
        if !options.preventScroll {
            let scroll_axis = ScrollAxisState {
                position: ScrollLogicalPosition::Center,
                requirement: ScrollRequirement::IfNotVisible,
            };
            self.upcast::<Element>().scroll_into_view_with_options(
                cx,
                ScrollBehavior::Smooth,
                scroll_axis,
                scroll_axis,
                None,
                None,
            );
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-blur>
    fn Blur(&self, cx: &mut js::context::JSContext) {
        // TODO: Run the unfocusing steps. Focus the top-level document, not
        //       the current document.
        if !self.as_element().focus_state() {
            return;
        }
        // <https://html.spec.whatwg.org/multipage/#unfocusing-steps>
        self.owner_document().focus_handler().focus(
            cx,
            &FocusableArea::Viewport,
            FocusTrigger::Script,
        );
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-tabindex>
    fn TabIndex(&self) -> i32 {
        self.element.tab_index()
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-tabindex>
    fn SetTabIndex(&self, cx: &mut JSContext, tab_index: i32) {
        self.element
            .set_attribute(cx, &local_name!("tabindex"), tab_index.into());
    }
}

impl<'dom> LayoutDom<'dom, SVGElement> {
    pub(crate) fn synthesize_presentational_hints(
        self,
        document: LayoutDom<'dom, Document>,
        push: &mut impl FnMut(PropertyDeclaration),
    ) {
        let element = self.upcast::<Element>();

        if element.is::<SVGSVGElement>() {
            if let Some(width) = element
                .get_attr_for_layout(&ns!(), &local_name!("width"))
                .and_then(AttrValue::as_length_percentage)
            {
                push(PropertyDeclaration::Width(
                    specified::Size::LengthPercentage(NonNegative(width.clone())),
                ));
            }
            if let Some(height) = element
                .get_attr_for_layout(&ns!(), &local_name!("height"))
                .and_then(AttrValue::as_length_percentage)
            {
                push(PropertyDeclaration::Height(
                    specified::Size::LengthPercentage(NonNegative(height.clone())),
                ));
            }
        }
        let url_data = UrlExtraData(document.url_for_layout().get_arc());
        let parsing_mode =
            ParsingMode::ALLOW_UNITLESS_LENGTH | ParsingMode::ALLOW_ALL_NUMERIC_VALUES;
        let parser_context = ParserContext::new(
            Origin::Author,
            &url_data,
            Some(CssRuleType::Style),
            parsing_mode,
            document.quirks_mode(),
            Default::default(),
            None,
            None,
            Default::default(),
        );

        self.parse_svg_attribute(
            &parser_context,
            "fill",
            longhands::fill::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "fill-opacity",
            longhands::fill_opacity::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "fill-rule",
            longhands::fill_rule::parse_declared,
            push,
        );

        self.parse_svg_attribute(
            &parser_context,
            "stroke",
            longhands::stroke::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "stroke-width",
            longhands::stroke_width::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "stroke-linecap",
            longhands::stroke_linecap::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "stroke-linejoin",
            longhands::stroke_linejoin::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "stroke-dasharray",
            longhands::stroke_dasharray::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "stroke-dashoffset",
            longhands::stroke_dashoffset::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "stroke-miterlimit",
            longhands::stroke_miterlimit::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "stroke-opacity",
            longhands::stroke_opacity::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "display",
            longhands::display::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "visibility",
            longhands::visibility::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "opacity",
            longhands::opacity::parse_declared,
            push,
        );
        // local patch
        self.parse_svg_attribute(
            &parser_context,
            "stop-color",
            longhands::stop_color::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "stop-opacity",
            longhands::stop_opacity::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "clip-rule",
            longhands::clip_rule::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "text-anchor",
            longhands::text_anchor::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "paint-order",
            longhands::paint_order::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "pointer-events",
            longhands::pointer_events::parse_declared,
            push,
        );
        self.parse_svg_attribute(
            &parser_context,
            "cursor",
            longhands::cursor::parse_declared,
            push,
        );

        // local patch: <https://drafts.csswg.org/css-transforms/#svg-transform>
        // Of an outermost `<svg>`, which is a box of the page; inside it is resvg that reads
        // the attribute.
        if element.downcast::<SVGSVGElement>().is_some() &&
            self.upcast::<Node>()
                .parent_node_ref()
                .is_none_or(|parent| parent.downcast::<SVGElement>().is_none()) &&
            let Some(value) = element.get_attr_val_for_layout(&ns!(), &local_name!("transform"))
        {
            let value = css_transform(value).unwrap_or_else(|| value.to_owned());
            let mut parser = cssparser::Parser::new(&value);
            if let Ok(property) = parser.parse_entirely(|parse_input| {
                longhands::transform::parse_declared(&parser_context, parse_input)
            }) {
                push(property);
            }
        }

        // Parse geometry attributes based on element type
        // <circle>: https://svgwg.org/svg2-draft/shapes.html#CircleElement
        if element.downcast::<SVGCircleElement>().is_some() {
            self.parse_svg_attribute(&parser_context, "cx", longhands::cx::parse_declared, push);
            self.parse_svg_attribute(&parser_context, "cy", longhands::cy::parse_declared, push);
            self.parse_svg_attribute(&parser_context, "r", longhands::r::parse_declared, push);
        }
        // <ellipse>: https://svgwg.org/svg2-draft/shapes.html#EllipseElement
        if element.downcast::<SVGEllipseElement>().is_some() {
            self.parse_svg_attribute(&parser_context, "cx", longhands::cx::parse_declared, push);
            self.parse_svg_attribute(&parser_context, "cy", longhands::cy::parse_declared, push);
            self.parse_svg_attribute(&parser_context, "rx", longhands::rx::parse_declared, push);
            self.parse_svg_attribute(&parser_context, "ry", longhands::ry::parse_declared, push);
        }
        // <rect>: https://svgwg.org/svg2-draft/shapes.html#RectElement
        if element.downcast::<SVGRectElement>().is_some() {
            self.parse_svg_attribute(&parser_context, "x", longhands::x::parse_declared, push);
            self.parse_svg_attribute(&parser_context, "y", longhands::y::parse_declared, push);
            self.parse_svg_attribute(
                &parser_context,
                "width",
                longhands::width::parse_declared,
                push,
            );
            self.parse_svg_attribute(
                &parser_context,
                "height",
                longhands::height::parse_declared,
                push,
            );
            self.parse_svg_attribute(&parser_context, "rx", longhands::rx::parse_declared, push);
            self.parse_svg_attribute(&parser_context, "ry", longhands::ry::parse_declared, push);
        }
        // <image>: https://svgwg.org/svg2-draft/embedded.html#ImageElement
        if element.downcast::<SVGImageElement>().is_some() {
            self.parse_svg_attribute(&parser_context, "x", longhands::x::parse_declared, push);
            self.parse_svg_attribute(&parser_context, "y", longhands::y::parse_declared, push);
            self.parse_svg_attribute(
                &parser_context,
                "width",
                longhands::width::parse_declared,
                push,
            );
            self.parse_svg_attribute(
                &parser_context,
                "height",
                longhands::height::parse_declared,
                push,
            );
        }
        // <path>: https://svgwg.org/svg2-draft/paths.html#PathElement
        if element.downcast::<SVGPathElement>().is_some() {
            // The d CSS property only accepts `none` or `path(<string>)`,
            // but the SVG presentation attribute uses raw path data (e.g. "M0,0 L1,1").
            // Wrap the raw path data in `path("...")` so the CSS parser can handle it.
            if let Some(value) = element.get_attr_val_for_layout(&ns!(), &local_name!("d")) {
                if value.eq_ignore_ascii_case("none") {
                    let mut parser = cssparser::Parser::new(value);
                    if let Ok(property) =
                        parser.parse_entirely(|i| longhands::d::parse_declared(&parser_context, i))
                    {
                        push(property);
                    }
                } else {
                    let wrapped = format!("path(\"{}\")", value);
                    let mut parser = cssparser::Parser::new(&wrapped);
                    if let Ok(property) = parser.parse_entirely(|parse_input| {
                        longhands::d::parse_declared(&parser_context, parse_input)
                    }) {
                        push(property);
                    }
                }
            }
        }
    }

    fn parse_svg_attribute<F>(
        self,
        parser_context: &ParserContext,
        attr_name: &str,
        parse: F,
        push: &mut impl FnMut(PropertyDeclaration),
    ) where
        F: for<'i> FnOnce(
            &ParserContext,
            &mut cssparser::Parser<'i>,
        ) -> Result<PropertyDeclaration, style_traits::ParseError>,
    {
        let element = self.upcast::<Element>();
        if let Some(value) = element.get_attr_val_for_layout(&ns!(), &LocalName::from(attr_name)) {
            let mut parser = cssparser::Parser::new(value);
            if let Ok(property) =
                parser.parse_entirely(|parse_input| parse(parser_context, parse_input))
            {
                push(property);
            }
        }
    }
}

/// local patch: a `transform` attribute, whose numbers have no units, as CSS
/// has it.
fn css_transform(value: &str) -> Option<String> {
    let is_separator = |c: char| c.is_ascii_whitespace() || c == ',';
    let mut css = String::new();
    for function in value.split_inclusive(')') {
        let function = function.trim_matches(is_separator);
        if function.is_empty() {
            continue;
        }
        let (name, numbers) = function.strip_suffix(')')?.split_once('(')?;
        let numbers: Vec<f32> = numbers
            .split(is_separator)
            .filter(|number| !number.is_empty())
            .map(|number| number.parse().ok())
            .collect::<Option<_>>()?;
        css.push_str(&match (name.trim(), &numbers[..]) {
            ("matrix", [a, b, c, d, e, f]) => format!("matrix({a},{b},{c},{d},{e},{f})"),
            ("translate", [x]) => format!("translate({x}px)"),
            ("translate", [x, y]) => format!("translate({x}px,{y}px)"),
            ("scale", [scale]) => format!("scale({scale})"),
            ("scale", [x, y]) => format!("scale({x},{y})"),
            ("rotate", [angle]) => format!("rotate({angle}deg)"),
            ("rotate", [angle, x, y]) => format!(
                "translate({x}px,{y}px) rotate({angle}deg) translate({}px,{}px)",
                -x, -y
            ),
            ("skewX", [angle]) => format!("skewX({angle}deg)"),
            ("skewY", [angle]) => format!("skewY({angle}deg)"),
            _ => return None,
        });
    }
    (!css.is_empty()).then_some(css)
}
