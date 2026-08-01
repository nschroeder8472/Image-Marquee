//! The `DrawList` — plain data describing what to paint, and nothing about how.
//!
//! This type is the seam the whole crate is built around. `layout/` produces it
//! from a `ResolvedScene` without touching a pixel, and `raster/` executes it
//! without ever seeing a `Scene`. Two consequences the blueprint was after:
//! geometry becomes assertable with `assert_eq!`, and a golden-image failure can
//! be diffed at primitive level rather than as "some pixels moved".
//!
//! Everything here is concrete. No `@token`, no preset, no percentage — those
//! are resolved a layer in. `PartialEq` is derived throughout on purpose; it is
//! what makes the layout tests possible.

use marquee_scene::{Degrees, PatternKind, Point, Rect, Rgba, Seed, SizePx};

use crate::assets::AssetId;
use crate::fonts::{FontId, PositionedGlyph};

/// How far a blur of a given sigma reaches. Three standard deviations covers
/// ~99.7% of a Gaussian, which is the point past which the remainder cannot
/// change an 8-bit channel.
const BLUR_REACH: f32 = 3.0;

/// Stands in for "this could be anywhere" when a transform cannot be inverted.
const EVERYWHERE: Rect =
    Rect { x: f32::MIN / 2.0, y: f32::MIN / 2.0, w: f32::MAX, h: f32::MAX };

#[derive(Clone, Debug, PartialEq)]
pub struct DrawList {
    pub sheet: SheetGeometry,
    pub ops: Vec<DrawOp>,
}

/// The sheet is `count` frames wide and one frame tall (§5.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetGeometry {
    pub frame: SizePx,
    pub count: usize,
}

impl SheetGeometry {
    pub fn width(&self) -> f32 {
        self.frame.w as f32 * self.count as f32
    }

    pub fn height(&self) -> f32 {
        self.frame.h as f32
    }

