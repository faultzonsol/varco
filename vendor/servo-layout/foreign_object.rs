/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the HTML that a `<foreignObject>` puts in an inline `<svg>`, as the labels of
//! diagrams. The drawing itself is one picture that resvg makes, and knows no HTML: each of these is
//! laid out as a box of its own over the picture, moved as the drawing moves what is there.
//! <https://svgwg.org/svg2-draft/embedded.html#ForeignObjectElement>

use std::sync::Arc;

use app_units::Au;
use kurbo::Affine;
use layout_api::{LayoutElement, LayoutNode};
use malloc_size_of_derive::MallocSizeOf;
use script::layout_dom::{ServoDangerousStyleElement, ServoLayoutNode};
use servo_arc::Arc as ServoArc;
use style::properties::ComputedValues;
use style::selector_parser::PseudoElement;
use style::values::computed::{Display as StyloDisplay, Length, LengthPercentage, Size};
use style::values::generics::transform::{Matrix, Transform, TransformOperation, TransformOrigin};
use web_atoms::{LocalName, ns};

use crate::PropagatedBoxTreeData;
use crate::cell::ArcRefCell;
use crate::containing_block::{ContainingBlock, ContainingBlockSize};
use crate::context::LayoutContext;
use crate::dom::{LayoutBox, NodeExt};
use crate::dom_traversal::{Contents, NodeAndStyleInfo, NonReplacedContents};
use crate::formatting_contexts::IndependentFormattingContext;
use crate::fragment_tree::{
    BaseFragmentInfo, BoxFragment, Fragment, FragmentAndLogicalRect, FragmentChildren,
    FragmentFlags, PhysicalBoxSides,
};
use crate::geom::{LogicalRect, LogicalVec2, PhysicalPoint, PhysicalRect, PhysicalSize};
use crate::positioned::PositioningContext;
use crate::sizing::{LazySize, SizeConstraint};
use crate::style_ext::DisplayInside;

/// What the `viewBox` and `preserveAspectRatio` of an `<svg>` say.
#[derive(Clone, Debug, MallocSizeOf)]
struct ViewBox {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    /// Where the room left goes, 0 to 1 each way. `None` for `none`: it is stretched.
    align: Option<(f64, f64)>,
    slice: bool,
}

impl ViewBox {
    fn of(node: ServoLayoutNode<'_>) -> Option<Self> {
        let numbers: Vec<f64> = attribute(node, "viewBox")?
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|number| !number.is_empty())
            .map_while(|number| number.parse().ok())
            .collect();
        let [x, y, width, height] = numbers[..] else {
            return None;
        };
        if !(width > 0. && height > 0.) {
            return None;
        }
        let fit = attribute(node, "preserveAspectRatio").unwrap_or_default();
        let mut words = fit.split_ascii_whitespace();
        let align = words.next().unwrap_or("xMidYMid");
        let share = |min: &str, max: &str| {
            if align.contains(min) {
                0.
            } else if align.contains(max) {
                1.
            } else {
                0.5
            }
        };
        Some(Self {
            x,
            y,
            width,
            height,
            align: (align != "none").then(|| (share("xMin", "xMax"), share("YMin", "YMax"))),
            slice: words.next() == Some("slice"),
        })
    }

    /// From its own units to a box of this size.
    fn to_box(&self, width: f64, height: f64) -> Affine {
        let (sx, sy) = (width / self.width, height / self.height);
        let (sx, sy, dx, dy) = match self.align {
            Some((x, y)) => {
                let scale = if self.slice { sx.max(sy) } else { sx.min(sy) };
                let dx = (width - self.width * scale) * x;
                (scale, scale, dx, (height - self.height * scale) * y)
            },
            None => (sx, sy, 0., 0.),
        };
        Affine::translate((dx, dy)) *
            Affine::scale_non_uniform(sx, sy) *
            Affine::translate((-self.x, -self.y))
    }
}

/// So many units, and a part of the area it is in.
#[derive(Clone, Copy, Debug, Default, MallocSizeOf)]
struct Measure {
    units: f64,
    part: f64,
}

