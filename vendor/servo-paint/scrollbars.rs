/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the bars of what scrolls.
//!
//! They are over the page and take no room in it. The ones of the box that is being scrolled are
//! there, or of the one that the pointer came upon, and go when nothing happens for [`STAYS`].
//! Their thumbs can be dragged, and a press beside one brings it there.
//!
//! They are drawn over the page in the display list that holds it, so a page never paints for
//! them; when only the thumb moves, only the property that places it changes.

use std::time::{Duration, Instant};

use embedder_traits::{InputEvent, MouseButton, MouseButtonAction, PaintHitTestResult};
use paint_api::display_list::{ScrollType, ScrollableNodeInfo, SpatialTreeNodeInfo};
use servo_base::id::{PipelineId, ScrollTreeNodeId};
use servo_geometry::FastLayoutTransform;
use webrender_api::units::{LayoutPoint, LayoutRect, LayoutSize, LayoutTransform, LayoutVector2D};
use webrender_api::{
    BorderRadius, ClipChainId, ClipMode, ColorF, CommonItemProperties, ComplexClipRegion,
    DisplayListBuilder, ExternalScrollId, PropertyBinding, PropertyBindingKey, PropertyValue,
    ReferenceFrameKind, SpaceAndClipInfo, SpatialId, TransformStyle,
};

use crate::webview_renderer::{ScrollResult, WebViewRenderer};

/// How long the bars stay when nothing happens.
const STAYS: Duration = Duration::from_millis(1200);

/// How near to its edge of the box the pointer is on a bar, in CSS pixels.
const REACH: f32 = 14.;

/// The least a thumb is long.
const SHORTEST: f32 = 30.;

/// What there is between a bar and the edges of its box.
const GAP: f32 = 2.;

/// It is seen on light and on dark.
const THUMB: ColorF = ColorF { r: 0.5, g: 0.5, b: 0.5, a: 0.75 };
const TRACK: ColorF = ColorF { r: 0.5, g: 0.5, b: 0.5, a: 0.2 };

/// What changed in the bars since the last look.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Change {
    Nothing,
    /// Only where the thumbs are.
    Places,
    Bars,
}

struct Shown {
    pipeline_id: PipelineId,
    id: ExternalScrollId,
    until: Instant,
    /// The bar that the pointer is on: whether it is the vertical one.
    pointed: Option<bool>,
}

struct Drag {
    vertical: bool,
    /// Where on the thumb it was taken.
    grip: f32,
}

#[derive(Clone, PartialEq)]
struct Bar {
    vertical: bool,
    /// The strip along the edge of the box, as wide as the bar.
    track: LayoutRect,
    /// How long the thumb is, and how far from the start of the track.
    length: f32,
    place: f32,
    thumb_color: ColorF,
    track_color: Option<ColorF>,
}

impl Bar {
    fn way(&self) -> f32 {
        let track = if self.vertical { self.track.height() } else { self.track.width() };
        (track - self.length).max(0.)
    }

    fn along(&self, point: LayoutPoint) -> f32 {
        if self.vertical { point.y - self.track.min.y } else { point.x - self.track.min.x }
    }

    fn has(&self, point: LayoutPoint) -> bool {
        let track = &self.track;
        if self.vertical {
            point.x >= track.max.x + GAP - REACH && point.x <= track.max.x + GAP &&
                point.y >= track.min.y && point.y <= track.max.y
        } else {
            point.y >= track.max.y + GAP - REACH && point.y <= track.max.y + GAP &&
                point.x >= track.min.x && point.x <= track.max.x
        }
    }

    fn transform(&self) -> LayoutTransform {
        if self.vertical {
            LayoutTransform::translation(0., self.place, 0.)
        } else {
            LayoutTransform::translation(self.place, 0., 0.)
        }
    }
}

pub(crate) struct Scrollbars {
    /// The horizontal bar's, and the vertical one's.
    keys: [PropertyBindingKey<LayoutTransform>; 2],
    shown: Option<Shown>,
    /// The box that the pointer came upon last.
    over: Option<(PipelineId, ExternalScrollId)>,
    drag: Option<Drag>,
    /// As they were given to WebRender.
    bars: Vec<Bar>,
    /// What the thumbs scrolled, for WebRender.
    scrolled: Vec<ScrollResult>,
}

impl Scrollbars {
    pub(crate) fn new(keys: [PropertyBindingKey<LayoutTransform>; 2]) -> Self {
        Self {
            keys,
            shown: None,
            over: None,
            drag: None,
            bars: Vec::new(),
            scrolled: Vec::new(),
        }
    }

