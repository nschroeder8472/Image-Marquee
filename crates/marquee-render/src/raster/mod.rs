//! Infrastructure: the `DrawList` executed into pixels.
//!
//! The one module tree that touches `tiny-skia`, and the only one that ever
//! should — §13.6's wgpu revisit is meant to be a swap here, not a rewrite of
//! the pipeline. It imports `FrameDrawList` and nothing above it: no
//! `ResolvedScene`, no `Scene`, no idea what a caption or a device is. An op is
//! a shape and a paint by the time it arrives.
//!
//! Everything is drawn through one `Transform`, the render scale, so a 0.25×
//! preview (§3.2) is the same code path as an export and cannot drift from it.

mod blur;
mod emoji;
mod glyphs;
mod paint;
mod path;
mod texture;
mod warp;

use marquee_scene::{Diagnostic, DiagnosticCode, JsonPointer, Outcome, Point, Rect, SizePx};
use tiny_skia::{
    BlendMode, FillRule, IntRect, Mask, Paint, Pixmap, PixmapPaint, PremultipliedColorU8, Transform,
};

use crate::assets::AssetCache;
use crate::fonts::{FontSet, Outliner};
use crate::layout::ir::{DrawOp, FrameDrawList, LayerEffect, MeshCell, Quad};
use crate::ports::AssetSource;
use crate::raster::paint::Images;

/// Executes one frame's ops into a pixmap.
///
/// `scale` is the render scale: 1.0 for an export, 0.25 for the preview §3.2
/// budgets. It multiplies geometry, blur radii and stroke widths alike, so a
/// preview is a smaller version of the export rather than a different picture.
///
/// Diagnostics come back without document paths — a `FrameDrawList` holds none.
/// The caller that still knows the document stamps them
/// ([`Outcome::attributed_to`]).
pub fn render<S: AssetSource>(
    frame: &FrameDrawList,
    scale: f32,
    fonts: &FontSet,
    assets: &AssetCache<S>,
) -> Outcome<Pixmap> {
    let Some(size) = scaled(frame.size, scale) else {
        return Outcome::failed(vec![
            Diagnostic::error(
                rootless(),
                DiagnosticCode::DimensionMismatch { expected: frame.size, got: SizePx { w: 0, h: 0 } },
                format!("a {}×{} frame at {scale}× is not a renderable size", frame.size.w, frame.size.h),
            )
            .with_hint("scale must be positive, and the result at least one pixel"),
        ]);
    };

    let Some(mut pixmap) = Pixmap::new(size.w, size.h) else {
        return Outcome::failed(vec![Diagnostic::error(
            rootless(),
            DiagnosticCode::DimensionMismatch { expected: frame.size, got: size },
            format!("a {}×{} frame could not be allocated", size.w, size.h),
        )]);
    };

    let mut pass = Pass {
        outliner: fonts.outliner(),
        images: Images::default(),
        assets,
        scale,
        report: Vec::new(),
        clips: Vec::new(),
        depth: 0,
    };
    pass.execute(&mut pixmap, &frame.ops, Transform::from_scale(scale, scale));

    Outcome::with(pixmap, pass.report)
}

/// The frame's pixel size at a render scale. `None` when that is not a size —
/// a non-positive scale, or one so small the frame rounds away.
fn scaled(size: SizePx, scale: f32) -> Option<SizePx> {
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let round = |value: u32| (value as f32 * scale).round() as u32;
    let (w, h) = (round(size.w), round(size.h));
    (w > 0 && h > 0).then_some(SizePx { w, h })
}

/// The empty pointer: this layer sees no document.
fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

/// One render's mutable surroundings: parsed faces, converted images, the clip
/// stack, and what went wrong.
struct Pass<'a, S: AssetSource> {
    outliner: Outliner<'a>,
    images: Images,
    assets: &'a AssetCache<S>,
    scale: f32,
    report: Vec<Diagnostic>,
    clips: Vec<Mask>,
    depth: usize,
}

