/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use euclid::default::{Point2D, Rect, Size2D, Transform2D};
use fonts::FontIdentifier;
use kurbo::Shape;
use malloc_size_of::MallocSizeOf;
use paint_api::SerializableImageData;
use pixels::{Snapshot, SnapshotAlphaMode, SnapshotPixelFormat};
use profile_traits::mem::ReportKind;
use servo_base::generic_channel::GenericSharedMemory;
use servo_canvas_traits::canvas::{
    CanvasFilter, CompositionOptions, CompositionOrBlending, CompositionStyle, FillOrStrokeStyle,
    FillRule, LineOptions, Path, ShadowOptions, TextRun,
};
use servo_config::pref;
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::prelude::{LocationRef, Size};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use style::color::AbsoluteColor;
use vello_cpu::{RenderSettings, kurbo, peniko};
use webrender_api::{ImageDescriptor, ImageDescriptorFlags};

use crate::backend::{CanvasStoreSizesPerType, Convert, GenericDrawTarget};
use crate::canvas_data::Filter;

thread_local! {
    /// The shared font cache used by all canvases that render on a thread.
    static SHARED_FONT_CACHE: RefCell<HashMap<FontIdentifier, peniko::FontData>> = RefCell::default();
    /// local patch: whether the outline of a glyph can be read, by font, index in its file and glyph.
    static READABLE_GLYPHS: RefCell<HashMap<(u64, u32, u32), bool>> = RefCell::default();
}

struct NoPen;

