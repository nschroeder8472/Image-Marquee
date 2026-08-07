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

/// Stands in for "this could be anywhere" when an effect cannot say where its
/// ink comes from.
///
/// Wide enough to hold any sheet — the largest device class is a few thousand
/// pixels and a sheet is ten of those — and no wider. `f32::MAX` would be the
/// obvious choice and is the wrong one: `tiny-skia` refuses a rectangle that
/// large, so the group whose region this describes ends up with no offscreen at
/// all and silently draws nothing.
const EVERYWHERE: Rect =
    Rect { x: -SHEET_LIMIT_PX, y: -SHEET_LIMIT_PX, w: SHEET_LIMIT_PX * 2.0, h: SHEET_LIMIT_PX * 2.0 };

/// Past any coordinate a sheet can hold, and far short of what `f32` or
/// `tiny-skia` stop accepting.
const SHEET_LIMIT_PX: f32 = 1.0e9;

/// Its opposite: nothing reaches. An empty rectangle intersects nothing, since
/// touching edges do not count as an intersection.
const NOWHERE: Rect = Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };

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
                effect: effect.translated(dx, dy),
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
    /// §5.3's homography: render the group, then map the rectangle it covers
    /// onto this quad. Projective, so it cannot be an `Affine`.
    ///
    /// The quad travels rather than the cells it will be cut into. Subdivision
    /// is `raster/`'s, for the same reason curve flattening is — it is the stage
    /// that knows the render scale, and this one is deliberately blind to it.
    Warp(Quad),
    /// A linear alpha ramp down the y axis: `top_alpha` at `top`, `bottom_alpha`
    /// at `bottom`, held constant beyond either end. What makes a reflection
    /// fade out with distance instead of stopping at an edge.
    ///
    /// Carries its own extent in the parent's space rather than deriving one
    /// from the group's bounds, and that is not incidental: slicing drops ops
    /// from a group, so a ramp measured over whatever survived would move by
    /// however much was cut. The same defect Phase 4 had to fix on `Warp`,
    /// avoided here by naming the position outright and moving it in
    /// [`Self::translated`] like the other two that do.
    Fade { top: f32, bottom: f32, top_alpha: f32, bottom_alpha: f32 },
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
            // Whatever the group paints lands inside the quad, and nowhere else.
            Self::Warp(quad) => quad.bounds(),
            // A ramp only ever removes ink. It cannot carry any outward.
            Self::Fade { .. } => inner,
        }
    }

    /// The effect, seen from a space that has itself been translated.
    ///
    /// `Blur` and `Opacity` do not depend on where the group is, and `Offset` is
    /// a delta rather than a place — those three move with their ops and need no
    /// adjustment. The other three name a *position* in the parent's space: the
    /// point a rotation turns about, the quad a warp targets, and the band a
    /// fade ramps across. Moving the ops without moving those leaves the effect
    /// pointing at where the group used to be, which is what slicing does to
    /// every frame after the first.
    fn translated(self, dx: f32, dy: f32) -> Self {
        match self {
            Self::Transform(affine) => Self::Transform(affine.rebased(dx, dy)),
            Self::Warp(quad) => Self::Warp(quad.translated(dx, dy)),
            Self::Fade { top, bottom, top_alpha, bottom_alpha } => {
                Self::Fade { top: top + dy, bottom: bottom + dy, top_alpha, bottom_alpha }
            }
            Self::Blur { .. } | Self::Opacity(_) | Self::Offset(_) => self,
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
            // A warp answers where its ink lands with the quad, not with a map
            // of the group's own plane — the projection that would invert is not
            // carried here, only its result. So the honest answer is the whole
            // group when the quad is looked at and none of it otherwise, which
            // stays on the conservative side this function requires.
            Self::Warp(quad) => {
                if quad.bounds().intersects(target) { EVERYWHERE } else { NOWHERE }
            }
            // Ink stays where it was drawn; the ramp only decides how much of it
            // survives. Same answer as `Opacity`, for the same reason.
            Self::Fade { .. } => target,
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

    /// The same transform, expressed in a space that has itself moved by
    /// `(dx, dy)` — `translate ∘ self ∘ translate⁻¹`.
    ///
    /// Not `then_translate`, which moves the *result*. Moving the plane a
    /// transform acts on has to move what it acts *about* as well, or a rotation
    /// keeps turning around the point it had before the move.
    pub fn rebased(self, dx: f32, dy: f32) -> Self {
        Self {
            e: self.e + dx - (self.a * dx + self.c * dy),
            f: self.f + dy - (self.b * dx + self.d * dy),
            ..self
        }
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
    /// The face draws its own colour: COLR/CPAL layers, which `raster/emoji`
    /// walks into fills (§13.2).
    ///
    /// Carries the block's declared paint even so. A colour face is not colour
    /// *everywhere* — every glyph it has no COLR entry for is drawn from its
    /// outline, and those are the block's text, so they take the block's
    /// colour. Dropping the paint here made them black on any background,
    /// which is invisible on the dark one §6.1's own example uses.
    Colr(Paint),
    /// The face draws its own colour: embedded bitmaps (CBDT/sbix).
    Bitmap,
    /// The face draws its own colour: SVG-in-OpenType. Its own variant rather
    /// than COLR's, because it needs a different renderer — reporting the two
    /// together hid an SVG face taking the COLR path and drawing nothing.
    Svg,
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
pub(crate) fn retain_reaching(ops: &[DrawOp], rect: Rect) -> Vec<DrawOp> {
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
    fn a_rotated_group_lands_where_it_was_authored_after_slicing() {
        // A 40×40 square rotated a quarter turn about its own centre, in
        // frame 2. Slicing must produce the same picture the sheet showed,
        // moved into frame space — so the rotation must still be about the
        // square's centre once that centre has moved.
        let square = Rect::new(210.0, 10.0, 40.0, 40.0);
        let list = list(
            3,
            vec![DrawOp::Layer {
                ops: vec![fill(square)],
                effect: LayerEffect::Transform(Affine::rotate_about(90.0, square.center())),
            }],
        );

        let view = list.frame_view(2);

        let moved = square.translated(-200.0, 0.0);
        let [DrawOp::Layer { ops, effect: LayerEffect::Transform(sliced) }] = &view.ops[..] else {
            panic!("the rotated group survives its own frame's slice");
        };
        assert_eq!(ops, &vec![fill(moved)], "the contents move into frame space");

        // A quarter turn about the square's own centre takes its top-left
        // corner to where its top-right corner was. Asserting the picture
        // rather than the matrix: two ways of composing the same rotation
        // differ in the last bits, and neither is more correct.
        let turned = sliced.apply(Point { x: moved.x, y: moved.y });
        let top_right = Point { x: moved.right(), y: moved.y };
        assert!(
            (turned.x - top_right.x).abs() < 0.01 && (turned.y - top_right.y).abs() < 0.01,
            "rotation must still be about the centre the square now has: {turned:?}"
        );
    }

    fn quad(rect: Rect) -> Quad {
        Quad([
            Point { x: rect.x, y: rect.y },
            Point { x: rect.right(), y: rect.y },
            Point { x: rect.right(), y: rect.bottom() },
            Point { x: rect.x, y: rect.bottom() },
        ])
    }

    #[test]
    fn a_warped_group_can_only_put_ink_inside_its_quad() {
        let target = Rect::new(300.0, 300.0, 40.0, 40.0);
        let warped = DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 10.0, 10.0))],
            effect: LayerEffect::Warp(quad(target)),
        };

        assert_eq!(warped.bounds(), Some(target), "the quad is where the group ends up");
    }

    #[test]
    fn a_warped_group_carries_its_quad_into_frame_space() {
        let source = Rect::new(210.0, 10.0, 40.0, 40.0);
        let onto = Rect::new(205.0, 5.0, 50.0, 50.0);
        let list = list(
            3,
            vec![DrawOp::Layer {
                ops: vec![fill(source)],
                effect: LayerEffect::Warp(quad(onto)),
            }],
        );

        let view = list.frame_view(2);

        assert_eq!(
            view.ops,
            vec![DrawOp::Layer {
                ops: vec![fill(source.translated(-200.0, 0.0))],
                effect: LayerEffect::Warp(quad(onto.translated(-200.0, 0.0))),
            }]
        );
    }

    #[test]
    fn a_warp_landing_in_another_frame_does_not_survive_this_ones_slice() {
        // The group's own ops sit in frame 0; the quad puts its result in
        // frame 2. Frame 0 must not keep it — what is looked at is where the
        // ink lands, not where the group was authored.
        let list = list(
            3,
            vec![DrawOp::Layer {
                ops: vec![fill(Rect::new(10.0, 10.0, 40.0, 40.0))],
                effect: LayerEffect::Warp(quad(Rect::new(210.0, 10.0, 40.0, 40.0))),
            }],
        );

        assert!(list.frame_view(0).ops.is_empty(), "frame 0 shows nothing of it");
        assert_eq!(list.frame_view(2).ops.len(), 1, "frame 2 is where it lands");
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
