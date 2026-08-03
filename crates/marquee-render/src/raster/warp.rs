//! §5.3's homography, executed cell by cell.
//!
//! A projective map is not affine, and `tiny-skia` transforms are — so the
//! quad is cut into cells small enough that an affine per cell is
//! indistinguishable from the projection it approximates. Each cell is clipped
//! to its *exact* projected outline, so the approximation lives inside a cell
//! and never at the join between two.
//!
//! Two callers, one walk: `DrawOp::Mesh` supplies a decoded asset and cells the
//! IR carries, `LayerEffect::Warp` supplies a group's own offscreen and cells
//! computed here. Subdivision is this stage's business because it is the stage
//! that knows the render scale — the same reason curve flattening lives here.

use marquee_scene::{Point, Rect};
use tiny_skia::{
    BlendMode, FillRule, IntRect, Mask, Paint, Pattern, Pixmap, PixmapPaint, PixmapRef, SpreadMode,
    Transform,
};

use crate::layout::ir::{Affine, MeshCell, PathData, Quad};
use crate::raster::{paint, path};

/// The most cells one warped group is cut into, per axis. §5.3's figure: at this
/// density the projective error inside a cell is below a pixel.
const MAX_CELLS: usize = 24;

/// The fewest. A gently turned quad still needs more than one cell, because one
/// cell is exactly the affine approximation the subdivision exists to escape.
const MIN_CELLS: usize = 4;

/// How many device pixels of projected quad one cell covers before another is
/// added. Device pixels, so a 0.25× preview asks for a quarter of the cells a
/// 1× export does — the scale is already in the geometry by the time it is here.
const PIXELS_PER_CELL: f32 = 96.0;

/// How far, in device pixels, each cell reaches past its neighbour's edge.
///
/// Two antialiased edges meeting exactly on a shared boundary each cover about
/// half of the pixels along it, and half plus half is not one — the boundary
/// comes out lighter than the surface, which on a whole device reads as a grid
/// drawn across it. Overlapping by a pixel makes the second cell paint over the
/// first's soft edge instead of beside it.
const SEAM_OVERLAP_PX: f32 = 1.0;

/// Draws `source` mapped onto `onto`, both in device space.
///
/// `src` is where the source pixmap sits in device space; its top-left is the
/// pixmap's own origin.
///
/// The cells are laid into a surface of their own before anything reaches the
/// target, and that is not an optimization. Cells overlap so that no seam of
/// background shows between them, and painting overlapping translucent cells
/// straight onto the target composites those bands twice — a 50% group comes
/// out at 75% along every join, which is the same seam again in the opposite
/// direction. On their own surface they *replace* instead, so an overlap costs
/// nothing. Replacing needs them aliased, since a soft edge would replace solid
/// pixels with partial ones; the quad's own outline is what carries the
/// antialiasing, applied once when the finished surface is composited.
pub(super) fn draw(
    target: &mut Pixmap,
    source: PixmapRef<'_>,
    src: Rect,
    onto: Quad,
    clip: Option<&Mask>,
) {
    let Some(area) = covered(onto, target) else {
        return;
    };
    let Some(mut surface) = Pixmap::new(area.width(), area.height()) else {
        return;
    };
    let Some(edge) = outline(onto, target, clip) else {
        return;
    };

    let into_surface = Transform::from_translate(-(area.left() as f32), -(area.top() as f32));
    fill(&mut surface, source, &cells(src, onto), Style::replacing(), into_surface, None);

    target.draw_pixmap(
        area.left(),
        area.top(),
        surface.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        Some(&edge),
    );
}

/// `DrawOp::Mesh`: cells the IR carries, composited straight onto the target.
///
/// The op's cells tile without overlapping, so they neither seam nor
/// double-composite, and each keeps its own antialiased edge.
pub(super) fn draw_cells(
    target: &mut Pixmap,
    source: PixmapRef<'_>,
    cells: &[MeshCell],
    opacity: f32,
    transform: Transform,
    clip: Option<&Mask>,
) {
    fill(target, source, cells, Style::over(opacity), transform, clip);
}

/// How a cell is laid down: what it does to what is already there, and whether
/// its own edge is softened.
struct Style {
    opacity: f32,
    blend: BlendMode,
    anti_alias: bool,
}