    /// The whole sheet in sheet space.
    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width(), self.height())
    }

    /// Frame `index` in sheet space.
    pub fn frame_rect(&self, index: usize) -> Rect {
        Rect::new(self.frame.w as f32 * index as f32, 0.0, self.frame.w as f32, self.frame.h as f32)
    }

    /// A contiguous run of frames in sheet space — what shared sheet art is
    /// emitted against when `standalone` frames interrupt it.
    pub fn span_rect(&self, from: usize, count: usize) -> Rect {
        Rect::new(
            self.frame.w as f32 * from as f32,
            0.0,
            self.frame.w as f32 * count as f32,
            self.frame.h as f32,
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DrawOp {
    FillPath {
        path: PathData,
        paint: Paint,
        blend: BlendMode,
    },
    /// §5.3's homography, as a per-cell affine mesh. Defined here so the IR is
    /// stable across the phase boundary; layout emits it in Phase 4, when poses
    /// stop being flat.
    Mesh {
        asset: AssetId,
        cells: Vec<MeshCell>,
        opacity: f32,
    },
    Glyphs(GlyphRun),
    /// Seeded procedural noise. The seed travels in the op so `raster/` stays
    /// stateless and the same document produces the same grain everywhere
    /// (constraint #3).
    Noise {
        region: Rect,
        seed: Seed,
        grain: f32,
        opacity: f32,
    },
    /// A repeating procedural fill: dots, lines, grid, crosshatch (§5.4).
    ///
    /// One op rather than the shapes it stands for. A 24 px grid over a
    /// 1320×2868 frame is ~6,600 primitives; emitting them individually would
    /// make every `DrawList` assertion unreadable and every slice expensive, for
    /// a figure the rasterizer can generate from these five numbers.
    Pattern {
        region: Rect,
        kind: PatternKind,
        spacing: f32,
        thickness: f32,
        color: Rgba,
        angle: Degrees,
    },
    /// A group rendered offscreen and then composited. Carrying blur, opacity
    /// and offset here is what lets shadows, backdrop blur and the §5.3 contact
    /// shadow share one mechanism instead of one op each.
    Layer {
        ops: Vec<DrawOp>,
        effect: LayerEffect,
    },
    PushClip {
        path: PathData,
        antialias: bool,
    },
    PopClip,
}

impl DrawOp {
    /// Where this op can put ink, in the space it was emitted in.
    ///
    /// `None` for the clip ops: they place no ink, and their extent is not what
    /// decides whether they matter to a frame — a clip must survive slicing
    /// whenever anything between it and its `PopClip` does.
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            Self::FillPath { path, .. } => Some(path.bounds()),
            Self::Mesh { cells, .. } => {
                cells.iter().map(|cell| cell.clip.bounds()).reduce(Rect::union)
            }
            Self::Glyphs(run) => Some(run.bounds),
            Self::Noise { region, .. } | Self::Pattern { region, .. } => Some(*region),
            Self::Layer { ops, effect } => {
                let inner = ops.iter().filter_map(Self::bounds).reduce(Rect::union)?;
                Some(effect.reach(inner))
            }
            Self::PushClip { .. } | Self::PopClip => None,
        }
    }

    /// Moves the op in its own space. Recurses, because a `Layer` holds ops in
    /// the same space as its parent.
    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        match self {
            Self::FillPath { path, paint, blend } => Self::FillPath {
                path: path.translated(dx, dy),
                paint: paint.translated(dx, dy),
                blend: *blend,
            },
            Self::Mesh { asset, cells, opacity } => Self::Mesh {
                asset: *asset,
                cells: cells.iter().map(|cell| cell.translated(dx, dy)).collect(),
                opacity: *opacity,
            },
            Self::Glyphs(run) => Self::Glyphs(run.translated(dx, dy)),
            Self::Noise { region, seed, grain, opacity } => Self::Noise {
                region: region.translated(dx, dy),
                seed: *seed,
                grain: *grain,
                opacity: *opacity,
            },
            Self::Pattern { region, kind, spacing, thickness, color, angle } => Self::Pattern {
                region: region.translated(dx, dy),
                kind: *kind,
                spacing: *spacing,
                thickness: *thickness,
                color: *color,
                angle: *angle,
            },
            Self::Layer { ops, effect } => Self::Layer {
                ops: ops.iter().map(|op| op.translated(dx, dy)).collect(),
                effect: *effect,
            },
            Self::PushClip { path, antialias } => {
                Self::PushClip { path: path.translated(dx, dy), antialias: *antialias }
            }
            Self::PopClip => Self::PopClip,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayerEffect {
    Blur { sigma: f32 },
    Opacity(f32),
    Offset(Point),
    /// Rotation and anything else affine. `Offset` stays its own variant
    /// because a translation is the common case and reads clearer than a matrix
    /// in a test failure.
    Transform(Affine),
}

impl LayerEffect {
    /// Where the effect can put ink given what the group covers. A blur spreads,
    /// an offset moves, opacity does neither.
    fn reach(self, inner: Rect) -> Rect {
        match self {
            Self::Blur { sigma } => inner.inflated(sigma * BLUR_REACH),
            Self::Opacity(_) => inner,
            Self::Offset(by) => inner.translated(by.x, by.y),
            Self::Transform(affine) => affine.map_rect(inner),
        }
    }

    /// The inverse: which part of the group can end up inside `target`.
    ///
    /// Slicing needs this direction. Filtering a shadow's contents against the
    /// frame itself would drop the very ops whose blur or offset is what carries
    /// them into it. `raster/` needs the same answer for the same reason, when
    /// it decides how much of the plane a group has to be rendered over.
    pub(crate) fn source_region(self, target: Rect) -> Rect {
        match self {
            Self::Blur { sigma } => target.inflated(sigma * BLUR_REACH),
            Self::Opacity(_) => target,
            Self::Offset(by) => target.translated(-by.x, -by.y),
            // A degenerate transform collapses the group to nothing, but
            // deciding that here would drop ops on a matrix this function
            // cannot inspect closely. Keeping everything is the safe direction:
            // slicing may be conservative, never lossy.
            Self::Transform(affine) => affine.inverted().map_or(EVERYWHERE, |back| back.map_rect(target)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshCell {
    /// The source region, in the asset's own pixels.
    pub src: Rect,
    pub transform: Affine,
    pub clip: Quad,
}

impl MeshCell {
    fn translated(self, dx: f32, dy: f32) -> Self {
        Self {
            src: self.src,
            transform: self.transform.then_translate(dx, dy),
            clip: self.clip.translated(dx, dy),
        }
    }
}

// ------------------------------------------------------------------- paths --

/// The shapes Phase 1 can draw.
///
/// Deliberately not a general path type with move/line/curve verbs: every shape
/// the §5.4 backgrounds, the §5.2 procedural device and the §8.3 text box need
/// is one of these four, and a general path would put curve flattening — a
/// determinism risk — in the IR rather than in one rasterizer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathData {
    Rect(Rect),
    RoundedRect { rect: Rect, radius: f32 },
    Ellipse { center: Point, rx: f32, ry: f32 },
    Quad(Quad),
}

impl PathData {
    pub fn bounds(&self) -> Rect {
        match self {
            Self::Rect(rect) => *rect,
            Self::RoundedRect { rect, .. } => *rect,
            Self::Ellipse { center, rx, ry } => {
                Rect::new(center.x - rx, center.y - ry, rx * 2.0, ry * 2.0)
            }
            Self::Quad(quad) => quad.bounds(),
        }
    }

    fn translated(&self, dx: f32, dy: f32) -> Self {
        match self {
            Self::Rect(rect) => Self::Rect(rect.translated(dx, dy)),
            Self::RoundedRect { rect, radius } => {
                Self::RoundedRect { rect: rect.translated(dx, dy), radius: *radius }
            }
            Self::Ellipse { center, rx, ry } => Self::Ellipse {
                center: Point { x: center.x + dx, y: center.y + dy },
                rx: *rx,
                ry: *ry,
            },
            Self::Quad(quad) => Self::Quad(quad.translated(dx, dy)),
        }
    }
}

/// Four corners, clockwise from top-left. The shape a rotated device or a glare
/// highlight becomes once its transform has been applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad(pub [Point; 4]);

impl Quad {
    pub fn bounds(&self) -> Rect {
        let xs = self.0.map(|p| p.x);
        let ys = self.0.map(|p| p.y);
        let min = |values: [f32; 4]| values.iter().copied().fold(f32::INFINITY, f32::min);
        let max = |values: [f32; 4]| values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        Rect::new(min(xs), min(ys), max(xs) - min(xs), max(ys) - min(ys))
    }

    fn translated(self, dx: f32, dy: f32) -> Self {
        Self(self.0.map(|p| Point { x: p.x + dx, y: p.y + dy }))
    }
}

/// A 2D affine transform, row-major: `[a c e; b d f]`, the same layout
/// `tiny-skia` and SVG use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn translate(dx: f32, dy: f32) -> Self {
        Self { e: dx, f: dy, ..Self::IDENTITY }
    }

    pub fn scale(sx: f32, sy: f32) -> Self {
        Self { a: sx, d: sy, ..Self::IDENTITY }
    }

    /// Clockwise in the sheet's coordinates, where y grows downward.
    pub fn rotate_about(degrees: f32, about: Point) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: about.x - about.x * cos + about.y * sin,
            f: about.y - about.x * sin - about.y * cos,
        }
    }

    /// This transform followed by a translation.
    pub fn then_translate(self, dx: f32, dy: f32) -> Self {
        Self { e: self.e + dx, f: self.f + dy, ..self }
    }

    pub fn apply(self, point: Point) -> Point {
        Point {
            x: self.a * point.x + self.c * point.y + self.e,
            y: self.b * point.x + self.d * point.y + self.f,
        }
    }

    /// The axis-aligned box containing the transformed rectangle. Wider than
    /// the shape itself once rotation is involved, which is what bounds are for.
    pub fn map_rect(self, rect: Rect) -> Rect {
        let corners = [
            Point { x: rect.x, y: rect.y },
            Point { x: rect.right(), y: rect.y },
            Point { x: rect.right(), y: rect.bottom() },
            Point { x: rect.x, y: rect.bottom() },
        ];
        Quad(corners.map(|corner| self.apply(corner))).bounds()
    }

    /// `None` when the transform collapses the plane — a zero scale.
    pub fn inverted(self) -> Option<Self> {
        let determinant = self.a * self.d - self.b * self.c;
        if determinant.abs() < f32::EPSILON {
            return None;
        }
        let (a, b, c, d) = (
            self.d / determinant,
            -self.b / determinant,
            -self.c / determinant,
            self.a / determinant,
        );
        Some(Self { a, b, c, d, e: -(a * self.e + c * self.f), f: -(b * self.e + d * self.f) })
    }
}

// ------------------------------------------------------------------- paint --

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Solid(Rgba),
    LinearGradient { stops: Vec<ColorStop>, from: Point, to: Point },
    RadialGradient { stops: Vec<ColorStop>, center: Point, r: f32 },
    ConicGradient { stops: Vec<ColorStop>, center: Point, from: Degrees },
    Image { asset: AssetId, transform: Affine, adjust: ImageAdjust },
}