impl<S: AssetSource> Pass<'_, S> {
    fn execute(&mut self, target: &mut Pixmap, ops: &[DrawOp], transform: Transform) {
        for op in ops {
            self.draw(target, op, transform);
        }
        // An op list that opened more clips than it closed is a layout defect,
        // but leaving them on the stack would leak into the next group.
        self.clips.clear();
    }

    fn draw(&mut self, target: &mut Pixmap, op: &DrawOp, transform: Transform) {
        match op {
            DrawOp::FillPath { path: shape, paint: ink, blend } => {
                let Some(shape) = path::build(shape) else {
                    return;
                };
                let Some(shader) = paint::shader(ink, &mut self.images, self.assets, &mut self.report)
                else {
                    return;
                };
                let paint = Paint {
                    shader,
                    blend_mode: to_blend(*blend),
                    anti_alias: true,
                    ..Paint::default()
                };
                target.fill_path(&shape, &paint, FillRule::Winding, transform, self.clips.last());
            }
            DrawOp::Mesh { asset, cells, opacity } => {
                self.mesh(target, *asset, cells, *opacity, transform);
            }
            DrawOp::Glyphs(run) => glyphs::draw(target, run, self, transform),
            DrawOp::Noise { region, seed, grain, opacity } => texture::noise(
                target,
                *region,
                texture::Grain { seed: *seed, size: *grain, opacity: *opacity },
                self.scale,
                transform,
                self.clips.last(),
            ),
            DrawOp::Pattern { region, kind, spacing, thickness, color, angle } => texture::pattern(
                target,
                *region,
                texture::Repeat {
                    kind: *kind,
                    spacing: *spacing,
                    thickness: *thickness,
                    color: *color,
                    angle: *angle,
                },
                transform,
                self.clips.last(),
            ),
            DrawOp::Layer { ops, effect } => self.layer(target, ops, *effect, transform),
            DrawOp::PushClip { path: shape, antialias } => self.push_clip(target, shape, *antialias, transform),
            DrawOp::PopClip => {
                self.clips.pop();
            }
        }
    }

    fn push_clip(
        &mut self,
        target: &Pixmap,
        shape: &crate::layout::ir::PathData,
        antialias: bool,
        transform: Transform,
    ) {
        let Some(shape) = path::build(shape) else {
            return;
        };
        // Nested clips intersect: an inner clip can only ever narrow what the
        // outer one already allowed.
        match self.clips.last().cloned() {
            Some(mut narrowed) => {
                narrowed.intersect_path(&shape, FillRule::Winding, antialias, transform);
                self.clips.push(narrowed);
            }
            None => {
                let Some(mut mask) = Mask::new(target.width(), target.height()) else {
                    return;
                };
                mask.fill_path(&shape, FillRule::Winding, antialias, transform);
                self.clips.push(mask);
            }
        }
    }

    /// A group rendered offscreen, then composited under its effect.
    ///
    /// The enclosing clip is applied to the *result*, not to the contents: a
    /// shadow's offset and blur happen before it is clipped, which is what makes
    /// one mechanism serve drop shadows, backdrop blur and §5.3's contact
    /// shadow.
    ///
    /// The offscreen covers the part of the plane that can *reach* the target
    /// under this effect, which is not the target itself — a shadow's caster may
    /// sit outside the frame and be carried in by its own offset or blur. That
    /// is the same question `frame_view` answers when it decides an op survives
    /// slicing, so it is the same function that answers it.
    fn layer(&mut self, target: &mut Pixmap, ops: &[DrawOp], effect: LayerEffect, transform: Transform) {
        if self.depth >= MAX_LAYER_DEPTH {
            self.report.push(too_deep());
            self.execute_nested(target, ops, transform);
            return;
        }

        let Some(area) = group_area(ops, effect, target, transform) else {
            return;
        };
        let Some(mut offscreen) = Pixmap::new(area.width(), area.height()) else {
            // A group too large to hold is drawn without its effect rather than
            // dropped: constraint #13 asks for degraded output, not none.
            self.report.push(too_large(area));
            self.execute_nested(target, ops, transform);
            return;
        };

        // The group is rendered in the offscreen's own coordinates, so every op
        // inside it lands relative to the area's origin.
        let local = transform.post_translate(-(area.left() as f32), -(area.top() as f32));
        self.depth += 1;
        self.execute_nested(&mut offscreen, ops, local);
        self.depth -= 1;

        let (paint, placement) = match effect {
            // A warp resamples the pixmap through its quad rather than placing
            // it, so it finishes here instead of joining the composite below.
            LayerEffect::Warp(quad) => {
                let source = Rect::new(
                    area.left() as f32,
                    area.top() as f32,
                    area.width() as f32,
                    area.height() as f32,
                );
                let onto = in_device(quad, transform);
                warp::draw(target, offscreen.as_ref(), source, onto, self.clips.last());
                return;
            }
            LayerEffect::Blur { sigma } => {
                let whole = IntRect::from_xywh(0, 0, offscreen.width(), offscreen.height())
                    .expect("a pixmap is never empty");
                blur::gaussian(&mut offscreen, sigma * self.scale, whole);
                (PixmapPaint::default(), Transform::identity())
            }
            LayerEffect::Opacity(opacity) => (
                PixmapPaint { opacity: opacity.clamp(0.0, 1.0), ..PixmapPaint::default() },
                Transform::identity(),
            ),
            LayerEffect::Offset(by) => (PixmapPaint::default(), moved(by, transform)),
            // The group's own transform is in frame space, but the pixmap it
            // produced is already in device space — so it is applied between a
            // step out of device space and a step back into it.
            LayerEffect::Transform(affine) => {
                let Some(back) = transform.invert() else {
                    return;
                };
                let placement = transform.pre_concat(paint::to_transform(affine)).pre_concat(back);
                (PixmapPaint::default(), placement)
            }
            // The ramp's ends are frame-space coordinates, so they go through
            // the same transform the group's own ops were drawn under — which
            // is `local`, already offset to the offscreen's origin.
            LayerEffect::Fade { top, bottom, top_alpha, bottom_alpha } => {
                let at = |y: f32| {
                    let mut point = [tiny_skia::Point::from_xy(0.0, y)];
                    local.map_points(&mut point);
                    point[0].y
                };
                fade(&mut offscreen, at(top), at(bottom), top_alpha, bottom_alpha);
                (PixmapPaint::default(), Transform::identity())
            }
        };

        target.draw_pixmap(area.left(), area.top(), offscreen.as_ref(), &paint, placement, self.clips.last());
    }

    /// Runs a group's ops with a clip stack of its own, restoring the caller's.
    fn execute_nested(&mut self, target: &mut Pixmap, ops: &[DrawOp], transform: Transform) {
        let outer = std::mem::take(&mut self.clips);
        self.execute(target, ops, transform);
        self.clips = outer;
    }

    /// §5.3's homography, cell by cell: the asset drawn under each cell's
    /// affine transform, clipped to the quad that cell covers.
    ///
    /// Layout does not emit these until Phase 4 — a Phase 1 pose draws flat and
    /// says so — but executing the IR completely is what keeps that a change to
    /// `layout/` alone.
    fn mesh(
        &mut self,
        target: &mut Pixmap,
        asset: crate::assets::AssetId,
        cells: &[MeshCell],
        opacity: f32,
        transform: Transform,
    ) {
        let outcome = self.assets.pixels(asset);
        self.report.extend(outcome.diagnostics);
        let Some(bitmap) = outcome.output else {
            return;
        };
        let Some(pixmap) = paint::to_pixmap(&bitmap, Default::default()) else {
            return;
        };

        warp::draw_cells(target, pixmap.as_ref(), cells, opacity, transform, self.clips.last());
    }
}

/// A quad stated in frame space, moved into device space by the render scale.
fn in_device(quad: Quad, transform: Transform) -> Quad {
    Quad(quad.0.map(|corner| {
        let mut point = [tiny_skia::Point::from_xy(corner.x, corner.y)];
        transform.map_points(&mut point);
        Point { x: point[0].x, y: point[0].y }
    }))
}

