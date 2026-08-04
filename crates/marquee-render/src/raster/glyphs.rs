//! Glyph runs as ink.
//!
//! Shaping decided which glyphs and where (`fonts`), layout decided the run's
//! origin and paint (`layout::text`); this module only traces outlines and
//! fills them. One path per run rather than one per glyph, so a gradient or a
//! clipped image fill (§6.5) spans the run the way it was measured to.

use marquee_scene::{Diagnostic, DiagnosticCode, JsonPointer, Point, Rgba};
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Shader, Stroke, Transform,
};

use crate::fonts::Outliner;
use crate::layout::ir::{GlyphColor, GlyphRun};
use crate::ports::AssetSource;
use crate::raster::Pass;
use crate::raster::paint::{self, to_color};
use crate::raster::emoji;

/// The ink for a mechanism this build cannot draw — embedded bitmaps, SVG.
///
/// A flat outline is visible and plainly wrong rather than invisible and
/// plainly missing. Deliberately not the block's own paint: these glyphs are
/// *not* rendered as the document asks, and inking them like ordinary text
/// would make that indistinguishable from a caption that came out right.
const UNSUPPORTED_COLOUR_INK: Rgba = Rgba::OPAQUE_BLACK;

pub(super) fn draw<S: AssetSource>(
    canvas: &mut Pixmap,
    run: &GlyphRun,
    pass: &mut Pass<'_, S>,
    transform: Transform,
) {
    // A COLR run is not one path taking one fill: each glyph is a graph of
    // layers with its own paints and transforms, so it is painted glyph by
    // glyph and never reaches the tracing below.
    if let GlyphColor::Colr(paint) = &run.color {
        paint_colour_run(canvas, run, paint.clone(), pass, transform);
        return;
    }

    // Reported before anything is traced, on purpose. A bitmap-only colour face
    // has no outlines at all, so tracing it first and returning on the empty
    // path would drop the one diagnostic this branch exists to raise — the
    // emoji would simply not be there, silently.
    let ink = match &run.color {
        GlyphColor::Monochrome(paint) => {
            paint::shader(paint, &mut pass.images, pass.assets, &mut pass.report)
        }
        // Embedded bitmaps and SVG-in-OpenType each need a renderer this build
        // does not have — a decode-and-blit path, and an SVG renderer inside a
        // crate that has to stay byte-reproducible. §13.2 chose COLR alone.
        GlyphColor::Colr(_) | GlyphColor::Bitmap | GlyphColor::Svg => {
            pass.report.push(unsupported(&run.color));
            Some(Shader::SolidColor(to_color(UNSUPPORTED_COLOUR_INK)))
        }
    };

    let (Some(shader), Some(path)) = (ink, trace(run, &pass.outliner)) else {
        return;
    };
    let clip = pass.clips.last();

    let paint = Paint { shader, anti_alias: true, ..Paint::default() };
    canvas.fill_path(&path, &paint, FillRule::Winding, transform, clip);

    if let Some(outline) = run.stroke {
        let paint =
            Paint { shader: Shader::SolidColor(to_color(outline.color)), anti_alias: true, ..Paint::default() };
        let stroke = Stroke {
            width: outline.width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        canvas.stroke_path(&path, &paint, &stroke, transform, clip);
    }
}

fn unsupported(color: &GlyphColor) -> Diagnostic {
    let kind = match color {
        GlyphColor::Bitmap => "embedded bitmap",
        GlyphColor::Svg => "SVG",
        GlyphColor::Colr(_) | GlyphColor::Monochrome(_) => {
            unreachable!("COLR and monochrome runs are drawn, not reported")
        }
    };

    Diagnostic::warning(
        rootless(),
        DiagnosticCode::UnsupportedFeature { feature: format!("{kind} colour glyphs") },
        format!("this build draws {kind} glyphs as flat outlines"),
    )
    .with_hint("§13.2 renders COLR/CPAL — supply a COLRv1 face, or `marquee fonts add noto-emoji`")
}

/// A COLR glyph the walk could not follow exactly — a sweep gradient, a
/// degenerate one, or nesting past the depth cap. Raised once per run.
fn approximate() -> Diagnostic {
    Diagnostic::warning(
        rootless(),
        DiagnosticCode::UnsupportedFeature { feature: "COLR paint".into() },
        "part of a colour glyph was drawn approximately",
    )
    .with_hint("a sweep gradient or deeply nested layers — the glyph is drawn, not skipped")
}

/// The empty pointer: the rasterizer sees a `FrameDrawList`, which holds no
/// document paths. The caller that still knows the document stamps them.
fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

/// §13.2: every glyph of a COLR run, painted from its own paint graph.
///
/// A glyph the face has no COLR entry for falls back to its outline in the
/// block's declared paint — a colour face carrying plain glyphs is ordinary,
/// and dropping them would leave holes in a caption.
fn paint_colour_run<S: AssetSource>(
    canvas: &mut Pixmap,
    run: &GlyphRun,
    paint: crate::layout::ir::Paint,
    pass: &mut Pass<'_, S>,
    transform: Transform,
) {
    let mut approximated = false;
    let mut plain = Vec::new();

    for glyph in &run.glyphs {
        let placed = emoji::Placed {
            font: run.font,
            glyph: *glyph,
            size_px: run.size_px,
            pen: run.origin,
        };
        let painted = emoji::draw(canvas, &pass.outliner, placed, transform, pass.clips.last());
        approximated |= painted.approximated;
        if !painted.drawn {
            plain.push(*glyph);
        }
    }

    if approximated {
        pass.report.push(approximate());
    }
    if !plain.is_empty() {
        fill_outlines(canvas, run, &plain, &paint, pass, transform);
    }
    // §8.3's stroke is a property of the text block, so it belongs on the
    // caption's emoji as much as on its letters — but `stroke_outlines` can
    // only trace what the face has an outline for, and a COLR base glyph
    // usually has none: its contours live in the layer glyphs its graph
    // references. So the plain glyphs of the run take their stroke and the
    // painted ones do not, which is output differing from the document and
    // therefore has to say so.
    if let Some(outline) = run.stroke {
        let painted = run.glyphs.len() - plain.len();
        if painted > 0 {
            pass.report.push(unstrokable_colour_glyphs(painted));
        }
        if !plain.is_empty() {
            stroke_outlines(canvas, run, &plain, outline, pass, transform);
        }
    }
}

/// §8.3's stroke reaching a glyph the face paints for itself.
///
/// Raised once per run rather than once per glyph, and only where a stroke was
/// actually asked for — a caption with emoji and no stroke has nothing to hear.
fn unstrokable_colour_glyphs(count: usize) -> Diagnostic {
    Diagnostic::warning(
        rootless(),
        DiagnosticCode::UnsupportedFeature { feature: "stroke on colour glyphs".into() },
        format!("{count} colour glyph(s) are drawn without the block's stroke"),
    )
    .with_hint("a COLR glyph is a paint graph with no outline of its own to stroke")
}

/// Strokes the named glyphs of a run — the ones that have an outline to stroke.
fn stroke_outlines<S: AssetSource>(
    canvas: &mut Pixmap,
    run: &GlyphRun,
    glyphs: &[crate::fonts::PositionedGlyph],
    outline: crate::layout::ir::GlyphStroke,
    pass: &mut Pass<'_, S>,
    transform: Transform,
) {
    let subset = GlyphRun { glyphs: glyphs.to_vec(), ..run.clone() };
    let Some(path) = trace(&subset, &pass.outliner) else {
        return;
    };
    let paint = Paint {
        shader: Shader::SolidColor(to_color(outline.color)),
        anti_alias: true,
        ..Paint::default()
    };
    let stroke = Stroke {
        width: outline.width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    canvas.stroke_path(&path, &paint, &stroke, transform, pass.clips.last());
}

/// The glyphs of a colour run the face paints no colour for, filled as
/// ordinary text in the block's own paint — a gradient or a clipped image
/// included, since those span the run the way it was measured (§6.5).
fn fill_outlines<S: AssetSource>(
    canvas: &mut Pixmap,
    run: &GlyphRun,
    glyphs: &[crate::fonts::PositionedGlyph],
    paint: &crate::layout::ir::Paint,
    pass: &mut Pass<'_, S>,
    transform: Transform,
) {
    // The subset is traced through the same `GlyphRun` shape the monochrome
    // path uses, so a run's origin, size and font are read from one place.
    let plain = GlyphRun { glyphs: glyphs.to_vec(), ..run.clone() };
    let Some(path) = trace(&plain, &pass.outliner) else {
        return;
    };
    let Some(shader) = paint::shader(paint, &mut pass.images, pass.assets, &mut pass.report) else {
        return;
    };

    let paint = Paint { shader, anti_alias: true, ..Paint::default() };
    canvas.fill_path(&path, &paint, FillRule::Winding, transform, pass.clips.last());
}

/// Every glyph of the run, in the run's own space.
///
/// `None` when the run leaves no ink — a line of spaces, or a bitmap-only face
/// with no outlines to trace.
fn trace(run: &GlyphRun, outliner: &Outliner<'_>) -> Option<Path> {
    let scale = run.size_px / outliner.units_per_em(run.font);
    let mut builder = PathBuilder::new();

    for glyph in &run.glyphs {
        let mut sink = Trace {
            builder: &mut builder,
            scale,
            origin: Point { x: run.origin.x + glyph.at.x, y: run.origin.y + glyph.at.y },
        };
        outliner.outline(run.font, glyph.id, &mut sink);
    }

    builder.finish()
}

/// Places one glyph's outline into a shared builder.
///
/// Font outlines are in font units with y growing upward; the sheet's y grows
/// downward. Scaling and flipping here rather than transforming a finished path
/// keeps every glyph of the run in one path, which is what lets the run take a
/// single fill.
struct Trace<'a> {
    builder: &'a mut PathBuilder,
    scale: f32,
    origin: Point,
}

impl Trace<'_> {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.origin.x + x * self.scale, self.origin.y - y * self.scale)
    }
}

impl ttf_parser::OutlineBuilder for Trace<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x1, y1) = self.at(x1, y1);
        let (x, y) = self.at(x, y);
        self.builder.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x1, y1) = self.at(x1, y1);
        let (x2, y2) = self.at(x2, y2);
        let (x, y) = self.at(x, y);
        self.builder.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}