    pub(crate) fn take_scrolled(&mut self) -> Vec<ScrollResult> {
        std::mem::take(&mut self.scrolled)
    }

    /// When the bars go if nothing else happens.
    pub(crate) fn go_at(&self) -> Option<Instant> {
        let shown = self.shown.as_ref()?;
        (self.drag.is_none() && shown.pointed.is_none()).then_some(shown.until)
    }

    pub(crate) fn places(&self) -> impl Iterator<Item = PropertyValue<LayoutTransform>> {
        self.bars.iter().map(|bar| PropertyValue {
            key: self.keys[bar.vertical as usize],
            value: bar.transform(),
        })
    }

    pub(crate) fn draw(
        &self,
        builder: &mut DisplayListBuilder,
        frame: SpatialId,
        clip_chain_id: ClipChainId,
    ) {
        for bar in &self.bars {
            if let Some(color) = bar.track_color {
                let space = SpaceAndClipInfo { spatial_id: frame, clip_chain_id };
                builder.push_rect(&CommonItemProperties::new(bar.track, space), bar.track, color);
            }
            let moving = builder.push_reference_frame(
                bar.track.min,
                frame,
                TransformStyle::Flat,
                PropertyBinding::Binding(self.keys[bar.vertical as usize], bar.transform()),
                ReferenceFrameKind::Transform {
                    is_2d_scale_translation: true,
                    should_snap: true,
                    paired_with_perspective: false,
                },
            );
            let (size, thickness) = if bar.vertical {
                (LayoutSize::new(bar.track.width(), bar.length), bar.track.width())
            } else {
                (LayoutSize::new(bar.length, bar.track.height()), bar.track.height())
            };
            let thumb = LayoutRect::from_origin_and_size(LayoutPoint::zero(), size);
            let round = builder.define_clip_rounded_rect(
                moving,
                ComplexClipRegion::new(thumb, BorderRadius::uniform(thickness / 2.), ClipMode::Clip),
            );
            let clip_chain_id = builder.define_clip_chain(Some(clip_chain_id), [round]);
            let space = SpaceAndClipInfo { spatial_id: moving, clip_chain_id };
            builder.push_rect(&CommonItemProperties::new(thumb, space), thumb, bar.thumb_color);
            builder.pop_reference_frame();
        }
    }
}

/// Whether the person can scroll this box along each axis, and it has bars.
fn axes(info: &ScrollableNodeInfo) -> (bool, bool) {
    let (least, most) = info.scroll_range();
    let is_free = |sensitivity: ScrollType, least: f32, most: f32| {
        !info.bars.hidden && sensitivity.contains(ScrollType::InputEvents) && most - least >= 1.
    };
    (
        is_free(info.scroll_sensitivity.x, least.x, most.x),
        is_free(info.scroll_sensitivity.y, least.y, most.y),
    )
}

impl WebViewRenderer {
    /// The box of this name, and where it is among the nodes of its page.
    fn scroller(
        &self,
        pipeline_id: PipelineId,
        id: ExternalScrollId,
    ) -> Option<(ScrollTreeNodeId, &ScrollableNodeInfo)> {
        let tree = &self.pipelines.get(&pipeline_id)?.scroll_tree;
        let node = tree.node_with_external_scroll_node_id(id)?;
        match &tree.get_node(node).info {
            SpatialTreeNodeInfo::Scroll(info) => Some((node, info)),
            _ => None,
        }
    }

    /// The box was scrolled, or the pointer came upon it.
    pub(crate) fn show_scrollbars(&mut self, pipeline_id: PipelineId, id: ExternalScrollId) {
        if self.scrollbars.drag.is_some() {
            return;
        }
        let until = Instant::now() + STAYS;
        match &mut self.scrollbars.shown {
            Some(shown) if shown.pipeline_id == pipeline_id && shown.id == id => shown.until = until,
            shown => *shown = Some(Shown { pipeline_id, id, until, pointed: None }),
        }
    }

    /// The pointer is on this: the bars of the box around it that scrolls are shown for a moment,
    /// so that one sees there is more.
    pub(crate) fn pointer_came_upon(&mut self, hit: &PaintHitTestResult) {
        let Some(tree) = self.pipelines.get(&hit.pipeline_id).map(|details| &details.scroll_tree)
        else {
            return;
        };
        let mut node = tree.node_with_external_scroll_node_id(hit.external_scroll_id);
        let mut found = None;
        while let Some(id) = node {
            let it = tree.get_node(id);
            if let SpatialTreeNodeInfo::Scroll(info) = &it.info &&
                axes(info) != (false, false)
            {
                found = Some((hit.pipeline_id, info.external_id));
                break;
            }
            node = it.parent;
        }
        if found != self.scrollbars.over {
            self.scrollbars.over = found;
            if let Some((pipeline_id, id)) = found {
                self.show_scrollbars(pipeline_id, id);
            }
        }
    }