/// The device-space rectangle a group has to be rendered over.
///
/// Three bounds meet here. The group can only be *seen* through the part of the
/// plane its effect carries into the target — `source_region`, the same inverse
/// reach slicing uses. It can only put ink where its own ops are. And a blur is
/// applied inside this pixmap rather than at composite time, so the pixmap also
/// has to hold the spread, or the shadow is cut off at the caster's own edge.
///
/// The result is both the smallest correct answer and, for a shadow beside a
/// device, far smaller than the frame.
///
/// `None` when the group draws nothing that can reach the target.
fn group_area(
    ops: &[DrawOp],
    effect: LayerEffect,
    target: &Pixmap,
    transform: Transform,
) -> Option<IntRect> {
    let ink = ops.iter().filter_map(DrawOp::bounds).reduce(Rect::union)?;

    let visible = tiny_skia::Rect::from_xywh(0.0, 0.0, target.width() as f32, target.height() as f32)?
        .transform(transform.invert()?)?;
    let reachable = path::to_skia_rect(effect.source_region(Rect::new(
        visible.x(),
        visible.y(),
        visible.width(),
        visible.height(),
    )))?;

    // Only a blur grows the group inside its own pixmap; an offset and a
    // transform are applied when it is composited, so they need no margin here.
    let spread = match effect {
        LayerEffect::Blur { sigma } => sigma * blur::REACH,
        _ => 0.0,
    };

    // Two rectangles, and the pixmap has to hold both: everything the group
    // paints that can still be seen, and everywhere the effect can carry it
    // that is actually looked at. Growing the source by the spread instead —
    // the obvious single rectangle — pays for a shadow's whole reach even where
    // it lands outside the frame, which for a full-frame blur is most of it.
    let source = path::to_skia_rect(ink)?.intersect(&reachable)?;
    let output = path::to_skia_rect(ink.inflated(spread)).and_then(|reach| reach.intersect(&visible));

    let area = match output {
        Some(output) => source.join(&output)?,
        None => source,
    };
    area.transform(transform)?.round_out()
}

/// How deep `Layer` nesting is followed before the effects are abandoned.
///
/// Nesting is document-controlled — every stacked §5.4 overlay wraps one more —
/// and each level costs an offscreen pixmap and a composite. A document that
/// asks for hundreds is either a mistake or a hallucination, and constraint #13
/// says to draw it anyway and complain, not to exhaust memory trying.
const MAX_LAYER_DEPTH: usize = 24;

fn too_deep() -> Diagnostic {
    Diagnostic::warning(
        rootless(),
        DiagnosticCode::UnsupportedFeature { feature: "deeply nested layer effects".into() },
        format!("effects nested more than {MAX_LAYER_DEPTH} deep are drawn without them"),
    )
    .with_hint("flatten the stacked overlays, or reduce the number of blurred groups")
}

fn too_large(area: IntRect) -> Diagnostic {
    Diagnostic::warning(
        rootless(),
        DiagnosticCode::UnsupportedFeature { feature: "oversized layer effect".into() },
        format!("a {}×{} effect group is too large to compose; it is drawn flat", area.width(), area.height()),
    )
    .with_hint("reduce the blur radius, or the size of the group it covers")
}

/// A frame-space offset as a device-space translation.
///
/// The vector, not the point: a translation must not pick up the render
/// transform's own origin shift.
/// Multiplies a pixmap's alpha by a vertical linear ramp: `top_alpha` at `top`,
/// `bottom_alpha` at `bottom`, held constant beyond either end.
///
/// Row by row rather than pixel by pixel, because the ramp is a function of y
/// alone. The channels are scaled together — the pixmap is premultiplied, so
/// scaling all four by one factor is what preserves the invariant — and the
/// arithmetic is integer, so the same group fades to the same bytes on every
/// platform (constraint #3).
fn fade(pixmap: &mut Pixmap, top: f32, bottom: f32, top_alpha: f32, bottom_alpha: f32) {
    let (width, height) = (pixmap.width() as usize, pixmap.height() as usize);
    let span = bottom - top;
    let pixels = pixmap.pixels_mut();

    for row in 0..height {
        // The row's centre: a ramp one pixel tall should be sampled where the
        // pixel actually is, not at the edge it starts on.
        let y = row as f32 + 0.5;
        let along = if span.abs() < f32::EPSILON {
            // A zero-height ramp is a hard edge at `top`.
            if y < top { 0.0 } else { 1.0 }
        } else {
            ((y - top) / span).clamp(0.0, 1.0)
        };

        let alpha = (top_alpha + (bottom_alpha - top_alpha) * along).clamp(0.0, 1.0);
        let factor = (alpha * 255.0).round() as u32;
        if factor == 255 {
            continue;
        }

        let scale = |channel: u8| ((channel as u32 * factor + 127) / 255) as u8;
        for pixel in &mut pixels[row * width..row * width + width] {
            *pixel = PremultipliedColorU8::from_rgba(
                scale(pixel.red()),
                scale(pixel.green()),
                scale(pixel.blue()),
                scale(pixel.alpha()),
            )
            .expect("scaling every channel of a premultiplied pixel keeps it premultiplied");
        }
    }
}

fn moved(by: Point, transform: Transform) -> Transform {
    Transform::from_translate(
        transform.sx * by.x + transform.kx * by.y,
        transform.ky * by.x + transform.sy * by.y,
    )
}

