/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: CSS `mask-image`.
//!
//! Servo parses the `mask-*` properties (behind
//! `layout.css.masking.enabled`) but never paints them, so every icon drawn as
//! `background-color` + `mask-image: url(icon.svg)` (as most
//! sites do) came out as a solid square. Here the first mask layer, when it is
//! an image, becomes a WebRender image-mask clip on the element's stacking
//! context, placed by `mask-origin`, `mask-size` and `mask-position` the way
//! backgrounds are; a linear or radial gradient as an SVG image of it
//! (`gradient::Plain::svg_data_url`).
//!
//! gradients in more than one layer, or with a `mask-clip` or a
//! `mask-composite` of their own (the ring of a gradient border is a box less
//! its content), are drawn here instead, into a mask of the box's size kept
//! by [`DrawnMasks`]; so is a `clip-path` that is a `polygon()` or a
//! `path()`, which WebRender has no clip for ([`shape_mask`]).
//!
//! Not handled (the element then paints unmasked, as before): conic
//! gradients, and for images `mask-repeat` tiling, `mask-mode: luminance`,
//! `mask-clip`, `mask-composite` and layers past the first.

use std::hash::{Hash, Hasher};

use app_units::Au;
use euclid::Vector2D;
use paint_api::{CrossProcessPaintApi, SerializableImageData};
use rustc_hash::{FxHashMap, FxHasher};
use servo_base::generic_channel::GenericSharedMemory;
use servo_base::id::WebViewId;
use style::computed_values::mask_clip::single_value::T as MaskClip;
use style::computed_values::mask_composite::single_value::T as MaskComposite;
use style::computed_values::mask_mode::single_value::T as MaskMode;
use style::computed_values::mask_origin::single_value::T as MaskOrigin;
use style::properties::ComputedValues;
use style::values::computed::background::BackgroundSize as Size;
use style::values::computed::basic_shape::{BasicShape, ClipPath};
use style::values::computed::{Image, Length};
use style::values::generics::basic_shape::{
    FillRule, GenericPathOrShapeFunction, ShapeBox, ShapeGeometryBox,
};
use style::values::specified::background::BackgroundRepeatKeyword;
use style_traits::ToCss;
use tiny_skia::{IntSize, Mask, Path, PathBuilder, Transform};
use webrender_api::units::{LayoutPoint, LayoutRect, LayoutSize};
use webrender_api::{BorderRadius, ImageDescriptor, ImageDescriptorFlags, ImageFormat, ImageKey};

use super::conversions::ToWebRender;
use super::{BuilderForBoxFragment, gradient, offset_radii};
use crate::replaced::NaturalSizes;

/// The value of layer `index`: a shorter list starts over.
fn cycle<T>(values: &[T], index: usize) -> Option<&T> {
    values.get(index % values.len().max(1))
}

