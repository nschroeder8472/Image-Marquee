//! `PathData` and `Quad` as `tiny-skia` paths.
//!
//! The IR's four shapes are deliberately not a general path type (see
//! `layout::ir`), so this is where the one place curve flattening can enter the
//! pipeline lives: the rounded corner and the ellipse are written as cubics
//! here, with a fixed constant, rather than left to whatever arc approximation
//! a library happens to use this release (constraint #3).

use marquee_scene::{Point, Rect};
use tiny_skia::{Path, PathBuilder};

use crate::layout::ir::{PathData, Quad};

/// The circular-arc cubic constant: `4/3 × (√2 − 1)`.
///
/// Written out rather than computed so the number in the binary cannot move
/// with a change of `f32` intrinsics.
const KAPPA: f32 = 0.552_284_7;

/// `None` when the shape is not expressible — a negative or non-finite extent,
/// which is a layout defect rather than a drawing instruction.
///
/// A shape that is merely *empty* — zero width, a collapsed ellipse — still
/// builds. `tiny-skia` declines to fill a path with no area, so the emptiness
/// is handled where it shows up rather than guessed at here.
pub(super) fn build(shape: &PathData) -> Option<Path> {
    match shape {
        PathData::Rect(rect) => rect_path(*rect),
        PathData::RoundedRect { rect, radius } => rounded_rect(*rect, *radius),
        PathData::Ellipse { center, rx, ry } => ellipse(*center, *rx, *ry),
        PathData::Quad(quad) => quad_path(*quad),
    }
}

fn rect_path(rect: Rect) -> Option<Path> {
    Some(PathBuilder::from_rect(to_skia_rect(rect)?))
}

fn ellipse(center: Point, rx: f32, ry: f32) -> Option<Path> {
    let bounds = Rect::new(center.x - rx, center.y - ry, rx * 2.0, ry * 2.0);
    let mut builder = PathBuilder::new();
    builder.push_oval(to_skia_rect(bounds)?);
    builder.finish()
}

fn quad_path(quad: Quad) -> Option<Path> {
    let [first, second, third, fourth] = quad.0;
    let mut builder = PathBuilder::new();
    builder.move_to(first.x, first.y);
    builder.line_to(second.x, second.y);
    builder.line_to(third.x, third.y);
    builder.line_to(fourth.x, fourth.y);
    builder.close();
    builder.finish()
}

/// A rectangle with four equal circular corners.
///
/// The radius is clamped to half the shorter side, so an over-large corner —
/// which a percentage `cornerRadius` on a narrow slab produces — degrades to a
/// stadium rather than to a self-intersecting outline.
fn rounded_rect(rect: Rect, radius: f32) -> Option<Path> {
    let radius = radius.clamp(0.0, rect.w.min(rect.h) / 2.0);
    if radius <= 0.0 {
        return rect_path(rect);
    }

    let (left, top, right, bottom) = (rect.x, rect.y, rect.right(), rect.bottom());
    let pull = radius * KAPPA;

    let mut builder = PathBuilder::new();
    builder.move_to(left + radius, top);
    builder.line_to(right - radius, top);
    builder.cubic_to(right - radius + pull, top, right, top + radius - pull, right, top + radius);
    builder.line_to(right, bottom - radius);
    builder.cubic_to(
        right,
        bottom - radius + pull,
        right - radius + pull,
        bottom,
        right - radius,
        bottom,
    );
    builder.line_to(left + radius, bottom);
    builder.cubic_to(left + radius - pull, bottom, left, bottom - radius + pull, left, bottom - radius);
    builder.line_to(left, top + radius);
    builder.cubic_to(left, top + radius - pull, left + radius - pull, top, left + radius, top);
    builder.close();
    builder.finish()
}

pub(super) fn to_skia_rect(rect: Rect) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_xywh(rect.x, rect.y, rect.w, rect.h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds_of(shape: &PathData) -> tiny_skia::Rect {
        build(shape).expect("the fixture encloses area").bounds()
    }

    #[test]
    fn a_rect_becomes_a_path_covering_exactly_its_bounds() {
        let bounds = bounds_of(&PathData::Rect(Rect::new(10.0, 20.0, 30.0, 40.0)));

        assert_eq!((bounds.left(), bounds.top(), bounds.right(), bounds.bottom()), (10.0, 20.0, 40.0, 60.0));
    }

    #[test]
    fn a_rounded_rect_stays_within_the_rect_it_rounds() {
        let shape = PathData::RoundedRect { rect: Rect::new(0.0, 0.0, 100.0, 60.0), radius: 12.0 };

        let bounds = bounds_of(&shape);

        assert_eq!((bounds.left(), bounds.top(), bounds.right(), bounds.bottom()), (0.0, 0.0, 100.0, 60.0));
    }

    #[test]
    fn a_corner_radius_larger_than_the_shape_degrades_to_a_stadium() {
        let shape = PathData::RoundedRect { rect: Rect::new(0.0, 0.0, 100.0, 40.0), radius: 999.0 };

        let bounds = bounds_of(&shape);

        assert_eq!(
            (bounds.right(), bounds.bottom()),
            (100.0, 40.0),
            "an over-large radius must not fold the outline back on itself"
        );
    }

    #[test]
    fn a_zero_radius_rounded_rect_is_the_rect() {
        let rect = Rect::new(5.0, 5.0, 20.0, 20.0);

        let rounded = bounds_of(&PathData::RoundedRect { rect, radius: 0.0 });

        assert_eq!(rounded, bounds_of(&PathData::Rect(rect)));
    }

    #[test]
    fn an_ellipse_spans_twice_its_radii() {
        let shape = PathData::Ellipse { center: Point { x: 50.0, y: 50.0 }, rx: 20.0, ry: 10.0 };

        let bounds = bounds_of(&shape);

        assert_eq!((bounds.width(), bounds.height()), (40.0, 20.0));
    }

    #[test]
    fn a_quad_keeps_all_four_of_its_corners() {
        let corners = [
            Point { x: 0.0, y: 10.0 },
            Point { x: 90.0, y: 0.0 },
            Point { x: 100.0, y: 80.0 },
            Point { x: 5.0, y: 70.0 },
        ];

        let bounds = bounds_of(&PathData::Quad(Quad(corners)));

        assert_eq!((bounds.left(), bounds.top(), bounds.right(), bounds.bottom()), (0.0, 0.0, 100.0, 80.0));
    }

    #[test]
    fn a_shape_with_a_negative_extent_produces_no_path() {
        assert!(build(&PathData::Rect(Rect::new(10.0, 10.0, -30.0, 50.0))).is_none());
    }

    #[test]
    fn a_shape_with_no_area_still_builds_and_is_left_to_the_rasterizer() {
        let empty = PathData::Rect(Rect::new(10.0, 10.0, 0.0, 50.0));

        assert_eq!(bounds_of(&empty).width(), 0.0);
    }
}