impl Measure {
    fn of(node: ServoLayoutNode<'_>, name: &str) -> Option<Self> {
        let value = attribute(node, name)?;
        let value = value.trim();
        if let Some(percent) = value.strip_suffix('%') {
            let part = percent.trim().parse::<f64>().ok()? / 100.;
            return Some(Self { units: 0., part });
        }
        let units = value
            .strip_suffix("px")
            .unwrap_or(value)
            .trim()
            .parse()
            .ok()?;
        Some(Self { units, part: 0. })
    }

    /// The size that the page's CSS gives, if it does.
    fn of_size(size: &Size) -> Option<Self> {
        let Size::LengthPercentage(size) = size else {
            return None;
        };
        let units = size.0.resolve(Length::new(0.)).px() as f64;
        let part = size.0.resolve(Length::new(1.)).px() as f64 - units;
        Some(Self { units, part })
    }

    fn in_area(self, area: f64) -> f64 {
        self.units + self.part * area
    }
}

#[derive(Debug, MallocSizeOf)]
pub(crate) struct ForeignObject {
    context: ArcRefCell<IndependentFormattingContext>,
    x: Measure,
    y: Measure,
    width: Measure,
    height: Measure,
    /// What the elements between it and the `<svg>` do to it.
    #[ignore_malloc_size_of = "six numbers"]
    transform: Affine,
    opacity: f32,
}

/// All that an outermost `<svg>` has of these.
#[derive(Debug, Default, MallocSizeOf)]
pub(crate) struct ForeignObjects {
    view_box: Option<ViewBox>,
    objects: Vec<ForeignObject>,
}

/// An attribute of an SVG element.
fn attribute<'dom>(node: ServoLayoutNode<'dom>, name: &str) -> Option<String> {
    let element = node.as_element()?;
    element
        .attribute_as_str(&ns!(), &LocalName::from(name))
        .map(str::to_owned)
}

/// The page's `transform` for an element of the drawing, or else its attribute's.
fn transform_of(node: ServoLayoutNode<'_>, style: &ComputedValues) -> Affine {
    let list = &style.get_box().transform;
    if list.0.is_empty() {
        let transform = attribute(node, "transform")
            .and_then(|value| value.parse::<svgtypes::Transform>().ok());
        return transform.map_or(Affine::IDENTITY, |t| {
            Affine::new([t.a, t.b, t.c, t.d, t.e, t.f])
        });
    }
    // A percentage is of a box that is not known here: as if there was none.
    let Ok((matrix, _)) = list.to_transform_3d_matrix(None) else {
        return Affine::IDENTITY;
    };
    let origin = &style.get_box().transform_origin;
    let origin = (
        origin.horizontal.resolve(Length::new(0.)).px() as f64,
        origin.vertical.resolve(Length::new(0.)).px() as f64,
    );
    Affine::translate(origin) *
        Affine::new(
            [
                matrix.m11, matrix.m12, matrix.m21, matrix.m22, matrix.m41, matrix.m42,
            ]
            .map(f64::from),
        ) *
        Affine::translate((-origin.0, -origin.1))
}

impl ForeignObjects {
    pub(crate) fn construct(
        context: &LayoutContext,
        svg: &NodeAndStyleInfo,
        propagated_data: PropagatedBoxTreeData,
    ) -> Self {
        let mut found = Self {
            view_box: ViewBox::of(svg.node),
            objects: Vec::new(),
        };
        found.collect(context, svg.node, Affine::IDENTITY, 1., propagated_data);
        found
    }

    pub(crate) fn subtree_size(&self) -> usize {
        self.objects
            .iter()
            .map(|object| object.context.borrow().subtree_size())
            .sum()
    }

    pub(crate) fn contexts(
        &self,
    ) -> impl Iterator<Item = &ArcRefCell<IndependentFormattingContext>> {
        self.objects.iter().map(|object| &object.context)
    }