/// Where the image of mask layer `index` goes, in the coordinates of
/// `fragment_builder`'s rects. `None` when it would be empty.
pub(super) fn layer_rect(
    style: &ComputedValues,
    fragment_builder: &BuilderForBoxFragment,
    natural: NaturalSizes,
    index: usize,
) -> Option<LayoutRect> {
    let svg = style.get_svg();
    let area = match cycle(&svg.mask_origin.0, index) {
        Some(MaskOrigin::ContentBox) => *fragment_builder.content_rect(),
        Some(MaskOrigin::PaddingBox) => *fragment_builder.padding_rect(),
        _ => fragment_builder.border_rect,
    };
    if area.is_empty() {
        return None;
    }

    let fit = |cover: bool| {
        let mut size = area.size();
        if let Some(ratio) = natural.ratio {
            let area_ratio = size.width / size.height;
            let fit_width = if cover {
                area_ratio > ratio
            } else {
                area_ratio <= ratio
            };
            if fit_width {
                size.height = size.width / ratio;
            } else {
                size.width = size.height * ratio;
            }
        }
        size
    };

    let tile = match cycle(&svg.mask_size.0, index) {
        Some(Size::Contain) => fit(false),
        Some(Size::Cover) => fit(true),
        Some(Size::ExplicitSize { width, height }) => {
            let mut w = width
                .non_auto()
                .map(|lp| lp.0.to_used_value(Au::from_f32_px(area.width())));
            let mut h = height
                .non_auto()
                .map(|lp| lp.0.to_used_value(Au::from_f32_px(area.height())));
            if w.is_none() && h.is_none() {
                w = natural.width;
                h = natural.height;
            }
            match (w, h) {
                (Some(w), Some(h)) => LayoutSize::new(w.to_f32_px(), h.to_f32_px()),
                (Some(w), None) => {
                    let h = natural
                        .ratio
                        .map(|r| w.scale_by(1.0 / r))
                        .or(natural.height)
                        .unwrap_or(Au::from_f32_px(area.height()));
                    LayoutSize::new(w.to_f32_px(), h.to_f32_px())
                },
                (None, Some(h)) => {
                    let w = natural
                        .ratio
                        .map(|r| h.scale_by(r))
                        .or(natural.width)
                        .unwrap_or(Au::from_f32_px(area.width()));
                    LayoutSize::new(w.to_f32_px(), h.to_f32_px())
                },
                (None, None) => fit(false),
            }
        },
        None => natural
            .width
            .zip(natural.height)
            .map(|(w, h)| LayoutSize::new(w.to_f32_px(), h.to_f32_px()))
            .unwrap_or_else(|| fit(false)),
    };
    if tile.width <= 0.0 || tile.height <= 0.0 {
        return None;
    }

    let x = cycle(&svg.mask_position_x.0, index).map_or(0.0, |p| {
        p.to_used_value(Au::from_f32_px(area.width() - tile.width))
            .to_f32_px()
    });
    let y = cycle(&svg.mask_position_y.0, index).map_or(0.0, |p| {
        p.to_used_value(Au::from_f32_px(area.height() - tile.height))
            .to_f32_px()
    });
    Some(LayoutRect::from_origin_and_size(
        area.min + Vector2D::new(x, y),
        tile,
    ))
}

/// The masks drawn for the display lists of a page, by what they are drawn
/// from: the next display list finds them again.
pub(crate) struct DrawnMasks {
    paint_api: CrossProcessPaintApi,
    webview_id: WebViewId,
    masks: FxHashMap<u64, DrawnMask>,
}

struct DrawnMask {
    key: ImageKey,
    /// How many display lists in a row have done without it.
    unused: u8,
}

/// A mask to draw, and what tells it from another in few words.
pub(super) struct MaskToDraw<'a> {
    /// The place on the page it covers.
    pub rect: LayoutRect,
    /// All that the picture depends on, but for its size.
    description: String,
    draw: Box<dyn Fn(MaskScale) -> Option<Mask> + 'a>,
}

/// From the page's pixels to those of a mask that starts at `origin`.
#[derive(Clone, Copy)]
struct MaskScale {
    origin: LayoutPoint,
    scale: f32,
    size: IntSize,
}

impl MaskScale {
    fn transform(self) -> Transform {
        Transform::from_translate(-self.origin.x, -self.origin.y).post_scale(self.scale, self.scale)
    }
}

impl DrawnMasks {
    /// No side of a mask is longer than this: a taller box has a coarser one.
    const LONGEST_SIDE: f32 = 4096.;

    pub(crate) fn new(paint_api: CrossProcessPaintApi, webview_id: WebViewId) -> Self {
        Self {
            paint_api,
            webview_id,
            masks: Default::default(),
        }
    }