/// The §5.4 image sliders. They ride on the paint rather than becoming ops of
/// their own because they are properties of *this* fill, not of the surface
/// under it — an overlay would tint whatever else had already been drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageAdjust {
    pub brightness: f32,
    pub saturation: f32,
}

impl Default for ImageAdjust {
    /// Neutral: the identity for both sliders.
    fn default() -> Self {
        Self { brightness: 1.0, saturation: 1.0 }
    }
}

impl Paint {
    /// Gradient geometry and image placement live in the same space as the path
    /// they fill, so slicing has to move them too. Missing this is how a sliced
    /// panorama would re-start its gradient in every frame.
    fn translated(&self, dx: f32, dy: f32) -> Self {
        let moved = |p: &Point| Point { x: p.x + dx, y: p.y + dy };
        match self {
            Self::Solid(color) => Self::Solid(*color),
            Self::LinearGradient { stops, from, to } => Self::LinearGradient {
                stops: stops.clone(),
                from: moved(from),
                to: moved(to),
            },
            Self::RadialGradient { stops, center, r } => {
                Self::RadialGradient { stops: stops.clone(), center: moved(center), r: *r }
            }
            Self::ConicGradient { stops, center, from } => {
                Self::ConicGradient { stops: stops.clone(), center: moved(center), from: *from }
            }
            Self::Image { asset, transform, adjust } => Self::Image {
                asset: *asset,
                transform: transform.then_translate(dx, dy),
                adjust: *adjust,
            },
        }
    }
}