impl Style {
    fn over(opacity: f32) -> Self {
        Self { opacity, blend: BlendMode::SourceOver, anti_alias: true }
    }

    fn replacing() -> Self {
        Self { opacity: 1.0, blend: BlendMode::Source, anti_alias: false }
    }
}

/// The walk both callers share: one pattern fill per cell, clipped to the cell.
fn fill(
    target: &mut Pixmap,
    source: PixmapRef<'_>,
    cells: &[MeshCell],
    style: Style,
    transform: Transform,
    clip: Option<&Mask>,
) {
    for cell in cells {
        let Some(outline) = path::build(&PathData::Quad(cell.clip)) else {
            continue;
        };
        let paint = Paint {
            shader: Pattern::new(
                source,
                SpreadMode::Pad,
                tiny_skia::FilterQuality::Bilinear,
                style.opacity.clamp(0.0, 1.0),
                paint::to_transform(cell.transform),
            ),
            anti_alias: style.anti_alias,
            blend_mode: style.blend,
            ..Paint::default()
        };
        target.fill_path(&outline, &paint, FillRule::Winding, transform, clip);
    }
}

/// The part of `target` the quad can cover.
fn covered(onto: Quad, target: &Pixmap) -> Option<IntRect> {
    let whole = IntRect::from_xywh(0, 0, target.width(), target.height())?.to_rect();
    path::to_skia_rect(onto.bounds())?.intersect(&whole)?.round_out()
}

/// The quad's own outline as a mask, narrowed by whatever clip is already in
/// force. This is where the warp's edge gets its antialiasing.
fn outline(onto: Quad, target: &Pixmap, clip: Option<&Mask>) -> Option<Mask> {
    let shape = path::build(&PathData::Quad(onto))?;
    match clip {
        Some(existing) => {
            let mut narrowed = existing.clone();
            narrowed.intersect_path(&shape, FillRule::Winding, true, Transform::identity());
            Some(narrowed)
        }
        None => {
            let mut mask = Mask::new(target.width(), target.height())?;
            mask.fill_path(&shape, FillRule::Winding, true, Transform::identity());
            Some(mask)
        }
    }
}

/// Cells covering `src`, mapped onto `onto`.
///
/// A cell's `src` is in the source pixmap's own pixels, its `clip` is the exact
/// projected outline, and its `transform` is the affine that agrees with the
/// projection at three of the cell's four corners — which is what makes the
/// remaining error sub-pixel rather than merely small.
pub(super) fn cells(src: Rect, onto: Quad) -> Vec<MeshCell> {
    let map = Homography::onto(onto);
    let (columns, rows) = counts(onto);
    let (step_u, step_v) = (1.0 / columns as f32, 1.0 / rows as f32);
    // The overlap is a distance on screen, so it has to be converted into the
    // parameter space the cells are cut in — a pixel is a larger fraction of a
    // small quad than of a large one.
    let bounds = onto.bounds();
    let overlap = |extent: f32, step: f32| {
        if extent > f32::EPSILON { (SEAM_OVERLAP_PX / extent).min(step) } else { 0.0 }
    };
    let (bleed_u, bleed_v) = (overlap(bounds.w, step_u), overlap(bounds.h, step_v));

    let mut cells = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            let u0 = column as f32 * step_u;
            let v0 = row as f32 * step_v;
            // The last row and column stop at the edge: overlapping past it
            // would spill the group outside the quad it was mapped onto.
            let u1 = (u0 + step_u + bleed_u).min(1.0);
            let v1 = (v0 + step_v + bleed_v).min(1.0);

            cells.push(cell(&map, src, (u0, v0), (u1, v1)));
        }
    }
    cells
}

fn cell(map: &Homography, src: Rect, from: (f32, f32), to: (f32, f32)) -> MeshCell {
    let ((u0, v0), (u1, v1)) = (from, to);
    let source = Rect::new(u0 * src.w, v0 * src.h, (u1 - u0) * src.w, (v1 - v0) * src.h);

    let corners = [map.apply(u0, v0), map.apply(u1, v0), map.apply(u1, v1), map.apply(u0, v1)];
    MeshCell {
        src: source,
        transform: fitting(source, corners[0], corners[1], corners[3]),
        clip: Quad(corners),
    }
}