    /// Where the bars are now.
    fn scrollbars_now(&self) -> Option<Vec<Bar>> {
        let shown = self.scrollbars.shown.as_ref()?;
        if self.hidden() || self.pinch_zoom().zoom_factor().get() != 1. {
            return None;
        }
        let (node, info) = self.scroller(shown.pipeline_id, shown.id)?;
        let axes = axes(info);

        // The box as one sees it: what is around it may hide some of it.
        let tree = &self.pipelines.get(&shown.pipeline_id)?.scroll_tree;
        let mut to_page = FastLayoutTransform::identity();
        let mut pipeline_id = shown.pipeline_id;
        while Some(pipeline_id) != self.root_pipeline_id {
            let (parent_id, parent) = self.parent_pipeline(pipeline_id)?;
            let (node, rect) = parent.iframes.get(&pipeline_id.into())?;
            let step = parent.scroll_tree.cumulative_node_to_root_transform(*node);
            to_page = to_page.then_translate(rect.min.to_vector()).then(&step);
            pipeline_id = parent_id;
        }
        // Unlike the iframe rectangles above, scroll clips are relative to their reference
        // frame. Inverting the hit-test transform includes that frame's origin.
        let place = |node: Option<ScrollTreeNodeId>, rect: &LayoutRect| {
            let transform = match node {
                Some(node) => tree
                    .cumulative_root_to_node_transform(node)?
                    .inverse()?
                    .then(&to_page),
                None => to_page,
            };
            transform.to_transform().outer_transformed_box2d(rect)
        };
        let whole = place(tree.get_node(node).parent, &info.clip_rect)?;
        let window = self.rect / self.device_pixels_per_page_pixel_not_including_pinch_zoom();
        let mut seen = whole.intersection(&LayoutRect::from_untyped(&window.to_untyped()))?;
        let mut above = tree.get_node(node).parent;
        while let Some(id) = above {
            let it = tree.get_node(id);
            if let SpatialTreeNodeInfo::Scroll(info) = &it.info {
                seen = seen.intersection(&place(it.parent, &info.clip_rect)?)?;
            }
            above = it.parent;
        }

        let (least, most) = info.scroll_range();
        let mut bars = Vec::new();
        for (vertical, is_there) in [(false, axes.0), (true, axes.1)] {
            if !is_there {
                continue;
            }
            let is_pointed = shown.pointed == Some(vertical);
            let thickness = match (info.bars.thin, is_pointed) {
                (false, false) => 6.,
                (false, true) => 10.,
                (true, false) => 4.,
                (true, true) => 6.,
            };
            // One leaves the corner to the other.
            let corner = if axes == (true, true) { thickness + GAP } else { 0. };
            let track = if vertical {
                LayoutRect::new(
                    LayoutPoint::new(seen.max.x - GAP - thickness, seen.min.y + GAP),
                    LayoutPoint::new(seen.max.x - GAP, seen.max.y - GAP - corner),
                )
            } else {
                LayoutRect::new(
                    LayoutPoint::new(seen.min.x + GAP, seen.max.y - GAP - thickness),
                    LayoutPoint::new(seen.max.x - GAP - corner, seen.max.y - GAP),
                )
            };
            let (long, room, least, most, at) = if vertical {
                (track.height(), info.clip_rect.height(), least.y, most.y, info.offset.y)
            } else {
                (track.width(), info.clip_rect.width(), least.x, most.x, info.offset.x)
            };
            if long < SHORTEST {
                continue;
            }
            let length = (long * room / (room + most - least)).max(SHORTEST);
            let part = ((at - least) / (most - least)).clamp(0., 1.);
            bars.push(Bar {
                vertical,
                track,
                length,
                place: (long - length).max(0.) * part,
                thumb_color: info.bars.colors.map_or(THUMB, |colors| colors.0),
                track_color: is_pointed.then(|| info.bars.colors.map_or(TRACK, |colors| colors.1)),
            });
        }
        Some(bars)
    }