/// One stop on a ramp, at a 0…1 offset.
///
/// Not the domain's `GradientStop`: that one holds a `ColorRef`, which may still
/// be an unresolved `@token`. The IR carries colour, never a reference to one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorStop {
    pub color: Rgba,
    pub at: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendMode {
    #[default]
    Normal,
    /// Darkens — what a vignette and a contact shadow want.
    Multiply,
    /// Lightens — what a glare highlight wants.
    Screen,
}

// ------------------------------------------------------------------ glyphs --

#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    pub font: FontId,
    pub size_px: f32,
    /// Baseline start, in the space the run was emitted in.
    pub origin: Point,
    pub glyphs: Vec<PositionedGlyph>,
    /// The run's ink extent, computed by layout from the face metrics it
    /// already loaded. Carried rather than recomputed: slicing runs in
    /// `frame_view`, which has no `FontSet`, and re-deriving it in `raster/`
    /// would be a second implementation of the same measurement.
    pub bounds: Rect,
    /// The §13.2 seam — one branch in `raster/`, whatever the emoji spike
    /// concludes.
    pub color: GlyphColor,
    pub stroke: Option<GlyphStroke>,
}

impl GlyphRun {
    fn translated(&self, dx: f32, dy: f32) -> Self {
        Self {
            origin: Point { x: self.origin.x + dx, y: self.origin.y + dy },
            bounds: self.bounds.translated(dx, dy),
            glyphs: self.glyphs.clone(),
            font: self.font,
            size_px: self.size_px,
            color: self.color.clone(),
            stroke: self.stroke,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum GlyphColor {
    /// Outlines filled with one paint — the overwhelmingly common case, and the
    /// only one that can carry a gradient or a clipped image (§6.5).
    Monochrome(Paint),
    /// The face draws its own colour: COLR/CPAL layers.
    Colr,
    /// The face draws its own colour: embedded bitmaps (CBDT/sbix).
    Bitmap,
}

/// Concrete form of the domain's `Stroke` — same fields, resolved colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphStroke {
    pub width: f32,
    pub color: Rgba,
}

// ------------------------------------------------------------------ slicing --

/// One frame's worth of ops, in frame space (§5.1, Flow B).
#[derive(Clone, Debug, PartialEq)]
pub struct FrameDrawList {
    pub size: SizePx,
    pub ops: Vec<DrawOp>,
}

impl DrawList {
    /// The §5.1 slice: the ops that reach frame `index`, moved into that frame's
    /// own space.
    ///
    /// Slicing the op list rather than the pixels is what makes frame-level
    /// parallelism possible — a worker receives a short list and produces one
    /// whole frame, instead of a full-sheet pixmap being cut up single-threaded.
    ///
    /// `standalone` needs no special case here. Shared sheet art is emitted
    /// against the span of frames it actually covers, so it simply does not
    /// reach a frame that opted out.
    pub fn frame_view(&self, index: usize) -> FrameDrawList {
        let rect = self.sheet.frame_rect(index);
        let ops = retain_reaching(&self.ops, rect)
            .iter()
            .map(|op| op.translated(-rect.x, -rect.y))
            .collect();

        FrameDrawList { size: self.sheet.frame, ops }
    }
}

/// Keeps the ops that can put ink inside `rect`, preserving clip nesting.
///
/// A `PushClip`/`PopClip` pair is kept only when something between them
/// survives — an unbalanced clip would leak into the rest of the frame, and a
/// balanced-but-empty one is work for nothing.
fn retain_reaching(ops: &[DrawOp], rect: Rect) -> Vec<DrawOp> {
    let mut kept: Vec<DrawOp> = Vec::new();
    // Index into `kept` of each open clip, so an empty pair can be unwound.
    let mut open_clips: Vec<usize> = Vec::new();
    let mut drawn_since_clip: Vec<bool> = Vec::new();

    for op in ops {
        match op {
            DrawOp::PushClip { .. } => {
                open_clips.push(kept.len());
                drawn_since_clip.push(false);
                kept.push(op.clone());
            }
            DrawOp::PopClip => {
                let Some(opened_at) = open_clips.pop() else {
                    // An unmatched pop is a layout defect, not a slicing one.
                    // Carrying it forward keeps the two failures distinguishable.
                    kept.push(op.clone());
                    continue;
                };
                if drawn_since_clip.pop() == Some(true) {
                    kept.push(op.clone());
                    mark_drawn(&mut drawn_since_clip);
                } else {
                    kept.truncate(opened_at);
                }
            }
            DrawOp::Layer { ops: inner, effect } => {
                let inner = retain_reaching(inner, effect.source_region(rect));
                if !inner.is_empty() {
                    kept.push(DrawOp::Layer { ops: inner, effect: *effect });
                    mark_drawn(&mut drawn_since_clip);
                }
            }
            _ => {
                if op.bounds().is_some_and(|bounds| bounds.intersects(rect)) {
                    kept.push(op.clone());
                    mark_drawn(&mut drawn_since_clip);
                }
            }
        }
    }

    kept
}

fn mark_drawn(drawn_since_clip: &mut [bool]) {
    if let Some(innermost) = drawn_since_clip.last_mut() {
        *innermost = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: SizePx = SizePx { w: 100, h: 200 };

    fn sheet(count: usize) -> SheetGeometry {
        SheetGeometry { frame: FRAME, count }
    }

    fn fill(rect: Rect) -> DrawOp {
        DrawOp::FillPath {
            path: PathData::Rect(rect),
            paint: Paint::Solid(Rgba::OPAQUE_BLACK),
            blend: BlendMode::Normal,
        }
    }

    fn list(count: usize, ops: Vec<DrawOp>) -> DrawList {
        DrawList { sheet: sheet(count), ops }
    }

    #[test]
    fn a_frame_view_drops_ops_that_do_not_reach_the_frame() {
        let list = list(3, vec![fill(Rect::new(0.0, 0.0, 100.0, 200.0))]);

        let view = list.frame_view(2);

        assert!(view.ops.is_empty(), "frame 0's background must not travel to frame 2");
    }

    #[test]
    fn a_frame_view_moves_surviving_ops_into_frame_space() {
        let list = list(3, vec![fill(Rect::new(210.0, 10.0, 40.0, 40.0))]);

        let view = list.frame_view(2);

        assert_eq!(view.ops, vec![fill(Rect::new(10.0, 10.0, 40.0, 40.0))]);
    }

    #[test]
    fn a_sheet_spanning_gradient_keeps_its_geometry_relative_to_the_frame() {
        let paint = Paint::LinearGradient {
            stops: vec![ColorStop { color: Rgba::OPAQUE_BLACK, at: 0.0 }],
            from: Point { x: 0.0, y: 0.0 },
            to: Point { x: 300.0, y: 0.0 },
        };
        let list = list(
            3,
            vec![DrawOp::FillPath {
                path: PathData::Rect(Rect::new(0.0, 0.0, 300.0, 200.0)),
                paint,
                blend: BlendMode::Normal,
            }],
        );

        let view = list.frame_view(1);

        let DrawOp::FillPath { paint: Paint::LinearGradient { from, to, .. }, .. } = &view.ops[0]
        else {
            panic!("expected the gradient fill to survive");
        };
        assert_eq!((from.x, to.x), (-100.0, 200.0), "the ramp must stay continuous across frames");
    }

    #[test]
    fn a_layer_survives_when_only_its_blur_reaches_the_frame() {
        let ops = vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(80.0, 0.0, 10.0, 10.0))],
            effect: LayerEffect::Blur { sigma: 10.0 },
        }];