/// The affine taking `source`'s top-left, top-right and bottom-left corners onto
/// the three points given. Three corners determine an affine; the fourth is
/// where the projection and the approximation differ.
fn fitting(source: Rect, top_left: Point, top_right: Point, bottom_left: Point) -> Affine {
    let (across, down) = (source.w.max(f32::EPSILON), source.h.max(f32::EPSILON));
    let a = (top_right.x - top_left.x) / across;
    let b = (top_right.y - top_left.y) / across;
    let c = (bottom_left.x - top_left.x) / down;
    let d = (bottom_left.y - top_left.y) / down;

    Affine {
        a,
        b,
        c,
        d,
        e: top_left.x - a * source.x - c * source.y,
        f: top_left.y - b * source.x - d * source.y,
    }
}

/// How many cells across and down, from the quad's projected size in device
/// pixels. More pixels buy more cells; the clamp keeps a huge quad from paying
/// for cells finer than §5.3 asks for.
fn counts(onto: Quad) -> (usize, usize) {
    let bounds = onto.bounds();
    let per_axis = |extent: f32| {
        let wanted = (extent / PIXELS_PER_CELL).ceil();
        if wanted.is_finite() { (wanted as usize).clamp(MIN_CELLS, MAX_CELLS) } else { MIN_CELLS }
    };
    (per_axis(bounds.w), per_axis(bounds.h))
}

/// The projective map from the unit square onto a quad.
///
/// `[a b c; d e f; g h 1]`, applied to `(u, v, 1)` and divided through by the
/// third component — the perspective divide §5.3 asks for.
struct Homography {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
    g: f32,
    h: f32,
}

impl Homography {
    /// Corners are clockwise from top-left, matching `Quad` everywhere else, so
    /// they correspond to `(0,0)`, `(1,0)`, `(1,1)`, `(0,1)`.
    fn onto(quad: Quad) -> Self {
        let [p0, p1, p2, p3] = quad.0;
        let (sx, sy) = (p0.x - p1.x + p2.x - p3.x, p0.y - p1.y + p2.y - p3.y);
        let denominator = (p1.x - p2.x) * (p3.y - p2.y) - (p3.x - p2.x) * (p1.y - p2.y);

        // A parallelogram — which is every affine case, including no turn at all
        // — has no perspective term, and its denominator is zero. So is a
        // collapsed quad's, and treating that as affine draws nothing rather
        // than dividing by it.
        let (g, h) = if denominator.abs() < f32::EPSILON {
            (0.0, 0.0)
        } else {
            (
                (sx * (p3.y - p2.y) - (p3.x - p2.x) * sy) / denominator,
                ((p1.x - p2.x) * sy - sx * (p1.y - p2.y)) / denominator,
            )
        };

        Self {
            a: p1.x - p0.x + g * p1.x,
            b: p3.x - p0.x + h * p3.x,
            c: p0.x,
            d: p1.y - p0.y + g * p1.y,
            e: p3.y - p0.y + h * p3.y,
            f: p0.y,
            g,
            h,
        }
    }