    /// The image of `mask`, drawn unless the page has it already, and the
    /// place it covers.
    pub(super) fn image(
        &mut self,
        mask: &MaskToDraw,
        device_pixel_ratio: f32,
    ) -> Option<(ImageKey, LayoutRect)> {
        let longest = mask.rect.width().max(mask.rect.height());
        let scale = device_pixel_ratio.min(Self::LONGEST_SIDE / longest.max(1.));
        let size = IntSize::from_wh(
            (mask.rect.width() * scale).ceil() as u32,
            (mask.rect.height() * scale).ceil() as u32,
        )?;
        // Whole pixels: the edge of the picture is not the edge of the shape.
        let rect = LayoutRect::from_origin_and_size(
            mask.rect.min,
            LayoutSize::new(size.width() as f32 / scale, size.height() as f32 / scale),
        );

        let mut hasher = FxHasher::default();
        (&mask.description, size.width(), size.height(), scale.to_bits()).hash(&mut hasher);
        let id = hasher.finish();
        if let Some(known) = self.masks.get_mut(&id) {
            known.unused = 0;
            return Some((known.key, rect));
        }
        let drawn = (mask.draw)(MaskScale {
            origin: mask.rect.min,
            scale,
            size,
        })?;
        let key = self
            .paint_api
            .generate_image_key_blocking(self.webview_id)?;
        self.paint_api.add_image(
            key,
            ImageDescriptor::new(
                size.width() as i32,
                size.height() as i32,
                ImageFormat::RGBA8,
                ImageDescriptorFlags::empty(),
            ),
            // WebRender reads a mask's fourth channel.
            SerializableImageData::Raw(GenericSharedMemory::from_bytes(
                &drawn
                    .data()
                    .iter()
                    .flat_map(|opacity| [*opacity; 4])
                    .collect::<Vec<u8>>(),
            )),
            false,
        );
        self.masks.insert(id, DrawnMask { key, unused: 0 });
        Some((key, rect))
    }

    /// A display list is built: what neither it nor the one before uses goes.
    pub(crate) fn display_list_built(&mut self) {
        let paint_api = &self.paint_api;
        self.masks.retain(|_, mask| {
            mask.unused += 1;
            let keep = mask.unused <= 2;
            if !keep {
                paint_api.delete_image(mask.key);
            }
            keep
        });
    }
}

impl Drop for DrawnMasks {
    fn drop(&mut self) {
        for mask in self.masks.values() {
            self.paint_api.delete_image(mask.key);
        }
    }
}

/// A box with round corners.
fn rounded_box(rect: LayoutRect, radii: BorderRadius) -> Option<Path> {
    // The part of a corner's radius its curve's handles leave out.
    const K: f32 = 1. - 0.552_284_8;
    let (l, t, r, b) = (rect.min.x, rect.min.y, rect.max.x, rect.max.y);
    let (tl, tr, br, bl) = (
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    );
    let mut path = PathBuilder::new();
    path.move_to(l + tl.width, t);
    path.line_to(r - tr.width, t);
    path.cubic_to(
        r - tr.width * K,
        t,
        r,
        t + tr.height * K,
        r,
        t + tr.height,
    );
    path.line_to(r, b - br.height);
    path.cubic_to(
        r,
        b - br.height * K,
        r - br.width * K,
        b,
        r - br.width,
        b,
    );
    path.line_to(l + bl.width, b);
    path.cubic_to(
        l + bl.width * K,
        b,
        l,
        b - bl.height * K,
        l,
        b - bl.height,
    );
    path.line_to(l, t + tl.height);
    path.cubic_to(
        l,
        t + tl.height * K,
        l + tl.width * K,
        t,
        l + tl.width,
        t,
    );
    path.close();
    path.finish()
}