        let view = list(2, ops).frame_view(1);

        assert_eq!(view.ops.len(), 1, "a shadow's blur crossing the boundary must be drawn");
    }

    #[test]
    fn a_clip_pair_with_nothing_left_inside_it_is_dropped_whole() {
        let ops = vec![
            DrawOp::PushClip { path: PathData::Rect(Rect::new(0.0, 0.0, 100.0, 200.0)), antialias: true },
            fill(Rect::new(0.0, 0.0, 50.0, 50.0)),
            DrawOp::PopClip,
        ];

        let view = list(2, ops).frame_view(1);

        assert!(view.ops.is_empty(), "an empty clip pair is work for nothing");
    }

    #[test]
    fn a_clip_pair_with_surviving_content_keeps_both_ends() {
        let ops = vec![
            DrawOp::PushClip { path: PathData::Rect(Rect::new(100.0, 0.0, 100.0, 200.0)), antialias: true },
            fill(Rect::new(110.0, 10.0, 50.0, 50.0)),
            DrawOp::PopClip,
        ];

        let view = list(2, ops).frame_view(1);

        assert!(
            matches!(view.ops.first(), Some(DrawOp::PushClip { .. }))
                && matches!(view.ops.last(), Some(DrawOp::PopClip)),
            "clip nesting must survive slicing, or the clip leaks into the rest of the frame"
        );
    }

    #[test]
    fn an_outer_clip_survives_when_only_an_inner_group_draws() {
        let ops = vec![
            DrawOp::PushClip { path: PathData::Rect(Rect::new(100.0, 0.0, 100.0, 200.0)), antialias: true },
            DrawOp::PushClip { path: PathData::Rect(Rect::new(110.0, 0.0, 50.0, 200.0)), antialias: true },
            fill(Rect::new(110.0, 10.0, 20.0, 20.0)),
            DrawOp::PopClip,
            DrawOp::PopClip,
        ];

        let view = list(2, ops).frame_view(1);

        assert_eq!(view.ops.len(), 5, "the outer pair must not be unwound by the inner one");
    }

    #[test]
    fn a_span_rect_covers_exactly_the_frames_it_names() {
        let span = sheet(5).span_rect(1, 3);

        assert_eq!(span, Rect::new(100.0, 0.0, 300.0, 200.0));
    }

    #[test]
    fn shared_art_emitted_against_a_span_does_not_reach_a_frame_outside_it() {
        let list = list(3, vec![fill(sheet(3).span_rect(0, 2))]);

        let view = list.frame_view(2);

        assert!(view.ops.is_empty(), "a standalone frame opts out by being outside the span");
    }
}