    fn apply(&self, u: f32, v: f32) -> Point {
        let w = self.g * u + self.h * v + 1.0;
        let w = if w.abs() < f32::EPSILON { f32::EPSILON } else { w };
        Point {
            x: (self.a * u + self.b * v + self.c) / w,
            y: (self.d * u + self.e * v + self.f) / w,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(points: [(f32, f32); 4]) -> Quad {
        Quad(points.map(|(x, y)| Point { x, y }))
    }

    fn rect_quad(rect: Rect) -> Quad {
        quad([
            (rect.x, rect.y),
            (rect.right(), rect.y),
            (rect.right(), rect.bottom()),
            (rect.x, rect.bottom()),
        ])
    }

    fn close(left: Point, right: Point) -> bool {
        (left.x - right.x).abs() < 0.01 && (left.y - right.y).abs() < 0.01
    }

    #[test]
    fn drawing_puts_the_source_inside_the_quad() {
        let mut source = Pixmap::new(40, 40).expect("a source");
        source.fill(tiny_skia::Color::WHITE);
        let mut target = Pixmap::new(40, 40).expect("a target");

        draw(
            &mut target,
            source.as_ref(),
            Rect::new(0.0, 0.0, 40.0, 40.0),
            rect_quad(Rect::new(0.0, 0.0, 20.0, 20.0)),
            None,
        );

        assert_eq!(target.pixel(10, 10).expect("in bounds").alpha(), 255, "inside the quad");
        assert_eq!(target.pixel(30, 30).expect("in bounds").alpha(), 0, "outside it");
    }

    #[test]
    fn the_homography_lands_on_each_corner_of_the_quad_it_was_built_from() {
        let target = quad([(10.0, 20.0), (110.0, 5.0), (120.0, 90.0), (0.0, 70.0)]);

        let map = Homography::onto(target);

        for (corner, (u, v)) in
            target.0.iter().zip([(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])
        {
            assert!(close(map.apply(u, v), *corner), "corner ({u}, {v}) must land exactly");
        }
    }

    #[test]
    fn a_parallelogram_has_no_perspective_term() {
        let map = Homography::onto(quad([(0.0, 0.0), (100.0, 0.0), (140.0, 50.0), (40.0, 50.0)]));

        assert_eq!((map.g, map.h), (0.0, 0.0), "an affine quad divides by one");
    }

    #[test]
    fn a_perspective_quad_maps_its_centre_off_the_geometric_middle() {
        // A trapezoid: the far edge is shorter, so equal steps in `u` cover
        // less ground there. The midpoint of the source maps nearer the wide
        // edge than halfway — which is the whole difference between a
        // projective map and a bilinear one.
        let map = Homography::onto(quad([(0.0, 0.0), (100.0, 20.0), (100.0, 80.0), (0.0, 100.0)]));

        let middle = map.apply(0.5, 0.5);

        assert!(middle.y > 50.0, "expected the divide to pull the centre toward the near edge");
    }

    #[test]
    fn cells_cover_the_source_from_edge_to_edge() {
        let source = Rect::new(0.0, 0.0, 200.0, 400.0);

        let cells = cells(source, rect_quad(Rect::new(0.0, 0.0, 200.0, 400.0)));

        let first = cells.first().expect("a warp produces cells");
        let last = cells.last().expect("a warp produces cells");
        assert_eq!((first.src.x, first.src.y), (0.0, 0.0), "the first cell starts at the origin");
        assert!(
            last.src.right() >= source.w - 0.01 && last.src.bottom() >= source.h - 0.01,
            "the last cell reaches the far corner"
        );
    }

    #[test]
    fn neighbouring_cells_overlap_rather_than_meet() {
        let cells = cells(Rect::new(0.0, 0.0, 400.0, 400.0), rect_quad(Rect::new(0.0, 0.0, 400.0, 400.0)));
        let (columns, _) = counts(rect_quad(Rect::new(0.0, 0.0, 400.0, 400.0)));

        let first = cells[0];
        let second = cells[1];

        assert!(columns > 1, "this fixture is only meaningful with more than one column");
        assert!(
            second.clip.0[0].x < first.clip.0[1].x,
            "a cell must start before its neighbour ends, or antialiasing leaves a seam"
        );
    }

    #[test]
    fn a_bigger_quad_is_cut_into_more_cells_than_a_small_one() {
        let small = counts(rect_quad(Rect::new(0.0, 0.0, 200.0, 200.0)));
        let large = counts(rect_quad(Rect::new(0.0, 0.0, 2000.0, 2000.0)));

        assert!(large.0 > small.0 && large.1 > small.1, "cells follow the projected size");
    }

    #[test]
    fn cell_counts_stay_within_the_declared_bounds() {
        let tiny = counts(rect_quad(Rect::new(0.0, 0.0, 1.0, 1.0)));
        let enormous = counts(rect_quad(Rect::new(0.0, 0.0, 100_000.0, 100_000.0)));

        assert_eq!(tiny, (MIN_CELLS, MIN_CELLS));
        assert_eq!(enormous, (MAX_CELLS, MAX_CELLS));
    }

    #[test]
    fn a_cells_affine_agrees_with_the_projection_at_the_corners_it_is_built_from() {
        let source = Rect::new(0.0, 0.0, 100.0, 100.0);
        let target = quad([(0.0, 0.0), (200.0, 30.0), (180.0, 220.0), (20.0, 180.0)]);

        let cells = cells(source, target);
        let cell = cells[0];

        let mapped = cell.transform.apply(Point { x: cell.src.x, y: cell.src.y });
        assert!(close(mapped, cell.clip.0[0]), "the cell's own top-left must be exact");
    }
}
