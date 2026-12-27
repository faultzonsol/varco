/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix};
use js::context::JSContext;
use script_bindings::num::Finite;
use stylo_dom::ElementState;

use crate::dom::bindings::codegen::Bindings::DOMPointBinding::DOMPointInit;
use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::codegen::Bindings::SVGTextContentElementBinding::SVGTextContentElementMethods;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::geometry::dompoint::DOMPoint;
use crate::dom::geometry::domrect::DOMRect;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::svg::svgdata::{self, svg_attributes};
use crate::dom::svg::svgtextelement::SVGTextElement;
use crate::dom::svg::svggraphicselement::SVGGraphicsElement;

#[dom_struct]
pub(crate) struct SVGTextContentElement {
    svggraphicselement: SVGGraphicsElement,
}

impl SVGTextContentElement {
    pub(crate) fn new_inherited(
        tag_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGTextContentElement {
        SVGTextContentElement::new_inherited_with_state(
            ElementState::empty(),
            tag_name,
            prefix,
            document,
        )
    }

    pub(crate) fn new_inherited_with_state(
        state: ElementState,
        tag_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGTextContentElement {
        SVGTextContentElement {
            svggraphicselement: SVGGraphicsElement::new_inherited_with_state(
                state, tag_name, prefix, document,
            ),
        }
    }

    /// local patch: the characters of this text as usvg laid them
    /// out: those of its `<text>`, for a `<tspan>` in it.
    fn text_layout(&self, cx: &mut JSContext) -> Option<TextLayout> {
        let text = self
            .upcast::<Node>()
            .inclusive_ancestors(ShadowIncluding::No)
            .find_map(DomRoot::downcast::<SVGTextElement>)?;
        text.upcast::<SVGGraphicsElement>()
            .with_measured(cx, |measured| {
                let bbox = measured.bbox?;
                let bbox = (bbox.x(), bbox.y(), bbox.right(), bbox.bottom());
                measured.text.map(|text| TextLayout::new(text, bbox))
            })
            .flatten()
    }

    /// The text of an element not drawn, with its white space collapsed.
    fn collapsed_text_length(&self) -> usize {
        let text = self
            .upcast::<Node>()
            .GetTextContent()
            .map(|text| text.to_string())
            .unwrap_or_default();
        text.split_ascii_whitespace()
            .map(|word| word.encode_utf16().count() + 1)
            .sum::<usize>()
            .saturating_sub(1)
    }

    fn character(&self, cx: &mut JSContext, charnum: u32) -> Fallible<(f64, f64, f64, f64, f64)> {
        let layout = self.text_layout(cx).ok_or(Error::IndexSize(None))?;
        layout.character(charnum as usize).ok_or(Error::IndexSize(None))
    }
}

/// local patch: the characters of a `<text>`, in UTF-16 units as
/// SVG counts them.
struct TextLayout {
    length: usize,
    /// Per cluster (what the font draws as one): its first unit, how many
    /// it has, where it starts, how far it advances and its baseline.
    clusters: Vec<(usize, usize, f32, f32, f32)>,
    /// The rotation of each cluster, in degrees.
    rotations: Vec<f32>,
    top: f32,
    bottom: f32,
}

impl TextLayout {
    fn new(text: &resvg::usvg::Text, bbox: (f32, f32, f32, f32)) -> TextLayout {
        let content: String = text.chunks().iter().map(|chunk| chunk.text()).collect();
        let length = content.encode_utf16().count();
        let mut clusters = Vec::new();
        let mut rotations = Vec::new();
        let (mut byte, mut unit) = (0, 0);
        for glyph in text
            .layouted()
            .iter()
            .flat_map(|span| span.positioned_glyphs.iter())
        {
            // The glyphs after the first of a cluster repeat its text.
            if glyph.text.is_empty() || !content[byte..].starts_with(&glyph.text) {
                continue;
            }
            let units = glyph.text.encode_utf16().count();
            let transform = glyph.transform();
            clusters.push((unit, units, transform.tx, 0.0, transform.ty));
            rotations.push(transform.ky.atan2(transform.sx).to_degrees());
            byte += glyph.text.len();
            unit += units;
        }
        // A cluster advances to the next one on the line, the last to the
        // end of the text.
        let mut order: Vec<usize> = (0..clusters.len()).collect();
        order.sort_by(|a, b| clusters[*a].2.total_cmp(&clusters[*b].2));
        for (position, index) in order.iter().enumerate() {
            let end = order
                .get(position + 1)
                .map_or(bbox.2, |next| clusters[*next].2);
            clusters[*index].3 = (end - clusters[*index].2).max(0.0);
        }
        TextLayout { length, clusters, rotations, top: bbox.1, bottom: bbox.3 }
    }

    /// Start, end and baseline of a character, and top and bottom of its
    /// cell: the first unit of a cluster advances over all of it.
    fn character(&self, charnum: usize) -> Option<(f64, f64, f64, f64, f64)> {
        if charnum >= self.length {
            return None;
        }
        let (first, _, x, advance, baseline) = *self
            .clusters
            .iter()
            .rev()
            .find(|cluster| cluster.0 <= charnum)?;
        let (start, end) = if first == charnum {
            (x, x + advance)
        } else {
            (x + advance, x + advance)
        };
        Some((
            start as f64,
            end as f64,
            baseline as f64,
            self.top as f64,
            self.bottom as f64,
        ))
    }

    fn advance(&self, start: usize, end: usize) -> f32 {
        self.clusters
            .iter()
            .filter(|cluster| (start..end).contains(&cluster.0))
            .map(|cluster| cluster.3)
            .sum()
    }
}

/// local patch: what pages measure of an SVG text.
/// <https://svgwg.org/svg2-draft/text.html#InterfaceSVGTextContentElement>
impl SVGTextContentElementMethods<crate::DomTypeHolder> for SVGTextContentElement {
    // local patch: the SVG DOM, here and below.
    svg_attributes!(
        TextLength, SVGAnimatedLength("textLength", "0");
        LengthAdjust, SVGAnimatedEnumeration("lengthAdjust", svgdata::LENGTH_ADJUST, 1);
    );

    fn GetNumberOfChars(&self, cx: &mut JSContext) -> i32 {
        self.text_layout(cx)
            .map_or_else(|| self.collapsed_text_length(), |layout| layout.length)
            as i32
    }

    fn GetComputedTextLength(&self, cx: &mut JSContext) -> Finite<f32> {
        let length = self
            .text_layout(cx)
            .map_or(0.0, |layout| layout.advance(0, layout.length));
        Finite::new(length).unwrap_or(Finite::wrap(0.0))
    }

    fn GetSubStringLength(
        &self,
        cx: &mut JSContext,
        charnum: u32,
        nchars: u32,
    ) -> Fallible<Finite<f32>> {
        let layout = self.text_layout(cx).ok_or(Error::IndexSize(None))?;
        let start = charnum as usize;
        if start > layout.length {
            return Err(Error::IndexSize(None));
        }
        let end = start.saturating_add(nchars as usize).min(layout.length);
        Ok(Finite::new(layout.advance(start, end)).unwrap_or(Finite::wrap(0.0)))
    }

    fn GetStartPositionOfChar(
        &self,
        cx: &mut JSContext,
        charnum: u32,
    ) -> Fallible<DomRoot<DOMPoint>> {
        let (start, _, baseline, _, _) = self.character(cx, charnum)?;
        Ok(DOMPoint::new(cx, self.owner_window().upcast(), start, baseline, 0.0, 1.0))
    }

    fn GetEndPositionOfChar(
        &self,
        cx: &mut JSContext,
        charnum: u32,
    ) -> Fallible<DomRoot<DOMPoint>> {
        let (_, end, baseline, _, _) = self.character(cx, charnum)?;
        Ok(DOMPoint::new(cx, self.owner_window().upcast(), end, baseline, 0.0, 1.0))
    }

    fn GetExtentOfChar(&self, cx: &mut JSContext, charnum: u32) -> Fallible<DomRoot<DOMRect>> {
        let (start, end, _, top, bottom) = self.character(cx, charnum)?;
        Ok(DOMRect::new(
            cx,
            self.owner_window().upcast(),
            start,
            top,
            end - start,
            bottom - top,
        ))
    }

    /// local patch.
    fn GetRotationOfChar(&self, cx: &mut JSContext, charnum: u32) -> Fallible<Finite<f32>> {
        let layout = self.text_layout(cx).ok_or(Error::IndexSize(None))?;
        let charnum = charnum as usize;
        let rotation = (charnum < layout.length)
            .then(|| layout.clusters.iter().rposition(|cluster| cluster.0 <= charnum))
            .flatten()
            .and_then(|cluster| Finite::new(layout.rotations[cluster]));
        rotation.ok_or(Error::IndexSize(None))
    }

    fn GetCharNumAtPosition(&self, cx: &mut JSContext, point: &DOMPointInit) -> i32 {
        let Some(layout) = self.text_layout(cx) else {
            return -1;
        };
        if point.y < layout.top as f64 || point.y > layout.bottom as f64 {
            return -1;
        }
        layout
            .clusters
            .iter()
            .find(|(_, _, x, advance, _)| {
                (*x as f64..(*x + *advance) as f64).contains(&point.x)
            })
            .map_or(-1, |cluster| cluster.0 as i32)
    }
}

impl VirtualMethods for SVGTextContentElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGGraphicsElement>() as &dyn VirtualMethods)
    }
}