impl OutlinePen for NoPen {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

/// local patch: the glyphs of `run` that can be drawn, `None` if `font` cannot be read. vello panics
/// on a file that is not OpenType (Type 1, bitmaps), a damaged one, and an outline that makes no
/// sense: that ended this thread, and with it the canvases of every page.
fn drawable_glyphs(font: &peniko::FontData, run: &TextRun) -> Option<Vec<vello_cpu::Glyph>> {
    let file = FontRef::from_index(font.data.data(), font.index).ok()?;
    file.head().ok()?;
    let outlines = file.outline_glyphs();
    READABLE_GLYPHS.with_borrow_mut(|readable| {
        let glyphs = run.glyphs_and_positions.iter().filter(|glyph| {
            *readable
                .entry((font.data.id(), font.index, glyph.id))
                .or_insert_with(|| {
                    let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
                    outlines
                        .get(GlyphId::new(glyph.id))
                        .is_none_or(|outline| outline.draw(settings, &mut NoPen).is_ok())
                })
        });
        Some(
            glyphs
                .map(|glyph| vello_cpu::Glyph {
                    id: glyph.id,
                    x: glyph.point.x,
                    y: glyph.point.y,
                })
                .collect(),
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum State {
    /// Scene is drawing. It will be consumed when rendered.
    Drawing,
    /// Scene is already rendered
    /// Before next draw we need to put current rendering
    /// in the background by calling [`VelloCPUDrawTarget::ensure_drawing`].
    Rendered,
}

pub(crate) struct VelloCPUDrawTarget {
    /// Because this is stateful context
    /// caller cannot assume anything about transform, paint, stroke,
    /// so it should provide it's own used by each command
    /// but it can assume paint_transform to be identity
    /// and fill rule to be `peniko::Fill::NonZero`
    ///
    /// This is because paint_transform is rarely set,
    /// so it's cheaper to always reset it after use.
    ctx: vello_cpu::RenderContext,
    resources: vello_cpu::Resources,
    /// local patch: shared with who draws this canvas on another, and with
    /// the scene that starts from it, instead of being copied for them.
    pixmap: Arc<vello_cpu::Pixmap>,
    /// The picture before `pixmap`, to draw the next one in.
    spare: Option<vello_cpu::Pixmap>,
    clips: Vec<(Path, kurbo::Affine)>,
    state: State,
    // local patch: keep drawing immediately between successive pixel reads.
    #[cfg(feature = "vello")]
    read_since_present: bool,
}

impl VelloCPUDrawTarget {
    // local patch: a transformed bounding box can cover the viewport while
    // leaving corners untouched. Only accelerate an unambiguous full clear.
    #[cfg(feature = "vello")]
    pub(crate) fn starts_frame(&self, rect: &Rect<f32>, transform: Transform2D<f64>) -> bool {
        let size = self.size();
        !self.read_since_present && self.clips.is_empty() && transform == Transform2D::identity() &&
            rect.contains_rect(&Rect::from_size(size.to_f32())) &&
            size.width <= 4096 && size.height <= 4096 && size.area() <= 4096 * 2160
    }

    /// local patch: keep one authoritative picture for reads, incremental
    /// drawing and copies into other canvases, regardless of who drew it.
    #[cfg(feature = "vello")]
    pub(crate) fn accept_frame(&mut self, bytes: &[u8], stride: usize) {
        let width = self.size().width as usize * 4;
        let pixels = Arc::make_mut(&mut self.pixmap).data_as_u8_slice_mut();
        for (row, source) in pixels.chunks_exact_mut(width).zip(bytes.chunks_exact(stride)) {
            row.copy_from_slice(&source[..width]);
        }
        pixels::generic_transform_inplace::<1, false, false>(pixels);
        self.state = State::Rendered;
    }

    fn with_composition(
        &mut self,
        composition_operation: CompositionOrBlending,
        f: impl FnOnce(&mut Self),
    ) {
        // Fast-path for default and most common composition operation
        if composition_operation == CompositionOrBlending::Composition(CompositionStyle::SourceOver)
        {
            f(self);
            return;
        }
        self.ctx.push_blend_layer(composition_operation.convert());
        f(self);
        self.ctx.pop_layer();
    }

    fn ignore_clips(&mut self, f: impl FnOnce(&mut Self)) {
        // pop all clip layers
        for _ in &self.clips {
            self.ctx.pop_layer();
        }
        f(self);
        // push all clip layers back
        for (path, affine) in &self.clips {
            self.ctx.set_transform(*affine);
            self.ctx.push_clip_layer(&path.0);
        }
    }

    fn ensure_drawing(&mut self) {
        match self.state {
            State::Drawing => {},
            State::Rendered => {
                self.ignore_clips(|self_| {
                    self_.ctx.set_transform(kurbo::Affine::IDENTITY);
                    self_.ctx.set_paint(vello_cpu::Image {
                        image: vello_cpu::ImageSource::Pixmap(self_.pixmap.clone()),
                        sampler: peniko::ImageSampler {
                            x_extend: peniko::Extend::Pad,
                            y_extend: peniko::Extend::Pad,
                            quality: peniko::ImageQuality::Low,
                            alpha: 1.0,
                        },
                    });
                    self_.ctx.fill_rect(&kurbo::Rect::from_origin_size(
                        (0., 0.),
                        self_.size().cast(),
                    ));
                });
                self.state = State::Drawing;
            },
        }
    }

    fn pixmap(&mut self) -> &[u8] {
        if self.state == State::Drawing {
            self.ignore_clips(|self_| {
                self_.ctx.flush();
                let mut next = self_
                    .spare
                    .take()
                    .unwrap_or_else(|| vello_cpu::Pixmap::new(self_.ctx.width(), self_.ctx.height()));
                self_.ctx.render(&mut next, &mut self_.resources);
                self_.ctx.reset();
                let previous = std::mem::replace(&mut self_.pixmap, Arc::new(next));
                self_.spare = Arc::try_unwrap(previous).ok();
                self_.state = State::Rendered;
            });
        }

        self.pixmap.data_as_u8_slice()
    }

    fn size(&self) -> Size2D<u32> {
        Size2D::new(self.ctx.width(), self.ctx.height()).cast()
    }

    fn is_viewport_cleared(&mut self, rect: &Rect<f32>, transform: Transform2D<f64>) -> bool {
        let transformed_rect = transform.outer_transformed_rect(&rect.cast());
        if transformed_rect.is_empty() {
            return false;
        }
        let viewport: Rect<f64> = Rect::from_size(self.get_size().cast());
        let Some(clip) = self.clips.iter().try_fold(viewport, |acc, (path, affine)| {
            let mut bez = path.0.clone();
            bez.apply_affine(*affine);
            acc.intersection(&bez.bounding_box().into())
        }) else {
            // clip makes no visible side effects
            return false;
        };
        transformed_rect.cast().contains_rect(&viewport) && // whole viewport is cleared
            clip.contains_rect(&viewport) // viewport is not clipped
    }
}

/// local patch: the shadow of a picture, larger than it by the margin
/// returned on each side.
/// <https://html.spec.whatwg.org/multipage/#when-shadows-are-drawn>
fn shadow_of(
    picture: &vello_cpu::Pixmap,
    color: AbsoluteColor,
    radii: [usize; 3],
) -> (vello_cpu::Pixmap, f64) {
    let margin: usize = radii.iter().sum();
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let (new_width, new_height) = (
        (width + 2 * margin).min(u16::MAX as usize),
        (height + 2 * margin).min(u16::MAX as usize),
    );

    // Alphas in 255ths of an alpha level, so that the three passes don't lose the faint edge.
    let mut alphas = vec![0u16; new_width * new_height];
    let pixels = picture.data_as_u8_slice();
    let copied_width = width.min(new_width.saturating_sub(margin));
    for y in 0..height.min(new_height.saturating_sub(margin)) {
        let row = &pixels[y * width * 4..][..copied_width * 4];
        let new_row = &mut alphas[(y + margin) * new_width + margin..][..copied_width];
        for (alpha, pixel) in new_row.iter_mut().zip(row.chunks_exact(4)) {
            *alpha = u16::from(pixel[3]) * 255;
        }
    }
    if margin > 0 {
        blur_rows(&mut alphas, new_width, radii);
        blur_columns(&mut alphas, new_width, radii);
    }

    let color: peniko::Color = color.convert();
    let [red, green, blue, opacity] = color.components;
    let shades: [[u8; 4]; 256] = std::array::from_fn(|alpha| {
        let alpha = alpha as f32 * opacity;
        [red, green, blue, 1.].map(|channel| (channel * alpha).round() as u8)
    });
    let mut shadow = vello_cpu::Pixmap::new(new_width as u16, new_height as u16);
    for (pixel, alpha) in shadow
        .data_as_u8_slice_mut()
        .chunks_exact_mut(4)
        .zip(alphas)
    {
        pixel.copy_from_slice(&shades[usize::from((alpha + 127) / 255)]);
    }
    (shadow, margin as f64)
}

/// local patch: <https://html.spec.whatwg.org/multipage/#dom-context-2d-filter>
fn apply(filter: &CanvasFilter, picture: &mut vello_cpu::Pixmap) {
    let width = usize::from(picture.width());
    if width == 0 {
        return;
    }
    match filter {
        CanvasFilter::Blur(blur) => {
            let radii = box_radii(*blur);
            if radii == [0; 3] {
                return;
            }
            let pixels = picture.data_as_u8_slice_mut();
            for channel in 0..4 {
                let mut levels: Vec<u16> = pixels
                    .chunks_exact(4)
                    .map(|pixel| u16::from(pixel[channel]) * 255)
                    .collect();
                blur_rows(&mut levels, width, radii);
                blur_columns(&mut levels, width, radii);
                for (pixel, level) in pixels.chunks_exact_mut(4).zip(levels) {
                    pixel[channel] = ((level + 127) / 255) as u8;
                }
            }
        },
        CanvasFilter::Colors(rows) => {
            for pixel in picture.data_as_u8_slice_mut().chunks_exact_mut(4) {
                let alpha = f32::from(pixel[3]) / 255.;
                // The colors as they are without the alpha.
                let of = |channel: usize| match alpha {
                    0. => 0.,
                    alpha => (f32::from(pixel[channel]) / 255. / alpha).min(1.),
                };
                let from = [of(0), of(1), of(2), alpha, 1.];
                let mut to = [0.; 4];
                for (to, row) in to.iter_mut().zip(rows) {
                    let sum: f32 = row.iter().zip(from).map(|(share, from)| share * from).sum();
                    *to = sum.clamp(0., 1.);
                }
                let alpha = to[3];
                for channel in 0..3 {
                    pixel[channel] = (to[channel] * alpha * 255.).round() as u8;
                }
                pixel[3] = (alpha * 255.).round() as u8;
            }
        },
        CanvasFilter::DropShadow {
            offset_x,
            offset_y,
            blur,
            color,
        } => {
            let (shadow, margin) = shadow_of(picture, *color, box_radii(*blur));
            let shadow_width = shadow.width() as i64;
            let shades = shadow.data_as_u8_slice();
            let (left, top) = (
                (margin - offset_x).round() as i64,
                (margin - offset_y).round() as i64,
            );
            for (index, pixel) in picture
                .data_as_u8_slice_mut()
                .chunks_exact_mut(4)
                .enumerate()
            {
                let x = (index % width) as i64 + left;
                let y = (index / width) as i64 + top;
                if x < 0 || y < 0 || x >= shadow_width {
                    continue;
                }
                let at = (y * shadow_width + x) as usize * 4;
                let Some(shade) = shades.get(at..at + 4) else {
                    continue;
                };
                let seen = 255 - u32::from(pixel[3]);
                for (channel, shade) in pixel.iter_mut().zip(shade) {
                    *channel += ((u32::from(*shade) * seen + 127) / 255) as u8;
                }
            }
        },
    }
}

/// local patch: how far three boxes reach to each side that, one after the other, come close to a
/// gaussian of this deviation: two sizes that follow each other, as many of each as fit best.
fn box_radii(sigma: f64) -> [usize; 3] {
    let variance = 12. * (sigma * sigma).min(1e8);
    let small = (((variance / 3. + 1.).sqrt() - 1.) / 2.).floor();
    let width = 2. * small + 1.;
    let of_small = (3. * (width * width + 4. * width + 3.) - variance) / (4. * width + 4.);
    let of_small = of_small.round() as usize;
    std::array::from_fn(|pass| small as usize + usize::from(pass >= of_small))
}

/// local patch: three passes of a box on each row.
fn blur_rows(alphas: &mut [u16], width: usize, radii: [usize; 3]) {
    let mut line = vec![0u16; width];
    for row in alphas.chunks_exact_mut(width) {
        if row.iter().all(|alpha| *alpha == 0) {
            continue;
        }
        for radius in radii {
            let share = 1. / (2 * radius + 1) as f32;
            line.copy_from_slice(row);
            let mut sum: i32 = line.iter().take(radius).map(|alpha| i32::from(*alpha)).sum();
            for (index, alpha) in row.iter_mut().enumerate() {
                sum += line.get(index + radius).map_or(0, |alpha| i32::from(*alpha));
                *alpha = (sum as f32 * share + 0.5) as u16;
                sum -= index
                    .checked_sub(radius)
                    .map_or(0, |index| i32::from(line[index]));
            }
        }
    }
}

/// local patch: three passes of a box on each column, all the columns together:
/// one at a time, each step would be a line of memory further.
fn blur_columns(alphas: &mut [u16], width: usize, radii: [usize; 3]) {
    let height = alphas.len() / width;
    let mut source = vec![0u16; alphas.len()];
    let mut sums = vec![0i32; width];
    for radius in radii {
        let share = 1. / (2 * radius + 1) as f32;
        source.copy_from_slice(alphas);
        let line = |y: usize| source.get(y * width..(y + 1) * width);
        sums.fill(0);
        for y in 0..radius.min(height) {
            for (sum, alpha) in sums.iter_mut().zip(line(y).into_iter().flatten()) {
                *sum += i32::from(*alpha);
            }
        }
        for (y, row) in alphas.chunks_exact_mut(width).enumerate() {
            if let Some(entering) = line(y + radius) {
                for (sum, alpha) in sums.iter_mut().zip(entering) {
                    *sum += i32::from(*alpha);
                }
            }
            for (alpha, sum) in row.iter_mut().zip(&sums) {
                *alpha = (*sum as f32 * share + 0.5) as u16;
            }
            if let Some(leaving) = y.checked_sub(radius).and_then(line) {
                for (sum, alpha) in sums.iter_mut().zip(leaving) {
                    *sum -= i32::from(*alpha);
                }
            }
        }
    }
}

fn worker_thread_count(size: &Size2D<u16>) -> u16 {
    // TODO: Somewhat arbitrary chosen, should be based on a benchmark,
    // measuring where we start to benefit from multithreading
    const SMALL_CANVAS_SIZE: u32 = 512 * 512;
    // For small sizes single-threaded is better.
    if u32::from(size.width) * u32::from(size.height) < SMALL_CANVAS_SIZE {
        0
    } else {
        // The fallback `3` is the default value from `prefs.rs`
        pref!(thread_pool_canvas_workers).try_into().unwrap_or(3)
    }
}

impl GenericDrawTarget for VelloCPUDrawTarget {
    type SourceSurface = Arc<vello_cpu::Pixmap>;

    fn new(size: Size2D<u32>) -> Self {
        let size = size.cast();
        let settings = RenderSettings {
            num_threads: worker_thread_count(&size),
            ..Default::default()
        };
        let ctx = vello_cpu::RenderContext::new_with(size.width, size.height, settings);
        Self {
            ctx,
            resources: vello_cpu::Resources::new(),
            pixmap: Arc::new(vello_cpu::Pixmap::new(size.width, size.height)),
            spare: None,
            clips: Vec::new(),
            state: State::Rendered,
            #[cfg(feature = "vello")]
            read_since_present: false,
        }
    }

    fn canvas_store_sizes(
        &self,
        ops: &mut malloc_size_of::MallocSizeOfOps,
    ) -> Option<Vec<CanvasStoreSizesPerType>> {
        Some(vec![CanvasStoreSizesPerType {
            name: "backing-buffer",
            size: self.pixmap.size_of(ops),
            kind: ReportKind::ExplicitJemallocHeapSize,
        }])
    }

    fn clear_rect(&mut self, rect: &Rect<f32>, transform: Transform2D<f64>) {
        // vello_cpu RenderingContext only ever grows,
        // so we need to use every opportunity to shrink it
        if self.is_viewport_cleared(rect, transform) {
            self.ctx.reset();
            self.clips.clear(); // no clips are affecting rendering
            self.state = State::Drawing;
            return;
        }
        self.ensure_drawing();
        let rect: kurbo::Rect = rect.cast().into();
        let mut clip_path = rect.to_path(0.1);
        clip_path.apply_affine(transform.cast().into());
        let blend_mode = peniko::Compose::Clear;
        self.ctx.push_layer(
            Some(&clip_path.to_path(0.1)),
            Some(blend_mode.into()),
            None,
            None,
            None,
        );
        self.ctx.pop_layer();
    }

    fn copy_surface(
        &mut self,
        surface: Self::SourceSurface,
        source: Rect<i32>,
        destination: Point2D<i32>,
    ) {
        let canvas = Rect::from_size(self.size().to_i32());
        let Some(dest) = Rect::new(destination, source.size).intersection(&canvas) else {
            return;
        };
        let source_origin = source.origin + (dest.origin - destination);
        self.pixmap(); // sync pixmap
        pixels::copy_rgba8_image(
            Size2D::new(surface.width(), surface.height()).cast(),
            Rect::new(source_origin, dest.size).to_u32(),
            surface.data_as_u8_slice(),
            self.size(),
            dest.to_u32(),
            Arc::make_mut(&mut self.pixmap).data_as_u8_slice_mut(),
        );
    }

    fn create_similar_draw_target(&self, size: &Size2D<i32>) -> Self {
        Self::new(size.cast())
    }

    fn draw_surface(
        &mut self,
        mut surface: Self::SourceSurface,
        dest: Rect<f64>,
        source: Rect<f64>,
        filter: Filter,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        self.ensure_drawing();
        let scale_up = dest.size.width > source.size.width || dest.size.height > source.size.height;
        if composition_options.alpha != 1.0 {
            Arc::make_mut(&mut surface)
                .multiply_alpha((composition_options.alpha * 255.0) as u8);
        }
        self.with_composition(composition_options.composition_operation, move |self_| {
            self_.ctx.set_transform(transform.cast().into());
            self_.ctx.set_paint(vello_cpu::Image {
                image: vello_cpu::ImageSource::Pixmap(surface),
                sampler: peniko::ImageSampler {
                    x_extend: peniko::Extend::Pad,
                    y_extend: peniko::Extend::Pad,
                    // we should only do bicubic when scaling up
                    quality: if scale_up {
                        filter.convert()
                    } else {
                        peniko::ImageQuality::Low
                    },
                    alpha: 1.0,
                },
            });
            self_.ctx.set_paint_transform(
                kurbo::Affine::translate((dest.origin.x, dest.origin.y)).pre_scale_non_uniform(
                    dest.size.width / source.size.width,
                    dest.size.height / source.size.height,
                ),
            );
            self_.ctx.fill_rect(&dest.into());
            self_.ctx.reset_paint_transform();
        })
    }

    fn draw_surface_with_shadow(
        &mut self,
        surface: Self::SourceSurface,
        dest: &Point2D<f64>,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
    ) {
        // local patch: upstream had no shadows here.
        let surface = if shadow_options.filters.is_empty() {
            surface
        } else {
            let mut picture = Arc::unwrap_or_clone(surface);
            for filter in &shadow_options.filters {
                apply(filter, &mut picture);
            }
            Arc::new(picture)
        };
        let shadow = shadow_options.need_to_draw_shadow().then(|| {
            let (shadow, margin) = {
                // Three passes of a box this wide come close to a gaussian blur of half
                // `shadowBlur`.
                let sigma = shadow_options.blur / 2.;
                let radius = ((sigma * 1.88 - 1.) / 2.).round().clamp(0., 10_000.) as usize;
                shadow_of(&surface, shadow_options.color, [radius; 3])
            };
            let dest = Point2D::new(
                dest.x + shadow_options.offset_x - margin,
                dest.y + shadow_options.offset_y - margin,
            );
            (Arc::new(shadow), dest)
        });
        for (picture, dest) in shadow.into_iter().chain([(surface, *dest)]) {
            let size = Size2D::new(picture.width().into(), picture.height().into());
            self.draw_surface(
                picture,
                Rect::new(dest, size),
                Rect::from_size(size),
                Filter::Bilinear,
                composition_options,
                Transform2D::identity(),
            );
        }
    }

    fn fill(
        &mut self,
        path: &Path,
        fill_rule: FillRule,
        style: FillOrStrokeStyle,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        self.ensure_drawing();
        self.with_composition(composition_options.composition_operation, |self_| {
            self_.ctx.set_transform(transform.cast().into());
            self_.ctx.set_fill_rule(fill_rule.convert());
            self_.ctx.set_paint(paint(style, composition_options.alpha));
            self_.ctx.fill_path(&path.0);
        });
        self.ctx.set_fill_rule(peniko::Fill::NonZero);
    }

    fn fill_text(
        &mut self,
        text_runs: Vec<TextRun>,
        style: FillOrStrokeStyle,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        self.ensure_drawing();
        self.ctx.set_paint(paint(style, composition_options.alpha));
        self.ctx.set_transform(transform.cast().into());
        self.with_composition(composition_options.composition_operation, |self_| {
            for text_run in text_runs.iter() {
                SHARED_FONT_CACHE.with(|font_cache| {
                    let identifier = &text_run.font.identifier;
                    if !font_cache.borrow().contains_key(identifier) {
                        let Some(font_data_and_index) = text_run.font.font_data_and_index() else {
                            return;
                        };
                        let font = font_data_and_index.convert();
                        font_cache.borrow_mut().insert(identifier.clone(), font);
                    }

                    let font_cache = font_cache.borrow();
                    let Some(font) = font_cache.get(identifier) else {
                        return;
                    };
                    let Some(glyphs) = drawable_glyphs(font, text_run) else {
                        return;
                    };
                    self_
                        .ctx
                        .glyph_run(&mut self_.resources, font)
                        .font_size(text_run.pt_size)
                        // local patch
                        .normalized_coords(&text_run.font.normalized_coords)
                        .fill_glyphs(glyphs.into_iter());
                });
            }
        })
    }

    fn fill_rect(
        &mut self,
        rect: &Rect<f32>,
        style: FillOrStrokeStyle,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        self.ensure_drawing();
        self.with_composition(composition_options.composition_operation, |self_| {
            self_.ctx.set_transform(transform.cast().into());
            self_.ctx.set_paint(paint(style, composition_options.alpha));
            self_.ctx.fill_rect(&rect.cast().into());
        })
    }

    fn get_size(&self) -> Size2D<i32> {
        self.size().cast()
    }

    fn pop_clip(&mut self) {
        if self.clips.pop().is_some() {
            self.ctx.pop_layer();
        }
    }

    fn push_clip(&mut self, path: &Path, fill_rule: FillRule, transform: Transform2D<f64>) {
        let affine = transform.cast().into();
        self.ctx.set_transform(affine);
        self.ctx.set_fill_rule(fill_rule.convert());
        self.ctx.push_clip_layer(&path.0);
        self.clips.push((path.clone(), affine));
        self.ctx.set_fill_rule(peniko::Fill::NonZero);
    }

    fn push_clip_rect(&mut self, rect: &Rect<i32>) {
        let mut path = Path::new();
        let rect = rect.cast();
        path.rect(
            rect.origin.x,
            rect.origin.y,
            rect.size.width,
            rect.size.height,
        );
        self.push_clip(&path, FillRule::Nonzero, Transform2D::identity());
    }

    fn stroke(
        &mut self,
        path: &Path,
        style: FillOrStrokeStyle,
        line_options: LineOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        self.ensure_drawing();
        self.with_composition(composition_options.composition_operation, |self_| {
            self_.ctx.set_transform(transform.cast().into());
            self_.ctx.set_paint(paint(style, composition_options.alpha));
            self_.ctx.set_stroke(line_options.convert());
            self_.ctx.stroke_path(&path.0);
        })
    }

    fn stroke_text(
        &mut self,
        text_runs: Vec<TextRun>,
        style: FillOrStrokeStyle,
        line_options: LineOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        self.ensure_drawing();
        self.ctx.set_paint(paint(style, composition_options.alpha));
        self.ctx.set_stroke(line_options.convert());
        self.ctx.set_transform(transform.cast().into());
        self.with_composition(composition_options.composition_operation, |self_| {
            for text_run in text_runs.iter() {
                SHARED_FONT_CACHE.with(|font_cache| {
                    let identifier = &text_run.font.identifier;
                    if !font_cache.borrow().contains_key(identifier) {
                        let Some(font_data_and_index) = text_run.font.font_data_and_index() else {
                            return;
                        };
                        let font = font_data_and_index.convert();
                        font_cache.borrow_mut().insert(identifier.clone(), font);
                    }

                    let font_cache = font_cache.borrow();
                    let Some(font) = font_cache.get(identifier) else {
                        return;
                    };
                    let Some(glyphs) = drawable_glyphs(font, text_run) else {
                        return;
                    };
                    self_
                        .ctx
                        .glyph_run(&mut self_.resources, font)
                        .font_size(text_run.pt_size)
                        // local patch
                        .normalized_coords(&text_run.font.normalized_coords)
                        .stroke_glyphs(glyphs.into_iter());
                });
            }
        })
    }

    fn stroke_rect(
        &mut self,
        rect: &Rect<f32>,
        style: FillOrStrokeStyle,
        line_options: LineOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        self.ensure_drawing();
        self.with_composition(composition_options.composition_operation, |self_| {
            self_.ctx.set_transform(transform.cast().into());
            self_.ctx.set_paint(paint(style, composition_options.alpha));
            self_.ctx.set_stroke(line_options.convert());
            self_.ctx.stroke_rect(&rect.cast().into());
        })
    }

    fn image_descriptor_and_serializable_data(
        &mut self,
    ) -> (ImageDescriptor, SerializableImageData) {
        #[cfg(feature = "vello")]
        { self.read_since_present = false; }
        let image_desc = ImageDescriptor {
            format: webrender_api::ImageFormat::RGBA8,
            size: self.size().cast().cast_unit(),
            stride: None,
            offset: 0,
            flags: ImageDescriptorFlags::empty(),
        };
        let data = SerializableImageData::Raw(GenericSharedMemory::from_bytes(self.pixmap()));
        (image_desc, data)
    }

    fn snapshot(&mut self) -> pixels::Snapshot {
        #[cfg(feature = "vello")]
        { self.read_since_present = true; }
        Snapshot::from_vec(
            self.size().cast(),
            SnapshotPixelFormat::RGBA,
            SnapshotAlphaMode::Transparent {
                premultiplied: true,
            },
            self.pixmap().to_vec(),
        )
    }

    fn snapshot_rect(&mut self, rect: Rect<u32>) -> pixels::Snapshot {
        #[cfg(feature = "vello")]
        { self.read_since_present = true; }
        let size = self.size();
        Snapshot::from_vec(
            rect.size,
            SnapshotPixelFormat::RGBA,
            SnapshotAlphaMode::Transparent {
                premultiplied: true,
            },
            pixels::rgba8_get_rect(self.pixmap(), size, rect).into_owned(),
        )
    }

    fn surface(&mut self) -> Self::SourceSurface {
        self.pixmap(); // sync pixmap
        self.pixmap.clone()
    }

    fn create_source_surface_from_data(&self, data: Snapshot) -> Option<Self::SourceSurface> {
        Some(snapshot_as_pixmap(data))
    }
}

fn snapshot_as_pixmap(mut snapshot: Snapshot) -> Arc<vello_cpu::Pixmap> {
    let size = snapshot.size().cast();
    snapshot.transform(
        SnapshotAlphaMode::Transparent {
            premultiplied: true,
        },
        SnapshotPixelFormat::RGBA,
    );

    Arc::new(vello_cpu::Pixmap::from_parts(
        bytemuck::cast_vec(snapshot.into()),
        size.width,
        size.height,
    ))
}

impl Convert<vello_cpu::PaintType> for FillOrStrokeStyle {
    fn convert(self) -> vello_cpu::PaintType {
        use servo_canvas_traits::canvas::FillOrStrokeStyle::*;
        match self {
            Color(absolute_color) => vello_cpu::PaintType::Solid(absolute_color.convert()),
            LinearGradient(style) => {
                let start = kurbo::Point::new(style.x0, style.y0);
                let end = kurbo::Point::new(style.x1, style.y1);
                let mut gradient = peniko::Gradient::new_linear(start, end);
                gradient.stops = style.stops.convert();
                vello_cpu::PaintType::Gradient(gradient)
            },
            RadialGradient(style) => {
                let center1 = kurbo::Point::new(style.x0, style.y0);
                let center2 = kurbo::Point::new(style.x1, style.y1);
                let mut gradient = peniko::Gradient::new_two_point_radial(
                    center1,
                    style.r0 as f32,
                    center2,
                    style.r1 as f32,
                );
                gradient.stops = style.stops.convert();
                vello_cpu::PaintType::Gradient(gradient)
            },
            ConicGradient(style) => {
                vello_cpu::PaintType::Gradient(crate::peniko_conversions::conic_gradient(style))
            },
            Surface(surface_style) => {
                let pixmap = snapshot_as_pixmap(surface_style.surface_data.to_owned());
                vello_cpu::PaintType::Image(vello_cpu::Image {
                    image: vello_cpu::ImageSource::Pixmap(pixmap),
                    sampler: peniko::ImageSampler {
                        x_extend: if surface_style.repeat_x {
                            peniko::Extend::Repeat
                        } else {
                            peniko::Extend::Pad
                        },
                        y_extend: if surface_style.repeat_y {
                            peniko::Extend::Repeat
                        } else {
                            peniko::Extend::Pad
                        },
                        quality: peniko::ImageQuality::Low,
                        alpha: 1.0,
                    },
                })
            },
        }
    }
}

fn paint(style: FillOrStrokeStyle, alpha: f64) -> vello_cpu::PaintType {
    assert!((0.0..=1.0).contains(&alpha));
    let paint = style.convert();
    if alpha == 1.0 {
        paint
    } else {
        match paint {
            vello_cpu::PaintType::Solid(alpha_color) => {
                vello_cpu::PaintType::Solid(alpha_color.multiply_alpha(alpha as f32))
            },
            vello_cpu::PaintType::Gradient(gradient) => {
                vello_cpu::PaintType::Gradient(gradient.multiply_alpha(alpha as f32))
            },
            vello_cpu::PaintType::Image(mut image) => {
                match &mut image.image {
                    vello_cpu::ImageSource::Pixmap(pixmap) => Arc::get_mut(pixmap)
                        .expect("pixmap should not be shared with anyone at this point")
                        .multiply_alpha((alpha * 255.0) as u8),
                    vello_cpu::ImageSource::OpaqueId { .. } => unimplemented!(),
                };
                vello_cpu::PaintType::Image(image)
            },
        }
    }
}