    /// Brings the bars up to date with the page and with the time.
    pub(crate) fn update_scrollbars(&mut self, now: Instant) -> Change {
        if self.scrollbars.go_at().is_some_and(|until| until <= now) {
            self.scrollbars.shown = None;
        }
        if self.scrollbars.shown.is_none() && self.scrollbars.bars.is_empty() {
            return Change::Nothing;
        }
        let bars = self.scrollbars_now().unwrap_or_default();
        let before = std::mem::replace(&mut self.scrollbars.bars, bars);
        let bars = &self.scrollbars.bars;
        if before == *bars {
            return Change::Nothing;
        }
        let is_the_same = before.len() == bars.len() &&
            before
                .iter()
                .zip(bars)
                .all(|(before, bar)| Bar { place: bar.place, ..before.clone() } == *bar);
        if is_the_same { Change::Places } else { Change::Bars }
    }

    /// What the pointer does on the bars. Returns whether that is all, and the page is not told.
    pub(crate) fn pointer_on_scrollbars(&mut self, event: &InputEvent) -> bool {
        if matches!(event, InputEvent::MouseLeftViewport(_)) {
            self.scrollbars.over = None;
            if let Some(shown) = &mut self.scrollbars.shown {
                shown.pointed = None;
            }
            return false;
        }
        let Some(point) = event.point() else {
            return false;
        };
        if self.scrollbars.shown.is_none() {
            return false;
        }
        let scale = self.device_pixels_per_page_pixel();
        let point: LayoutPoint = (point.as_device_point(scale) / scale).cast_unit();
        let on = self.scrollbars.bars.iter().find(|bar| bar.has(point)).cloned();
        match event {
            InputEvent::MouseMove(event) if !event.is_compatibility_event_for_touch => {
                if self.scrollbars.drag.is_some() {
                    self.drag_scrollbar(point);
                    return true;
                }
                if let Some(shown) = &mut self.scrollbars.shown {
                    let pointed = on.map(|bar| bar.vertical);
                    if shown.pointed != pointed {
                        shown.pointed = pointed;
                        shown.until = Instant::now() + STAYS;
                    }
                }
                false
            },
            InputEvent::MouseButton(event)
                if event.button == MouseButton::Primary && !event.is_compatibility_event_for_touch =>
            {
                match event.action {
                    MouseButtonAction::Down => {
                        let Some(bar) = on else {
                            return false;
                        };
                        let on_thumb = bar.along(point) - bar.place;
                        let is_on_thumb = (0. ..=bar.length).contains(&on_thumb);
                        let grip = if is_on_thumb { on_thumb } else { bar.length / 2. };
                        self.scrollbars.drag = Some(Drag { vertical: bar.vertical, grip });
                        if let Some(shown) = &mut self.scrollbars.shown {
                            shown.pointed = Some(bar.vertical);
                        }
                        if !is_on_thumb {
                            self.drag_scrollbar(point);
                        }
                        true
                    },
                    MouseButtonAction::Up => {
                        if self.scrollbars.drag.take().is_none() {
                            return false;
                        }
                        if let Some(shown) = &mut self.scrollbars.shown {
                            shown.pointed = on.map(|bar| bar.vertical);
                            shown.until = Instant::now() + STAYS;
                        }
                        true
                    },
                }
            },
            _ => false,
        }
    }

    fn drag_scrollbar(&mut self, point: LayoutPoint) {
        let (Some(drag), Some(shown)) = (&self.scrollbars.drag, &self.scrollbars.shown) else {
            return;
        };
        let (pipeline_id, id) = (shown.pipeline_id, shown.id);
        let vertical = drag.vertical;
        let Some(bar) = self.scrollbars.bars.iter().find(|bar| bar.vertical == vertical) else {
            return;
        };
        let part = ((bar.along(point) - drag.grip) / bar.way().max(1.)).clamp(0., 1.);
        let Some((_, info)) = self.scroller(pipeline_id, id) else {
            return;
        };
        let (least, most) = info.scroll_range();
        let to = if vertical {
            LayoutVector2D::new(info.offset.x, least.y + (most.y - least.y) * part)
        } else {
            LayoutVector2D::new(least.x + (most.x - least.x) * part, info.offset.y)
        };
        let offset = self.pipelines.get_mut(&pipeline_id).and_then(|details| {
            details.scroll_tree.set_scroll_offset_for_node_with_external_scroll_id(
                id,
                to,
                ScrollType::InputEvents,
            )
        });
        if let Some(offset) = offset {
            self.send_scroll_positions_to_layout_for_pipeline(pipeline_id, id);
            self.scrollbars.scrolled.push(ScrollResult {
                hit_test_result: PaintHitTestResult {
                    pipeline_id,
                    point_in_viewport: Default::default(),
                    external_scroll_id: id,
                },
                external_scroll_id: id,
                offset,
            });
        }
    }
}