/// The mask of the element's `mask-*` layers together, when a single image
/// on the whole box does not say it and all of them are gradients.
/// <https://drafts.fxtf.org/css-masking-1/#mask-layer>
pub(super) fn composed_mask<'a>(
    style: &'a ComputedValues,
    fragment_builder: &BuilderForBoxFragment,
) -> Option<MaskToDraw<'a>> {
    let svg = style.get_svg();
    let count = svg.mask_image.0.len();
    if svg.mask_image.0.iter().all(|image| matches!(image, Image::None)) {
        return None;
    }
    let clip = |index| cycle(&svg.mask_clip.0, index).copied();
    if count == 1 && matches!(clip(0), None | Some(MaskClip::BorderBox)) {
        return None;
    }

    let border_radii = fragment_builder.border_radius();
    let border = fragment_builder.fragment.border().to_webrender();
    let padding = (fragment_builder.fragment.border() + fragment_builder.fragment.padding())
        .to_webrender();

    struct Layer {
        /// `None` paints nothing.
        gradient: Option<(gradient::Plain, LayoutRect)>,
        clip: Path,
        composite: MaskComposite,
        repeats: (bool, bool),
        luminance: bool,
    }
    let mut layers = Vec::with_capacity(count);
    let mut description = String::from("mask");
    for (index, image) in svg.mask_image.0.iter().enumerate() {
        let gradient = match image {
            Image::None => None,
            Image::Gradient(gradient) => {
                match layer_rect(style, fragment_builder, NaturalSizes::empty(), index) {
                    Some(rect) => Some((gradient::plain(style, gradient, rect.size())?, rect)),
                    None => None,
                }
            },
            _ => return None,
        };
        let (clip_rect, radii) = match clip(index) {
            Some(MaskClip::ContentBox) => (
                *fragment_builder.content_rect(),
                offset_radii(border_radii, -padding),
            ),
            Some(MaskClip::PaddingBox) => (
                *fragment_builder.padding_rect(),
                offset_radii(border_radii, -border),
            ),
            _ => (fragment_builder.border_rect, border_radii),
        };
        let composite = cycle(&svg.mask_composite.0, index)
            .copied()
            .unwrap_or(MaskComposite::Add);
        let repeats = cycle(&svg.mask_repeat.0, index).map_or((true, true), |repeat| {
            (
                repeat.0 != BackgroundRepeatKeyword::NoRepeat,
                repeat.1 != BackgroundRepeatKeyword::NoRepeat,
            )
        });
        let luminance = cycle(&svg.mask_mode.0, index) == Some(&MaskMode::Luminance);
        let origin = fragment_builder.border_rect.min.to_vector();
        description.push_str(&format!(
            "|{} {:?} {:?} {radii:?} {composite:?} {repeats:?} {luminance}",
            image.to_css_string(),
            gradient.as_ref().map(|(_, rect)| rect.translate(-origin)),
            clip_rect.translate(-origin),
        ));
        layers.push(Layer {
            gradient,
            clip: rounded_box(clip_rect, radii)?,
            composite,
            repeats,
            luminance,
        });
    }

    let draw = move |to: MaskScale| {
        let mut result: Option<Mask> = None;
        // From the bottom: each layer goes on those below it.
        for layer in layers.iter().rev() {
            let mut mask = Mask::new(to.size.width(), to.size.height())?;
            if let Some((gradient, rect)) = &layer.gradient {
                mask.fill_path(
                    &layer.clip,
                    tiny_skia::FillRule::Winding,
                    true,
                    to.transform(),
                );
                paint_gradient(&mut mask, gradient, *rect, layer.repeats, layer.luminance, to);
            }
            if let Some(below) = result {
                for (s, d) in mask.data_mut().iter_mut().zip(below.data()) {
                    let (source, below) = (*s as f32 / 255., *d as f32 / 255.);
                    let value = match layer.composite {
                        MaskComposite::Add => source + below * (1. - source),
                        MaskComposite::Subtract => source * (1. - below),
                        MaskComposite::Intersect => source * below,
                        MaskComposite::Exclude => source * (1. - below) + below * (1. - source),
                    };
                    *s = (value * 255.).round() as u8;
                }
            }
            result = Some(mask);
        }
        result
    };
    Some(MaskToDraw {
        rect: fragment_builder.border_rect,
        description,
        draw: Box::new(draw),
    })
}

/// Lower `mask` to the opacity of `gradient`, laid in tiles of `rect`.
fn paint_gradient(
    mask: &mut Mask,
    gradient: &gradient::Plain,
    rect: LayoutRect,
    repeats: (bool, bool),
    luminance: bool,
    to: MaskScale,
) {
    let opacity = |color: webrender_api::ColorF| {
        if luminance {
            color.a * (0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b)
        } else {
            color.a
        }
    };
    let whole = gradient.one_color().map(opacity);
    let width = to.size.width() as usize;
    for (index, value) in mask.data_mut().iter_mut().enumerate() {
        if *value == 0 {
            continue;
        }
        let x = to.origin.x + ((index % width) as f32 + 0.5) / to.scale - rect.min.x;
        let y = to.origin.y + ((index / width) as f32 + 0.5) / to.scale - rect.min.y;
        let outside = (!repeats.0 && !(0. ..=rect.width()).contains(&x)) ||
            (!repeats.1 && !(0. ..=rect.height()).contains(&y));
        let alpha = if outside {
            0.
        } else {
            whole.unwrap_or_else(|| {
                opacity(gradient.color_at(LayoutPoint::new(
                    x.rem_euclid(rect.width()),
                    y.rem_euclid(rect.height()),
                )))
            })
        };
        *value = (*value as f32 * alpha.clamp(0., 1.)).round() as u8;
    }
}