    fn collect(
        &mut self,
        context: &LayoutContext,
        parent: ServoLayoutNode<'_>,
        transform: Affine,
        opacity: f32,
        propagated_data: PropagatedBoxTreeData,
    ) {
        // The first of a `<switch>` is the one shown: the rest is for who does not know it.
        let in_switch = parent
            .as_element()
            .is_some_and(|parent| &**parent.local_name() == "switch");
        for node in parent.flat_tree_children() {
            let Some(element) = node.as_element() else {
                continue;
            };
            let name = element.local_name().clone();
            let is_object = &*name == "foreignObject";
            if !is_object && !matches!(&*name, "g" | "a" | "svg" | "switch") {
                if in_switch {
                    break;
                }
                continue;
            }
            let style = node.style(&context.style_context);
            if style.get_box().display == StyloDisplay::None {
                continue;
            }
            let mut inside = transform * transform_of(node, &style);
            if is_object {
                self.objects.push(ForeignObject::construct(
                    context,
                    NodeAndStyleInfo::new(node, style),
                    inside,
                    opacity,
                    propagated_data,
                ));
                if in_switch {
                    break;
                }
                continue;
            }
            if &*name == "svg" {
                let measure = |name| Measure::of(node, name).map(|measure| measure.units);
                inside *= Affine::translate((
                    measure("x").unwrap_or_default(),
                    measure("y").unwrap_or_default(),
                ));
                if let Some(view_box) = ViewBox::of(node) {
                    let width = measure("width").filter(|width| *width > 0.);
                    let height = measure("height").filter(|height| *height > 0.);
                    inside *= view_box.to_box(
                        width.unwrap_or(view_box.width),
                        height.unwrap_or(view_box.height),
                    );
                }
            }
            let opacity = opacity * style.get_effects().opacity;
            self.collect(context, node, inside, opacity, propagated_data);
            if in_switch {
                break;
            }
        }
    }

    /// Their boxes, in an `<svg>` whose contents have this size.
    pub(crate) fn layout(
        &self,
        layout_context: &LayoutContext,
        svg_style: &ServoArc<ComputedValues>,
        size: PhysicalSize<Au>,
    ) -> FragmentChildren {
        if self.objects.is_empty() {
            return FragmentChildren::default();
        }
        let (width, height) = (size.width.to_f64_px(), size.height.to_f64_px());
        let to_box = self
            .view_box
            .as_ref()
            .map_or(Affine::IDENTITY, |view_box| view_box.to_box(width, height));
        let area = self.view_box.as_ref().map_or((width, height), |view_box| {
            (view_box.width, view_box.height)
        });
        let writing_mode = svg_style.writing_mode;
        let rect = PhysicalRect::new(PhysicalPoint::origin(), size);
        let logical_rect = LogicalRect::from_physical(
            rect,
            writing_mode,
            LogicalVec2::from_physical_size(&size, writing_mode),
        );
        let boxes = self.objects.iter().map(|object| {
            let fragment = object.layout(layout_context, svg_style, rect, to_box, area);
            FragmentAndLogicalRect::new(Fragment::Box(Arc::new(fragment)), logical_rect)
        });
        FragmentChildren::Logical(boxes.collect())
    }
}

impl ForeignObject {
    fn construct(
        context: &LayoutContext,
        info: NodeAndStyleInfo<'_>,
        transform: Affine,
        opacity: f32,
        propagated_data: PropagatedBoxTreeData,
    ) -> Self {
        let measure = |name| Measure::of(info.node, name);
        let (x, y) = (measure("x"), measure("y"));
        let (width, height) = (measure("width"), measure("height"));
        let mut inner = IndependentFormattingContext::construct(
            context,
            &info,
            DisplayInside::FlowRoot {
                is_list_item: false,
            },
            Contents::NonReplaced(NonReplacedContents::OfElement),
            propagated_data,
        );
        // Whatever its `display` (`inline`, as the page has it), it is a block with what is in
        // it, and is painted at once, as an item of a flex container is.
        inner
            .base
            .base_fragment_info
            .flags
            .insert(FragmentFlags::IS_FLEX_OR_GRID_ITEM);
        let inner = ArcRefCell::new(inner);
        info.node.box_slot().set(LayoutBox::Widget(inner.clone()));
        Self {
            context: inner,
            x: x.unwrap_or_default(),
            y: y.unwrap_or_default(),
            width: width.unwrap_or_default(),
            height: height.unwrap_or_default(),
            transform,
            opacity,
        }
    }

