/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the handle in the corner of a box with `resize`, as a textarea has:
//! dragged, it gives the box another `width` and `height`. Upstream has neither the property
//! nor the handle, which servo-layout draws.

use embedder_traits::Cursor;
use euclid::default::{Point2D, Size2D};
use js::context::JSContext;
use layout_api::BoxAreaType;
use script_bindings::codegen::GenericBindings::CSSStyleDeclarationBinding::CSSStyleDeclarationMethods;
use script_bindings::codegen::GenericBindings::HTMLElementBinding::HTMLElementMethods;
use script_bindings::inheritance::Castable;
use script_bindings::root::{Dom, DomRoot};
use style::properties::longhands::box_sizing::computed_value::T as BoxSizing;
use style::values::computed::{Overflow, Resize};

use crate::dom::htmlelement::HTMLElement;
use crate::dom::inputevent::HitTestResult;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::NodeTraits;
use crate::dom::{Element, Node};

/// The side of the square, in the corner of the padding box, that is dragged. The drawing in
/// servo-layout's display_list/mod.rs is inside it. A box does not get smaller than it.
const HANDLE: f32 = 15.0;

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct ResizeDragHandler {
    element: Dom<HTMLElement>,
    #[no_trace]
    start: Point2D<f32>,
    #[no_trace]
    start_size: Size2D<f32>,
    horizontal: bool,
    vertical: bool,
}

/// The box whose handle is under the pointer, and the ways it goes.
fn handle_at(hit: &HitTestResult) -> Option<(DomRoot<HTMLElement>, Resize)> {
    let point = hit.point_in_frame;
    hit.node
        .inclusive_ancestors(ShadowIncluding::Yes)
        .filter_map(DomRoot::downcast::<HTMLElement>)
        .find_map(|element| {
            let style = element.upcast::<Element>().style_without_reflow()?;
            let resize = style.get_box().resize;
            if resize == Resize::None || style.get_box().overflow_x == Overflow::Visible {
                return None;
            }
            let area = element.upcast::<Node>().padding_box_without_reflow()?;
            let (right, bottom) = (area.max_x().to_f32_px(), area.max_y().to_f32_px());
            let is_on_it = (right - HANDLE..=right).contains(&point.x) &&
                (bottom - HANDLE..=bottom).contains(&point.y);
            is_on_it.then_some((element, resize))
        })
}

/// The pointer's shape on a handle.
pub(crate) fn cursor_at(hit: &HitTestResult) -> Option<Cursor> {
    handle_at(hit).map(|(_, resize)| match resize {
        Resize::Horizontal => Cursor::EwResize,
        Resize::Vertical => Cursor::NsResize,
        _ => Cursor::SeResize,
    })
}

impl ResizeDragHandler {
    /// For a press at `hit`, if it is on a handle.
    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    pub(crate) fn new(hit: &HitTestResult) -> Option<Self> {
        let (element, resize) = handle_at(hit)?;
        let style = element.upcast::<Element>().style_without_reflow()?;
        let area = match style.get_position().box_sizing {
            BoxSizing::ContentBox => BoxAreaType::Content,
            BoxSizing::BorderBox => BoxAreaType::Border,
        };
        let size = element
            .owner_window()
            .box_area_query_without_reflow(element.upcast(), area, false)?
            .size;
        Some(Self {
            element: Dom::from_ref(&*element),
            start: hit.point_in_frame.to_untyped(),
            start_size: Size2D::new(size.width.to_f32_px(), size.height.to_f32_px()),
            horizontal: resize != Resize::Vertical,
            vertical: resize != Resize::Horizontal,
        })
    }

    pub(crate) fn still_connected(&self) -> bool {
        self.element.upcast::<Node>().is_connected()
    }

    /// The mouse moved: the box follows. `false` when it is there no more.
    pub(crate) fn moved(&self, cx: &mut JSContext, hit: &HitTestResult) -> bool {
        if !self.still_connected() {
            return false;
        }
        let size = self.start_size + (hit.point_in_frame.to_untyped() - self.start).to_size();
        let style = self.element.Style(cx);
        for (goes, name, length) in [
            (self.horizontal, "width", size.width),
            (self.vertical, "height", size.height),
        ] {
            if goes {
                let length = format!("{}px", length.max(HANDLE).round());
                let _ = style.SetProperty(cx, name.into(), length.into(), "".into());
            }
        }
        true
    }
}
