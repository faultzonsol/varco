/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what of a drawing is at a point. Layout knows an `<svg>` as one box; here the tree
//! that usvg makes of it is looked through, from what is painted last.
//! <https://svgwg.org/svg2-draft/interact.html#pointer-processing>

use kurbo::{BezPath, Cap, Join, Point, Shape, Stroke, StrokeOpts};
use resvg::usvg::tiny_skia_path::{PathSegment, Point as SkiaPoint, Transform};
use resvg::usvg::{ClipPath, FillRule, Group, LineCap, LineJoin, Node, Path, Text};

/// A `<text>`, and the point in its own units.
pub(super) type InText<'a> = Option<(&'a Text, (f32, f32))>;

/// Offers `take` what is at `point` of this group, the nearest to the eye first, until it takes
/// one: the ids from the outermost group to the shape, those that have one.
pub(super) fn look<'a>(
    group: &'a Group,
    point: (f32, f32),
    ids: &mut Vec<&'a str>,
    take: &mut dyn FnMut(&[&'a str], InText<'a>) -> bool,
) -> bool {
    group.children().iter().rev().any(|node| {
        let known = ids.len();
        if !node.id().is_empty() {
            ids.push(node.id());
        }
        let taken = match node {
            Node::Group(inner) => into(inner.transform(), point).is_some_and(|point| {
                inner.clip_path().is_none_or(|clip| is_in_clip(clip, point)) &&
                    look(inner, point, ids, take)
            }),
            Node::Path(path) => {
                is_in_box(node, point) && is_on(path, point) && take(ids, None)
            },
            Node::Image(image) => image.is_visible() && is_in_box(node, point) && take(ids, None),
            Node::Text(text) => is_in_box(node, point) && take(ids, Some((text, point))),
        };
        ids.truncate(known);
        taken
    })
}

fn into(transform: Transform, (x, y): (f32, f32)) -> Option<(f32, f32)> {
    let mut point = SkiaPoint::from_xy(x, y);
    transform.invert()?.map_point(&mut point);
    Some((point.x, point.y))
}

fn is_in_box(node: &Node, (x, y): (f32, f32)) -> bool {
    node.stroke_bounding_box().is_some_and(|area| {
        (area.left()..=area.right()).contains(&x) && (area.top()..=area.bottom()).contains(&y)
    })
}

fn is_in_clip(clip: &ClipPath, point: (f32, f32)) -> bool {
    fn is_in(group: &Group, point: (f32, f32)) -> bool {
        group.children().iter().any(|node| match node {
            Node::Group(inner) => into(inner.transform(), point).is_some_and(|point| {
                inner.clip_path().is_none_or(|clip| is_in_clip(clip, point)) && is_in(inner, point)
            }),
            Node::Path(path) => is_in_box(node, point) && is_on(path, point),
            _ => is_in_box(node, point),
        })
    }
    clip.clip_path().is_none_or(|clip| is_in_clip(clip, point)) &&
        into(clip.transform(), point).is_some_and(|point| is_in(clip.root(), point))
}

/// Whether the point is where this shape is painted, with whatever opacity.
fn is_on(path: &Path, (x, y): (f32, f32)) -> bool {
    if !path.is_visible() {
        return false;
    }
    let of = |point: SkiaPoint| Point::new(point.x as f64, point.y as f64);
    let point = Point::new(x as f64, y as f64);
    let mut outline = BezPath::new();
    for segment in path.data().segments() {
        match segment {
            PathSegment::MoveTo(to) => outline.move_to(of(to)),
            PathSegment::LineTo(to) => outline.line_to(of(to)),
            PathSegment::QuadTo(a, to) => outline.quad_to(of(a), of(to)),
            PathSegment::CubicTo(a, b, to) => outline.curve_to(of(a), of(b), of(to)),
            PathSegment::Close => outline.close_path(),
        }
    }
    if let Some(fill) = path.fill() {
        // A fill closes what is left open.
        let mut closed = BezPath::new();
        for element in outline.elements() {
            if matches!(element, kurbo::PathEl::MoveTo(_)) && !closed.elements().is_empty() {
                closed.close_path();
            }
            closed.push(*element);
        }
        closed.close_path();
        let winding = closed.winding(point);
        if match fill.rule() {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding % 2 != 0,
        } {
            return true;
        }
    }
    path.stroke().is_some_and(|stroke| {
        let width = stroke.width().get() as f64;
        let style = Stroke::new(width)
            .with_caps(match stroke.linecap() {
                LineCap::Butt => Cap::Butt,
                LineCap::Round => Cap::Round,
                LineCap::Square => Cap::Square,
            })
            .with_join(match stroke.linejoin() {
                LineJoin::Miter | LineJoin::MiterClip => Join::Miter,
                LineJoin::Round => Join::Round,
                LineJoin::Bevel => Join::Bevel,
            })
            .with_miter_limit(stroke.miterlimit().get() as f64);
        kurbo::stroke(outline.iter(), &style, &StrokeOpts::default(), width / 50.).winding(point) != 0
    })
}

/// How many characters, blanks aside, come before the one at the point.
pub(super) fn characters_before(text: &Text, (x, y): (f32, f32)) -> usize {
    let content: String = text.chunks().iter().map(|chunk| chunk.text()).collect();
    let (mut byte, mut before) = (0, 0);
    let mut nearest: Option<((f32, f32), usize)> = None;
    for span in text.layouted() {
        for glyph in &span.positioned_glyphs {
            // The glyphs after the first of a cluster repeat its text.
            if glyph.text.is_empty() || !content[byte..].starts_with(&glyph.text) {
                continue;
            }
            byte += glyph.text.len();
            let characters = glyph.text.chars().filter(|c| !c.is_whitespace()).count();
            if characters == 0 {
                continue;
            }
            // The nearest line, and there the last one that begins before the point.
            let at = glyph.transform();
            let line = (at.ty - y - glyph.font_size() * 0.35).abs();
            let along = if at.tx <= x { x - at.tx } else { 1e6 + at.tx - x };
            if nearest.is_none_or(|(best, _)| (line, along) < best) {
                nearest = Some(((line, along), before));
            }
            before += characters;
        }
    }
    nearest.map_or(0, |(_, before)| before)
}