    /// The box of this element, in one as large as the drawing that has the transform: the
    /// style of the first is the page's, and may change by itself.
    fn layout(
        &self,
        layout_context: &LayoutContext,
        svg_style: &ServoArc<ComputedValues>,
        drawing: PhysicalRect<Au>,
        to_box: Affine,
        area: (f64, f64),
    ) -> BoxFragment {
        let context = self.context.borrow();
        let style = context.style().clone();
        // The page's CSS goes before the attributes.
        let position = style.get_position();
        let width = Measure::of_size(&position.width).unwrap_or(self.width);
        let height = Measure::of_size(&position.height).unwrap_or(self.height);
        let content_rect = PhysicalRect::new(
            PhysicalPoint::new(
                Au::from_f64_px(self.x.in_area(area.0)),
                Au::from_f64_px(self.y.in_area(area.1)),
            ),
            PhysicalSize::new(
                Au::from_f64_px(width.in_area(area.0).max(0.)),
                Au::from_f64_px(height.in_area(area.1).max(0.)),
            ),
        );
        let size = LogicalVec2::from_physical_size(&content_rect.size, style.writing_mode);
        let containing_block = ContainingBlock {
            size: ContainingBlockSize::new(size.inline, SizeConstraint::Definite(size.block)),
            style: &style,
        };
        let mut positioning_context = PositioningContext::default();
        let layout = context.layout(
            layout_context,
            &mut positioning_context,
            &containing_block,
            &containing_block,
            None,
            &LazySize::intrinsic(),
        );
        let mut inner = BoxFragment::new(
            context.base_fragment_info(),
            style.clone(),
            layout.fragments,
            content_rect,
            PhysicalBoxSides::default(),
            layout.specific_layout_info,
        );
        positioning_context.layout_collected_children(layout_context, &mut inner);
        let inner = Fragment::Box(Arc::new(inner));
        context.base.set_fragment(inner.clone());

        let style = self.style_of_transform(layout_context, svg_style, to_box * self.transform);
        let rect = LogicalRect::from_physical(
            content_rect,
            style.writing_mode,
            LogicalVec2::from_physical_size(&drawing.size, style.writing_mode),
        );
        let mut outer = BoxFragment::new(
            BaseFragmentInfo::anonymous(),
            style,
            FragmentChildren::Logical(vec![FragmentAndLogicalRect::new(inner, rect)]),
            drawing,
            PhysicalBoxSides::default(),
            None,
        );
        positioning_context.layout_collected_children(layout_context, &mut outer);
        outer
    }

    fn style_of_transform(
        &self,
        layout_context: &LayoutContext,
        svg_style: &ServoArc<ComputedValues>,
        transform: Affine,
    ) -> ServoArc<ComputedValues> {
        let context = &layout_context.style_context;
        let mut style = context
            .stylist
            .style_for_anonymous::<ServoDangerousStyleElement>(
                &context.guards,
                &PseudoElement::ServoAnonymousBox,
                svg_style,
            );
        if ServoArc::get_mut(&mut style).is_none() {
            style = style.clone_with_flags(style.flags, Some(&PseudoElement::ServoAnonymousBox));
        }
        let Some(own) = ServoArc::get_mut(&mut style) else {
            return style;
        };
        let [a, b, c, d, e, f] = transform.as_coeffs().map(|number| number as f32);
        let box_style = own.mutate_box();
        box_style.set_display(StyloDisplay::Block);
        box_style.set_transform(Transform(
            vec![TransformOperation::Matrix(Matrix { a, b, c, d, e, f })].into(),
        ));
        box_style.set_transform_origin(TransformOrigin::new(
            LengthPercentage::new_length(Length::new(0.)),
            LengthPercentage::new_length(Length::new(0.)),
            Length::new(0.),
        ));
        own.mutate_effects().set_opacity(self.opacity);
        style
    }
}