/// The mask of a `clip-path` that is a `polygon()` or a `path()`.
/// <https://drafts.csswg.org/css-shapes/#funcdef-basic-shape-polygon>
pub(super) fn shape_mask<'a>(
    clip_path: &ClipPath,
    fragment_builder: &BuilderForBoxFragment,
) -> Option<MaskToDraw<'a>> {
    let ClipPath::Shape(shape, geometry_box) = clip_path else {
        return None;
    };
    let area = match geometry_box {
        ShapeGeometryBox::ShapeBox(ShapeBox::ContentBox) => *fragment_builder.content_rect(),
        ShapeGeometryBox::ShapeBox(ShapeBox::PaddingBox) => *fragment_builder.padding_rect(),
        ShapeGeometryBox::ShapeBox(ShapeBox::MarginBox) => *fragment_builder.margin_rect(),
        _ => fragment_builder.border_rect,
    };
    let (path, fill) = match &**shape {
        BasicShape::Polygon(polygon) => {
            let (width, height) = (Length::new(area.width()), Length::new(area.height()));
            let mut path = PathBuilder::new();
            for (index, point) in polygon.coordinates.iter().enumerate() {
                let x = area.min.x + point.0.resolve(width).px();
                let y = area.min.y + point.1.resolve(height).px();
                if index == 0 {
                    path.move_to(x, y);
                } else {
                    path.line_to(x, y);
                }
            }
            path.close();
            (path.finish(), polygon.fill)
        },
        BasicShape::PathOrShape(GenericPathOrShapeFunction::Path(data)) => {
            let mut text = String::new();
            data.path
                .to_css(&mut style_traits::CssWriter::new(&mut text), false)
                .ok()?;
            let mut path = PathBuilder::new();
            let at = |point: kurbo::Point| (area.min.x + point.x as f32, area.min.y + point.y as f32);
            for element in kurbo::BezPath::from_svg(&text).ok()? {
                match element {
                    kurbo::PathEl::MoveTo(p) => path.move_to(at(p).0, at(p).1),
                    kurbo::PathEl::LineTo(p) => path.line_to(at(p).0, at(p).1),
                    kurbo::PathEl::QuadTo(a, p) => {
                        path.quad_to(at(a).0, at(a).1, at(p).0, at(p).1)
                    },
                    kurbo::PathEl::CurveTo(a, b, p) => {
                        path.cubic_to(at(a).0, at(a).1, at(b).0, at(b).1, at(p).0, at(p).1)
                    },
                    kurbo::PathEl::ClosePath => path.close(),
                }
            }
            (path.finish(), data.fill)
        },
        _ => return None,
    };
    let rule = match fill {
        FillRule::Nonzero => tiny_skia::FillRule::Winding,
        FillRule::Evenodd => tiny_skia::FillRule::EvenOdd,
    };
    // Without an inside (a polygon folded into a line) nothing shows.
    let rect = path.as_ref().map_or(
        LayoutRect::from_origin_and_size(area.min, LayoutSize::new(1., 1.)),
        |path| {
            let bounds = path.bounds();
            LayoutRect::new(
                LayoutPoint::new(bounds.left(), bounds.top()),
                LayoutPoint::new(
                    bounds.right().max(bounds.left() + 1.),
                    bounds.bottom().max(bounds.top() + 1.),
                ),
            )
        },
    );
    let origin = area.min.to_vector();
    let description = format!(
        "clip{} {:?} {:?}",
        clip_path.to_css_string(),
        area.size(),
        rect.translate(-origin)
    );
    let draw = move |to: MaskScale| {
        let mut mask = Mask::new(to.size.width(), to.size.height())?;
        if let Some(path) = &path {
            mask.fill_path(path, rule, true, to.transform());
        }
        Some(mask)
    };
    Some(MaskToDraw {
        rect,
        description,
        draw: Box::new(draw),
    })
}