fn to_blend(blend: crate::layout::ir::BlendMode) -> BlendMode {
    match blend {
        crate::layout::ir::BlendMode::Normal => BlendMode::SourceOver,
        crate::layout::ir::BlendMode::Multiply => BlendMode::Multiply,
        crate::layout::ir::BlendMode::Screen => BlendMode::Screen,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use marquee_scene::{AssetRef, FontSpec, Rgba};

    use super::*;
    use crate::layout::ir::{
        BlendMode as IrBlend, GlyphColor, GlyphRun, GlyphStroke, Paint as IrPaint, PathData,
    };
    use crate::test_fonts;

    const FRAME: SizePx = SizePx { w: 40, h: 40 };
    const WHITE: Rgba = Rgba { r: 255, g: 255, b: 255, a: 255 };

    /// A host with nothing to hand over. Every test that needs pixels builds
    /// its own source, so this one stands for "no assets involved".
    struct NoAssets;

    impl AssetSource for NoAssets {
        fn bytes(&self, _asset: &AssetRef) -> Outcome<Arc<[u8]>> {
            Outcome::failed(Vec::new())
        }
    }

    struct OneImage(Arc<[u8]>);

    impl AssetSource for OneImage {
        fn bytes(&self, _asset: &AssetRef) -> Outcome<Arc<[u8]>> {
            Outcome::ok(Arc::clone(&self.0))
        }
    }

    fn fill(rect: Rect, color: Rgba) -> DrawOp {
        DrawOp::FillPath {
            path: PathData::Rect(rect),
            paint: IrPaint::Solid(color),
            blend: IrBlend::Normal,
        }
    }

    fn frame(ops: Vec<DrawOp>) -> FrameDrawList {
        FrameDrawList { size: FRAME, ops }
    }

    fn rendered(ops: Vec<DrawOp>) -> Pixmap {
        rendered_at(ops, 1.0)
    }

    fn rendered_at(ops: Vec<DrawOp>, scale: f32) -> Pixmap {
        render(&frame(ops), scale, &FontSet::default(), &AssetCache::new(NoAssets))
            .output
            .expect("the frame allocates")
    }

    fn alpha(pixmap: &Pixmap, x: u32, y: u32) -> u8 {
        pixmap.pixel(x, y).expect("in bounds").alpha()
    }

    fn red(pixmap: &Pixmap, x: u32, y: u32) -> u8 {
        pixmap.pixel(x, y).expect("in bounds").red()
    }

    #[test]
    fn an_empty_frame_renders_transparent_at_its_stated_size() {
        let pixmap = rendered(Vec::new());

        assert_eq!((pixmap.width(), pixmap.height()), (FRAME.w, FRAME.h));
        assert_eq!(alpha(&pixmap, 20, 20), 0, "nothing drawn is nothing shown");
    }

    #[test]
    fn a_fill_puts_ink_inside_its_path_and_not_outside() {
        let pixmap = rendered(vec![fill(Rect::new(0.0, 0.0, 20.0, 20.0), WHITE)]);

        assert_eq!(alpha(&pixmap, 10, 10), 255);
        assert_eq!(alpha(&pixmap, 30, 30), 0);
    }

    #[test]
    fn the_render_scale_multiplies_the_frame_and_everything_in_it() {
        let ops = vec![fill(Rect::new(0.0, 0.0, 20.0, 20.0), WHITE)];

        let preview = rendered_at(ops, 0.5);

        assert_eq!((preview.width(), preview.height()), (20, 20));
        assert_eq!(alpha(&preview, 5, 5), 255, "the fill covers a quarter frame at any scale");
        assert_eq!(alpha(&preview, 15, 15), 0);
    }

    #[test]
    fn a_scale_that_is_not_a_size_is_refused_rather_than_rendered() {
        let outcome =
            render(&frame(Vec::new()), 0.0, &FontSet::default(), &AssetCache::new(NoAssets));

        assert!(outcome.output.is_none() && outcome.has_errors());
    }

    fn faded(top: f32, bottom: f32) -> Vec<DrawOp> {
        vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)],
            effect: LayerEffect::Fade { top, bottom, top_alpha: 1.0, bottom_alpha: 0.0 },
        }]
    }

    #[test]
    fn a_fade_starts_at_its_near_value() {
        let pixmap = rendered(faded(0.0, 40.0));

        // Not exactly 255: rows are sampled at their centres, so the first row
        // sits half a pixel into a forty-pixel ramp. Asserting 255 here would
        // be asserting edge sampling, which puts a one-pixel band at full
        // strength that the ramp does not actually have.
        assert!(alpha(&pixmap, 20, 0) >= 250, "got {}", alpha(&pixmap, 20, 0));
    }

    #[test]
    fn a_fade_reaches_nothing_at_its_far_end() {
        let pixmap = rendered(faded(0.0, 40.0));

        assert_eq!(alpha(&pixmap, 20, 39), 3, "the last row is one step short of gone");
    }

    #[test]
    fn a_fade_falls_off_monotonically() {
        let pixmap = rendered(faded(0.0, 40.0));

        let column: Vec<u8> = (0..40).map(|y| alpha(&pixmap, 20, y)).collect();
        assert!(
            column.windows(2).all(|pair| pair[0] >= pair[1]),
            "a linear ramp never brightens: {column:?}"
        );
    }

    #[test]
    fn a_fade_holds_its_near_value_above_the_ramp() {
        // The ramp starts halfway down, so everything above it is undimmed.
        let pixmap = rendered(faded(20.0, 40.0));

        assert_eq!(alpha(&pixmap, 20, 5), 255);
        assert_eq!(alpha(&pixmap, 20, 15), 255);
        assert!(alpha(&pixmap, 20, 30) < 255, "and the ramp still runs below it");
    }

    #[test]
    fn a_fade_scales_with_the_render_scale() {
        // The ramp is stated in frame coordinates, so at half scale the same
        // fraction of the group must be at the same brightness — otherwise a
        // preview would show a reflection the export does not have.
        let full = rendered_at(faded(0.0, 40.0), 1.0);
        let half = rendered_at(faded(0.0, 40.0), 0.5);

        let at_full = alpha(&full, 20, 20);
        let at_half = alpha(&half, 10, 10);
        assert!(
            at_full.abs_diff(at_half) <= 8,
            "the same point of the ramp: {at_full} at 1x, {at_half} at 0.5x"
        );
    }

    #[test]
    fn a_fade_keeps_the_colours_it_dims() {
        let pixmap = rendered(faded(0.0, 40.0));

        // Premultiplied, so red falls with alpha rather than staying at 255 —
        // what matters is that the two stay in step, or the group tints as it
        // fades.
        let (alpha, red) = (alpha(&pixmap, 20, 20), red(&pixmap, 20, 20));
        assert_eq!(alpha, red, "a white group must fade to white, not to a colour");
    }

    #[test]
    fn a_clip_confines_the_ops_inside_it() {
        let pixmap = rendered(vec![
            DrawOp::PushClip { path: PathData::Rect(Rect::new(0.0, 0.0, 10.0, 40.0)), antialias: false },
            fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE),
            DrawOp::PopClip,
        ]);

        assert_eq!(alpha(&pixmap, 5, 20), 255);
        assert_eq!(alpha(&pixmap, 20, 20), 0, "the clip is what decides the edge");
    }

    #[test]
    fn nested_clips_intersect_rather_than_replace() {
        let pixmap = rendered(vec![
            DrawOp::PushClip { path: PathData::Rect(Rect::new(0.0, 0.0, 20.0, 40.0)), antialias: false },
            DrawOp::PushClip { path: PathData::Rect(Rect::new(0.0, 0.0, 40.0, 20.0)), antialias: false },
            fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE),
            DrawOp::PopClip,
            DrawOp::PopClip,
        ]);

        assert_eq!(alpha(&pixmap, 5, 5), 255, "inside both");
        assert_eq!(alpha(&pixmap, 30, 5), 0, "outside the first");
        assert_eq!(alpha(&pixmap, 5, 30), 0, "outside the second");
    }

    #[test]
    fn a_pop_restores_what_the_enclosing_clip_allowed() {
        let pixmap = rendered(vec![
            DrawOp::PushClip { path: PathData::Rect(Rect::new(0.0, 0.0, 10.0, 10.0)), antialias: false },
            DrawOp::PopClip,
            fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE),
        ]);

        assert_eq!(alpha(&pixmap, 30, 30), 255, "a closed clip must not outlive itself");
    }

    #[test]
    fn multiply_darkens_what_is_already_there() {
        let grey = Rgba { r: 128, g: 128, b: 128, a: 255 };
        let pixmap = rendered(vec![
            fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE),
            DrawOp::FillPath {
                path: PathData::Rect(Rect::new(0.0, 0.0, 40.0, 40.0)),
                paint: IrPaint::Solid(grey),
                blend: IrBlend::Multiply,
            },
        ]);

        assert_eq!(red(&pixmap, 20, 20), 128, "white multiplied by grey is grey");
    }

    #[test]
    fn a_layer_opacity_fades_the_whole_group_once() {
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)],
            effect: LayerEffect::Opacity(0.5),
        }]);

        assert_eq!(alpha(&pixmap, 20, 20), 128);
    }

    #[test]
    fn a_layer_offset_moves_the_group_it_holds() {
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 10.0, 10.0), WHITE)],
            effect: LayerEffect::Offset(Point { x: 20.0, y: 20.0 }),
        }]);

        assert_eq!(alpha(&pixmap, 25, 25), 255, "the group moved");
        assert_eq!(alpha(&pixmap, 5, 5), 0, "and did not stay");
    }

    #[test]
    fn a_layer_offset_scales_with_the_render_scale() {
        let ops = vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 4.0, 4.0), WHITE)],
            effect: LayerEffect::Offset(Point { x: 20.0, y: 20.0 }),
        }];

        let preview = rendered_at(ops, 0.5);

        assert_eq!(alpha(&preview, 11, 11), 255, "a shadow must not drift in preview");
    }

    fn quad(corners: [(f32, f32); 4]) -> crate::layout::ir::Quad {
        crate::layout::ir::Quad(corners.map(|(x, y)| Point { x, y }))
    }

    #[test]
    fn a_group_whose_source_is_unbounded_still_gets_an_offscreen() {
        // `EVERYWHERE` is what an effect answers when it cannot say which part
        // of its group reaches the target. It has to survive the trip into
        // `tiny-skia`, or the group it describes is dropped without a word.
        let target = Pixmap::new(40, 40).expect("a target");
        let ops = vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)];
        let effect = LayerEffect::Warp(quad([(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)]));

        let area = group_area(&ops, effect, &target, Transform::identity());

        assert_eq!(area.map(|area| (area.width(), area.height())), Some((40, 40)));
    }

    #[test]
    fn a_warped_group_lands_inside_the_quad_and_nowhere_else() {
        // The group paints across the whole frame; the quad confines it to the
        // top-left corner. Where the ink ends up is the quad's business.
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)],
            effect: LayerEffect::Warp(quad([(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)])),
        }]);

        assert_eq!(alpha(&pixmap, 10, 10), 255, "inside the quad");
        assert_eq!(alpha(&pixmap, 30, 30), 0, "outside it");
    }

    #[test]
    fn a_warped_group_fills_its_quad_without_seams_between_cells() {
        // One flat colour through the subdivision. Every interior pixel must
        // come out at full alpha: a gap between two antialiased cell edges
        // would show as a lighter line, and a whole device drawn this way would
        // be crossed by them.
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)],
            effect: LayerEffect::Warp(quad([(2.0, 2.0), (38.0, 6.0), (38.0, 34.0), (2.0, 38.0)])),
        }]);

        let faded = uneven(&pixmap, 255);

        assert!(
            faded.is_empty(),
            "{} interior pixels are not solid; first few: {:?}",
            faded.len(),
            &faded[..faded.len().min(5)]
        );
    }

    #[test]
    fn a_translucent_warped_group_is_composited_once_not_twice() {
        // Cells overlap so that no background shows between them. Laid straight
        // onto the target, those bands would be painted twice — a half-opaque
        // group arriving at three-quarters along every join, which is the seam
        // again in the other direction.
        let half = Rgba { r: 255, g: 255, b: 255, a: 128 };
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), half)],
            effect: LayerEffect::Warp(quad([(2.0, 2.0), (38.0, 6.0), (38.0, 34.0), (2.0, 38.0)])),
        }]);

        let doubled = uneven(&pixmap, 128);

        assert!(
            doubled.is_empty(),
            "{} interior pixels differ from the group's own alpha; first few: {:?}",
            doubled.len(),
            &doubled[..doubled.len().min(5)]
        );
    }

    #[test]
    fn a_warped_group_is_confined_by_the_clip_around_it() {
        // The device's screenshot is drawn inside a clip, so a warped group has
        // to honour one that is already in force.
        let pixmap = rendered(vec![
            DrawOp::PushClip { path: PathData::Rect(Rect::new(0.0, 0.0, 20.0, 40.0)), antialias: true },
            DrawOp::Layer {
                ops: vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)],
                effect: LayerEffect::Warp(quad([(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)])),
            },
            DrawOp::PopClip,
        ]);

        assert_eq!(alpha(&pixmap, 10, 20), 255, "inside the clip");
        assert_eq!(alpha(&pixmap, 30, 20), 0, "the clip still holds across a warp");
    }

    /// Interior pixels of the seam fixtures whose alpha is not `expected`.
    ///
    /// The sample window sits well inside the quads those tests use, so every
    /// pixel in it is covered by the group and none is on its antialiased edge.
    fn uneven(pixmap: &Pixmap, expected: u8) -> Vec<(u32, u32)> {
        (10..30)
            .flat_map(|y| (10..30).map(move |x| (x, y)))
            .filter(|&(x, y)| alpha(pixmap, x, y).abs_diff(expected) > 1)
            .collect()
    }

    #[test]
    fn a_warped_group_is_resampled_projectively_not_stretched_evenly() {
        // A trapezoid: the right edge is half the height of the left. A band
        // painted down the middle of the group must arrive narrower on the
        // short side than on the tall one — that difference *is* perspective.
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 16.0, 40.0, 8.0), WHITE)],
            effect: LayerEffect::Warp(quad([(0.0, 0.0), (39.0, 10.0), (39.0, 30.0), (0.0, 40.0)])),
        }]);

        let band_height = |x: u32| (0..40).filter(|&y| alpha(&pixmap, x, y) > 128).count();

        assert!(
            band_height(1) > band_height(37),
            "the far edge must compress: {} vs {}",
            band_height(1),
            band_height(37)
        );
    }

    #[test]
    fn a_warp_that_lands_outside_the_frame_draws_nothing() {
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)],
            effect: LayerEffect::Warp(quad([
                (100.0, 100.0),
                (140.0, 100.0),
                (140.0, 140.0),
                (100.0, 140.0),
            ])),
        }]);

        assert_eq!(alpha(&pixmap, 20, 20), 0, "an offscreen quad costs no ink");
    }

    #[test]
    fn a_warp_follows_the_render_scale() {
        let ops = vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)],
            effect: LayerEffect::Warp(quad([(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)])),
        }];

        let preview = rendered_at(ops, 0.5);

        assert_eq!(alpha(&preview, 4, 4), 255, "the quad halves with everything else");
        assert_eq!(alpha(&preview, 15, 15), 0, "and does not keep its full-size reach");
    }

    #[test]
    fn a_layer_blur_spreads_the_group_beyond_its_own_bounds() {
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(15.0, 15.0, 10.0, 10.0), WHITE)],
            effect: LayerEffect::Blur { sigma: 3.0 },
        }]);

        assert!(alpha(&pixmap, 12, 20) > 0, "ink outside the shape is what a shadow is");
        assert!(alpha(&pixmap, 20, 20) > alpha(&pixmap, 12, 20), "and it falls off");
    }

    #[test]
    fn an_unclosed_clip_does_not_leak_out_of_the_frame_it_was_opened_in() {
        let leaked = rendered(vec![
            DrawOp::PushClip { path: PathData::Rect(Rect::new(0.0, 0.0, 5.0, 5.0)), antialias: false },
            fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE),
        ]);
        let clean = rendered(vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)]);

        assert_eq!(alpha(&leaked, 2, 2), 255);
        assert_eq!(alpha(&clean, 30, 30), 255, "a later frame must start with no clip");
    }

    #[test]
    fn a_glyph_run_puts_ink_on_the_page() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(test_fonts::sans(), 0).output.expect("the bundled face loads");
        let shaped = fonts.shape(&crate::fonts::TextRun {
            text: "H".into(),
            font,
            size_px: 32.0,
            letter_spacing: 0.0,
        });
        let run = GlyphRun {
            font,
            size_px: 32.0,
            origin: Point { x: 4.0, y: 32.0 },
            bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
            glyphs: shaped.glyphs,
            color: GlyphColor::Monochrome(IrPaint::Solid(WHITE)),
            stroke: None,
        };

        let pixmap = render(
            &frame(vec![DrawOp::Glyphs(run)]),
            1.0,
            &fonts,
            &AssetCache::new(NoAssets),
        )
        .output
        .expect("renders");

        assert!(pixmap.pixels().iter().any(|pixel| pixel.alpha() > 0), "the glyph drew nothing");
    }

    /// §13.2 chose COLR, so SVG-in-OpenType is the mechanism still waiting on a
    /// renderer. The contract for it is unchanged: report rather than silently
    /// differ from the document.
    ///
    /// This test used to name `Colr`, which now draws — and that is the point of
    /// having split the two. Reported together, this assertion would have gone
    /// on passing for a mechanism nobody had implemented.
    #[test]
    fn a_colour_glyph_run_this_build_cannot_draw_is_reported_as_unsupported() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(test_fonts::sans(), 0).output.expect("loads");
        let run = GlyphRun {
            font,
            size_px: 32.0,
            origin: Point { x: 4.0, y: 32.0 },
            bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
            glyphs: fonts
                .shape(&crate::fonts::TextRun {
                    text: "A".into(),
                    font,
                    size_px: 32.0,
                    letter_spacing: 0.0,
                })
                .glyphs,
            color: GlyphColor::Svg,
            stroke: None,
        };

        let outcome =
            render(&frame(vec![DrawOp::Glyphs(run)]), 1.0, &fonts, &AssetCache::new(NoAssets));

        assert!(outcome.diagnostics.iter().any(|diagnostic| matches!(
            &diagnostic.code,
            DiagnosticCode::UnsupportedFeature { feature } if feature.contains("colour glyphs")
        )));
        assert!(outcome.output.is_some(), "constraint #13: it still renders");
    }

    /// §6.1's own example caption, and the criterion capability 2 is written
    /// against: the lock arrives in colour, not as an outline and not as a box.
    #[test]
    fn an_emoji_from_the_bundled_face_renders_in_colour() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(crate::bundled::NOTO_COLOR_EMOJI.into(), 0).output.expect("loads");
        let shaped = fonts.shape(&crate::fonts::TextRun {
            text: "🔒".into(),
            font,
            size_px: 32.0,
            letter_spacing: 0.0,
        });
        let run = GlyphRun {
            font,
            size_px: 32.0,
            origin: Point { x: 4.0, y: 34.0 },
            bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
            glyphs: shaped.glyphs,
            color: GlyphColor::Colr(IrPaint::Solid(WHITE)),
            stroke: None,
        };

        let outcome =
            render(&frame(vec![DrawOp::Glyphs(run)]), 1.0, &fonts, &AssetCache::new(NoAssets));
        let pixmap = outcome.output.expect("renders");

        // Colour means channels that disagree. A monochrome fallback — the flat
        // black this used to draw — is grey everywhere, so this is the one
        // assertion that separates drawn-in-colour from drawn-at-all.
        let coloured = pixmap
            .pixels()
            .iter()
            .filter(|pixel| pixel.alpha() > 0)
            .any(|pixel| pixel.red() != pixel.green() || pixel.green() != pixel.blue());

        assert!(coloured, "every pixel is grey — the glyph was drawn as an outline, not painted");
    }

    /// Regression: 🔥's flame is a gradient wrapped in a `PaintTransform`, and
    /// that transform belongs to the *paint*, not to the outline `PaintGlyph`
    /// supplied above it. Applying it to the geometry as well mirrored the
    /// outline about x=0 and drew the glyph off the canvas — no ink, no
    /// diagnostic, and every other emoji in the face still fine.
    #[test]
    fn a_colour_glyph_whose_paint_sits_under_a_transform_still_lands_on_the_glyph() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(crate::bundled::NOTO_COLOR_EMOJI.into(), 0).output.expect("loads");
        let run = GlyphRun {
            font,
            size_px: 32.0,
            origin: Point { x: 4.0, y: 34.0 },
            bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
            glyphs: fonts
                .shape(&crate::fonts::TextRun {
                    text: "🔥".into(),
                    font,
                    size_px: 32.0,
                    letter_spacing: 0.0,
                })
                .glyphs,
            color: GlyphColor::Colr(IrPaint::Solid(WHITE)),
            stroke: None,
        };

        let outcome =
            render(&frame(vec![DrawOp::Glyphs(run)]), 1.0, &fonts, &AssetCache::new(NoAssets));
        let pixmap = outcome.output.expect("renders");

        // Against the same glyph drawn without its graph's transforms: the bug
        // did not shrink the flame, it moved it off the canvas, so the honest
        // comparison is with a glyph of the same face that never had the
        // problem rather than with a number picked to pass.
        let reference = {
            let plain = GlyphRun {
                font,
                size_px: 32.0,
                origin: Point { x: 4.0, y: 34.0 },
                bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
                glyphs: fonts
                    .shape(&crate::fonts::TextRun {
                        text: "⭐".into(),
                        font,
                        size_px: 32.0,
                        letter_spacing: 0.0,
                    })
                    .glyphs,
                color: GlyphColor::Colr(IrPaint::Solid(WHITE)),
                stroke: None,
            };
            render(&frame(vec![DrawOp::Glyphs(plain)]), 1.0, &fonts, &AssetCache::new(NoAssets))
                .output
                .expect("renders")
                .pixels()
                .iter()
                .filter(|pixel| pixel.alpha() > 0)
                .count()
        };

        let inked = pixmap.pixels().iter().filter(|pixel| pixel.alpha() > 0).count();
        assert!(
            inked > reference / 2,
            "the flame drew {inked} pixels against a comparable glyph's {reference} — it is off the canvas again"
        );
    }

    /// A colour face is not colour everywhere: every glyph it has no COLR
    /// entry for is drawn from its outline, and those glyphs are the block's
    /// text. Inking them black regardless of `caption.color` put white-on-dark
    /// text — §6.1's own combination — one step from invisible, and constraint
    /// #8 says a declared property has to be effective.
    ///
    /// Driven with a Latin face marked as a colour run, which is the shape of
    /// a COLRv1 *text* face: every glyph reaches the fallback.
    #[test]
    fn the_plain_glyphs_of_a_colour_run_take_the_blocks_own_paint() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(test_fonts::sans(), 0).output.expect("loads");
        let run = GlyphRun {
            font,
            size_px: 32.0,
            origin: Point { x: 4.0, y: 32.0 },
            bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
            glyphs: fonts
                .shape(&crate::fonts::TextRun {
                    text: "H".into(),
                    font,
                    size_px: 32.0,
                    letter_spacing: 0.0,
                })
                .glyphs,
            color: GlyphColor::Colr(IrPaint::Solid(WHITE)),
            stroke: None,
        };

        let outcome =
            render(&frame(vec![DrawOp::Glyphs(run)]), 1.0, &fonts, &AssetCache::new(NoAssets));
        let pixmap = outcome.output.expect("renders");

        let inked: Vec<_> = pixmap.pixels().iter().filter(|pixel| pixel.alpha() > 0).collect();
        assert!(!inked.is_empty(), "the glyph is drawn from its outline");
        assert!(
            inked.iter().any(|pixel| pixel.red() > 200 && pixel.blue() > 200),
            "the block declared white and the fallback used to ink black"
        );
    }

    /// §8.3's stroke is a property of the block, so it reaches the emoji too —
    /// and cannot be honoured there, because a COLR base glyph has no outline
    /// of its own to stroke. Output differing from the document has to say so
    /// rather than look like a stroke the author forgot to ask for.
    #[test]
    fn a_stroke_over_a_colour_glyph_reports_what_it_could_not_reach() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(crate::bundled::NOTO_COLOR_EMOJI.into(), 0).output.expect("loads");
        let run = GlyphRun {
            font,
            size_px: 32.0,
            origin: Point { x: 4.0, y: 34.0 },
            bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
            glyphs: fonts
                .shape(&crate::fonts::TextRun {
                    text: "\u{1F512}".into(),
                    font,
                    size_px: 32.0,
                    letter_spacing: 0.0,
                })
                .glyphs,
            color: GlyphColor::Colr(IrPaint::Solid(WHITE)),
            stroke: Some(GlyphStroke { width: 2.0, color: WHITE }),
        };

        let outcome =
            render(&frame(vec![DrawOp::Glyphs(run)]), 1.0, &fonts, &AssetCache::new(NoAssets));

        assert!(
            outcome.diagnostics.iter().any(|diagnostic| matches!(
                &diagnostic.code,
                DiagnosticCode::UnsupportedFeature { feature } if feature.contains("stroke")
            )),
            "the stroke silently did nothing: {:?}",
            outcome.diagnostics
        );
    }

    #[test]
    fn a_colour_face_needs_no_diagnostic_to_draw_its_emoji() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(crate::bundled::NOTO_COLOR_EMOJI.into(), 0).output.expect("loads");
        let run = GlyphRun {
            font,
            size_px: 32.0,
            origin: Point { x: 4.0, y: 34.0 },
            bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
            glyphs: fonts
                .shape(&crate::fonts::TextRun {
                    text: "🔒".into(),
                    font,
                    size_px: 32.0,
                    letter_spacing: 0.0,
                })
                .glyphs,
            color: GlyphColor::Colr(IrPaint::Solid(WHITE)),
            stroke: None,
        };

        let outcome =
            render(&frame(vec![DrawOp::Glyphs(run)]), 1.0, &fonts, &AssetCache::new(NoAssets));

        assert!(
            !outcome.diagnostics.iter().any(|diagnostic| matches!(
                &diagnostic.code,
                DiagnosticCode::UnsupportedFeature { .. }
            )),
            "nothing about this glyph is unimplemented: {:?}",
            outcome.diagnostics
        );
    }

    /// The case that made the branch above look tested when it was not: a
    /// bitmap-only colour face has no outlines at all, so tracing first and
    /// returning on the empty path dropped the diagnostic entirely — the emoji
    /// was simply absent, silently. A space stands in for a glyph with no
    /// outline, which is what such a face gives for every glyph.
    #[test]
    fn a_colour_run_with_no_outlines_to_draw_still_reports() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(test_fonts::sans(), 0).output.expect("loads");
        let run = GlyphRun {
            font,
            size_px: 32.0,
            origin: Point { x: 4.0, y: 32.0 },
            bounds: Rect::new(4.0, 4.0, 32.0, 32.0),
            glyphs: fonts
                .shape(&crate::fonts::TextRun {
                    text: " ".into(),
                    font,
                    size_px: 32.0,
                    letter_spacing: 0.0,
                })
                .glyphs,
            color: GlyphColor::Bitmap,
            stroke: None,
        };

        let outcome =
            render(&frame(vec![DrawOp::Glyphs(run)]), 1.0, &fonts, &AssetCache::new(NoAssets));

        assert!(
            outcome.diagnostics.iter().any(|diagnostic| matches!(
                &diagnostic.code,
                DiagnosticCode::UnsupportedFeature { feature } if feature.contains("colour glyphs")
            )),
            "a face that draws only bitmaps must not fail silently"
        );
    }

    #[test]
    fn a_glyph_stroke_widens_the_ink_the_run_lays_down() {
        let mut fonts = FontSet::default();
        let font = fonts.add_face(test_fonts::sans(), 0).output.expect("loads");
        let glyphs = fonts
            .shape(&crate::fonts::TextRun {
                text: "H".into(),
                font,
                size_px: 24.0,
                letter_spacing: 0.0,
            })
            .glyphs;
        let run = |stroke| {
            DrawOp::Glyphs(GlyphRun {
                font,
                size_px: 24.0,
                origin: Point { x: 8.0, y: 30.0 },
                bounds: Rect::new(8.0, 8.0, 24.0, 24.0),
                glyphs: glyphs.clone(),
                color: GlyphColor::Monochrome(IrPaint::Solid(WHITE)),
                stroke,
            })
        };
        let inked = |ops| {
            render(&frame(ops), 1.0, &fonts, &AssetCache::new(NoAssets))
                .output
                .expect("renders")
                .pixels()
                .iter()
                .filter(|pixel| pixel.alpha() > 0)
                .count()
        };

        let plain = inked(vec![run(None)]);
        let stroked = inked(vec![run(Some(GlyphStroke { width: 3.0, color: WHITE }))]);

        assert!(stroked > plain, "a stroke must put down more ink than the fill alone");
    }

    #[test]
    fn a_font_that_covers_nothing_still_produces_a_frame() {
        let fonts = FontSet::default();
        let spec = FontSpec { family: marquee_scene::FamilyName::new("Nothing").unwrap(), weight: 400, italic: false };

        assert!(fonts.face_for(&spec).is_none(), "the fixture has no faces");
        assert!(render(&frame(Vec::new()), 1.0, &fonts, &AssetCache::new(NoAssets)).output.is_some());
    }

    /// The reason a group is rendered over its *source* region rather than over
    /// the target: `frame_view` keeps an op whose effect carries it into the
    /// frame, and the rasterizer used to clip the caster away before the offset
    /// could move it in.
    #[test]
    fn a_layer_whose_content_starts_outside_the_frame_is_carried_in_by_its_offset() {
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(-20.0, 10.0, 10.0, 10.0), WHITE)],
            effect: LayerEffect::Offset(Point { x: 25.0, y: 0.0 }),
        }]);

        assert_eq!(alpha(&pixmap, 8, 15), 255, "the caster sat left of the frame and moved in");
    }

    #[test]
    fn a_blurred_element_outside_the_frame_still_bleeds_into_it() {
        let pixmap = rendered(vec![DrawOp::Layer {
            ops: vec![fill(Rect::new(-14.0, 10.0, 12.0, 20.0), WHITE)],
            effect: LayerEffect::Blur { sigma: 4.0 },
        }]);

        assert!(alpha(&pixmap, 1, 20) > 0, "a blur reaches across the frame's edge");
    }

    #[test]
    fn effects_nested_past_the_depth_limit_are_drawn_flat_and_reported() {
        let mut ops = vec![fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE)];
        for _ in 0..MAX_LAYER_DEPTH + 4 {
            ops = vec![DrawOp::Layer { ops, effect: LayerEffect::Opacity(0.9) }];
        }

        let outcome = render(&frame(ops), 1.0, &FontSet::default(), &AssetCache::new(NoAssets));

        assert!(outcome.output.is_some(), "constraint #13: it still renders");
        assert!(outcome.diagnostics.iter().any(|diagnostic| matches!(
            &diagnostic.code,
            DiagnosticCode::UnsupportedFeature { feature } if feature.contains("nested")
        )));
    }

    #[test]
    fn a_noise_overlay_reaches_the_frame_through_the_op_walk() {
        let ops = vec![
            fill(Rect::new(0.0, 0.0, 40.0, 40.0), Rgba { r: 128, g: 128, b: 128, a: 255 }),
            DrawOp::Noise {
                region: Rect::new(0.0, 0.0, 40.0, 40.0),
                seed: marquee_scene::Seed(9),
                grain: 1.0,
                opacity: 0.6,
            },
        ];

        let pixmap = rendered(ops);

        assert!(
            (0..40).any(|x| red(&pixmap, x, 20) != 128),
            "grain that changes nothing has not been drawn"
        );
    }

    #[test]
    fn a_pattern_reaches_the_frame_through_the_op_walk() {
        let ops = vec![
            fill(Rect::new(0.0, 0.0, 40.0, 40.0), WHITE),
            DrawOp::Pattern {
                region: Rect::new(0.0, 0.0, 40.0, 40.0),
                kind: marquee_scene::PatternKind::Grid,
                spacing: 8.0,
                thickness: 2.0,
                color: Rgba::OPAQUE_BLACK,
                angle: marquee_scene::Degrees(0.0),
            },
        ];

        let pixmap = rendered(ops);

        assert!(pixmap.pixels().iter().any(|pixel| pixel.red() < 255), "the grid drew nothing");
    }

    #[test]
    fn a_mesh_cell_draws_the_asset_inside_the_quad_it_covers() {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 255, 255, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("the fixture encodes");
        let assets = AssetCache::new(OneImage(Arc::from(bytes)));
        let meta = assets
            .meta(&AssetRef::new("shot.png").expect("a valid reference"))
            .output
            .expect("the fixture decodes");

        let cell = MeshCell {
            src: Rect::new(0.0, 0.0, 8.0, 8.0),
            transform: crate::layout::ir::Affine::scale(2.0, 2.0),
            clip: crate::layout::ir::Quad([
                Point { x: 0.0, y: 0.0 },
                Point { x: 16.0, y: 0.0 },
                Point { x: 16.0, y: 16.0 },
                Point { x: 0.0, y: 16.0 },
            ]),
        };
        let ops = vec![DrawOp::Mesh { asset: meta.id, cells: vec![cell], opacity: 1.0 }];

        let pixmap = render(&frame(ops), 1.0, &FontSet::default(), &assets)
            .output
            .expect("renders");

        assert_eq!(alpha(&pixmap, 8, 8), 255, "inside the cell's quad");
        assert_eq!(alpha(&pixmap, 30, 30), 0, "outside it");
    }
}

