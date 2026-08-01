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

/// What a colour run is filled with until §13.2 is settled. Visible and plainly
/// wrong, rather than invisible and plainly missing.
const UNSUPPORTED_COLOUR_INK: Rgba = Rgba::OPAQUE_BLACK;

pub(super) fn draw<S: AssetSource>(
    canvas: &mut Pixmap,
    run: &GlyphRun,
    pass: &mut Pass<'_, S>,
    transform: Transform,
) {
    // Reported before anything is traced, on purpose. A bitmap-only colour face
    // has no outlines at all, so tracing it first and returning on the empty
    // path would drop the one diagnostic this branch exists to raise — the
    // emoji would simply not be there, silently.
    let ink = match &run.color {
        GlyphColor::Monochrome(paint) => {
            paint::shader(paint, &mut pass.images, pass.assets, &mut pass.report)
        }
        // The §13.2 seam. A face that draws its own colour needs either the
        // COLR paint graph or its embedded bitmaps, and neither can be built —
        // let alone tested — until a colour face is provisioned, which is the
        // driver's job.
        GlyphColor::Colr | GlyphColor::Bitmap => {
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
        GlyphColor::Colr => "COLR/CPAL",
        GlyphColor::Bitmap => "embedded bitmap",
        GlyphColor::Monochrome(_) => unreachable!("monochrome runs are drawn, not reported"),
    };

    Diagnostic::warning(
        rootless(),
        DiagnosticCode::UnsupportedFeature { feature: format!("{kind} colour glyphs") },
        format!("this build draws {kind} glyphs as flat outlines"),
    )
    .with_hint("colour emoji rendering is not implemented yet — see spec §13.2")
}

/// The empty pointer: the rasterizer sees a `FrameDrawList`, which holds no
/// document paths. The caller that still knows the document stamps them.
fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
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
