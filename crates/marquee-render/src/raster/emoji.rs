//! §13.2's colour glyphs: a COLR/CPAL paint graph drawn into `tiny-skia`.
//!
//! A monochrome run is one path taking one fill. A colour glyph is not a shape
//! at all — it is a small tree of layers, each with its own outline, paint,
//! transform and clip — so these are painted one glyph at a time rather than
//! traced into the run's shared path.
//!
//! Everything the graph asks for already exists in this module tree: outlines
//! become paths, palette entries and gradients become shaders, layers become
//! offscreen pixmaps composited back. That is why the whole of §13.2 is one
//! file rather than a second renderer — and why its output is as reproducible
//! as every other primitive, with no system font and no platform rasterizer
//! anywhere near it (constraints #3 and #4).
//!
//! Outlines are traced in **font units, y upward** — the space COLR's own
//! transforms are written in. The scale, the flip and the glyph's position all
//! ride in one placement transform applied at fill time, so a nested transform
//! composes with the graph rather than with pixels.

use marquee_scene::{Point, Rgba};
use tiny_skia::{
    FillRule, GradientStop, IntRect, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, RadialGradient, Shader, SpreadMode, Transform,
};
use ttf_parser::colr::{ClipBox, CompositeMode, GradientExtend, Painter};
use ttf_parser::{GlyphId, OutlineBuilder, RgbaColor};

use crate::fonts::{FontId, Outliner, PositionedGlyph};
use crate::raster::paint::to_color;

/// How deep a paint graph is followed before its layers are abandoned.
///
/// A font is untrusted input like any other document (constraint #13), and a
/// malformed graph can nest without bound. Each level costs an offscreen the
/// size of one glyph.
const MAX_LAYER_DEPTH: usize = 8;

/// How far past its own bounding box a glyph's layers may reach, as a fraction
/// of the glyph's size. Gradients and strokes spill a little; this is what the
/// layer pixmaps have to hold.
const LAYER_MARGIN: f32 = 0.25;

/// Which CPAL palette a face's colours are read from.
///
/// A face may ship several — a light and a dark set, typically. §7 gives a
/// document no way to choose, so this takes the first, which is the one a face
/// is designed to look right in.
const PALETTE: u16 = 0;

/// The colour a face defers to when it wants the surrounding text's.
///
/// Nothing in the schema paints a colour glyph, so black is the honest answer:
/// a face asking for the text colour is asking for something the document never
/// stated about it.
const FOREGROUND: RgbaColor = RgbaColor { red: 0, green: 0, blue: 0, alpha: 255 };

/// What painting one glyph produced.
pub(super) struct Painted {
    /// The face had a COLR entry for it. `false` sends the caller back to the
    /// monochrome outline, which is what a face mixing colour and plain glyphs
    /// needs.
    pub drawn: bool,
    /// Something in the graph was approximated — a composite mode `tiny-skia`
    /// has no equivalent for, a sweep gradient, or nesting past the depth cap.
    /// The caller reports once per run rather than once per glyph.
    pub approximated: bool,
}

/// One glyph of a run, and everything about where it sits.
#[derive(Clone, Copy)]
pub(super) struct Placed {
    pub font: FontId,
    pub glyph: PositionedGlyph,
    pub size_px: f32,
    /// The run's origin. The glyph's own offset is added to it.
    pub pen: Point,
}

/// Paints one colour glyph in the sheet's coordinates.
pub(super) fn draw(
    canvas: &mut Pixmap,
    outliner: &Outliner<'_>,
    placed: Placed,
    transform: Transform,
    clip: Option<&Mask>,
) -> Painted {
    let Placed { font, glyph, size_px, pen } = placed;
    let face = outliner.parsed(font);
    let scale = size_px / outliner.units_per_em(font);
    let at = Point { x: pen.x + glyph.at.x, y: pen.y + glyph.at.y };

    // Font units, y upward, into sheet coordinates — then whatever scale the
    // render is running at.
    let placement =
        transform.pre_concat(Transform::from_row(scale, 0.0, 0.0, -scale, at.x, at.y));

    let Some(bounds) = glyph_bounds(face, glyph.id, placement, canvas) else {
        return Painted { drawn: false, approximated: false };
    };
    let Some(mut scratch) = Pixmap::new(bounds.width(), bounds.height()) else {
        return Painted { drawn: false, approximated: false };
    };

    // The glyph is painted on a surface of its own and composited once. That is
    // what lets clips, layers and paints share a single coordinate space: a
    // clip pushed inside a `PaintComposite` is in the same space as the layer
    // it applies to, rather than in a device space the layer's pixmap is not in.
    let mut painter = Colr {
        canvas: &mut scratch,
        face,
        placement: placement
            .post_translate(-(bounds.left() as f32), -(bounds.top() as f32)),
        outline: None,
        clips: Vec::new(),
        transforms: Vec::new(),
        layers: Vec::new(),
        size: (bounds.width(), bounds.height()),
        approximated: false,
    };

    let drawn = face
        .paint_color_glyph(GlyphId(glyph.id.0), PALETTE, FOREGROUND, &mut painter)
        .is_some();
    let approximated = painter.approximated;

    if drawn {
        canvas.draw_pixmap(
            bounds.left(),
            bounds.top(),
            scratch.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            clip,
        );
    }

    Painted { drawn, approximated }
}

/// The part of the canvas this glyph's layers can reach.
///
/// A COLR base glyph usually has **no outline of its own** — its contours live
/// in the layer glyphs the graph references — so asking for its bounding box
/// answers `None` for exactly the glyphs this module exists to draw. The em box
/// is the fallback, and it is what the layers are laid out within anyway.
///
/// `None` only when the glyph lands entirely off-canvas.
fn glyph_bounds(
    face: &ttf_parser::Face<'_>,
    glyph: crate::fonts::GlyphId,
    placement: Transform,
    canvas: &Pixmap,
) -> Option<IntRect> {
    let (x_min, y_min, x_max, y_max) = match face.glyph_bounding_box(GlyphId(glyph.0)) {
        Some(box_) => {
            (box_.x_min as f32, box_.y_min as f32, box_.x_max as f32, box_.y_max as f32)
        }
        None => {
            let em = face.units_per_em() as f32;
            (0.0, face.descender() as f32, em, face.ascender() as f32)
        }
    };
    let corners = [(x_min, y_min), (x_max, y_min), (x_max, y_max), (x_min, y_max)];
    let mut points: Vec<tiny_skia::Point> =
        corners.iter().map(|(x, y)| tiny_skia::Point::from_xy(*x, *y)).collect();
    placement.map_points(&mut points);

    let xs = points.iter().map(|point| point.x);
    let ys = points.iter().map(|point| point.y);
    let left = xs.clone().fold(f32::INFINITY, f32::min);
    let right = xs.fold(f32::NEG_INFINITY, f32::max);
    let top = ys.clone().fold(f32::INFINITY, f32::min);
    let bottom = ys.fold(f32::NEG_INFINITY, f32::max);

    let margin = (right - left).max(bottom - top) * LAYER_MARGIN;
    let whole = IntRect::from_xywh(0, 0, canvas.width(), canvas.height())?.to_rect();
    tiny_skia::Rect::from_ltrb(left - margin, top - margin, right + margin, bottom + margin)?
        .intersect(&whole)?
        .round_out()
}

/// The paint graph walked into fills.
struct Colr<'a> {
    /// The glyph's own surface. Everything the graph draws lands here, and it
    /// is composited onto the frame once, by the caller.
    canvas: &'a mut Pixmap,
    face: &'a ttf_parser::Face<'a>,
    /// Font units to this surface's pixels, including the render scale.
    placement: Transform,
    /// The surface's size, which every layer and every clip mask shares.
    size: (u32, u32),
    /// The outline most recently traced, in font units, with the transform that
    /// was in force when it was traced.
    ///
    /// The two travel together because they can drift apart: a `PaintGlyph`
    /// supplies the outline, and its child may be a `PaintTransform` wrapping a
    /// *gradient*. That transform belongs to the paint, not to the geometry —
    /// applying it to the outline as well mirrored Noto's 🔥 about x=0 and drew
    /// it off the canvas, silently.
    outline: Option<(Path, Transform)>,
    /// One entry per `push_clip`/`push_clip_box` the traversal has issued, not
    /// per clip actually built.
    ///
    /// `None` is a level that narrowed nothing — a `PaintGlyph` with no
    /// contours, or a mask that would not allocate. It has to occupy a slot
    /// anyway: `ttf-parser` emits `pop_clip` for every push it made, whatever
    /// this end did with it, so a level that quietly pushed nothing would have
    /// its pop consume the *enclosing* clip and let the rest of that scope
    /// paint outside the glyph's own box.
    clips: Vec<Option<Mask>>,
    transforms: Vec<Transform>,
    /// Each open layer and the mode it will be composited back with, `None`
    /// where the depth cap refused one — a slot, for the reason `clips` keeps
    /// them. `PaintComposite` pushes two and pops two.
    layers: Vec<Option<(Pixmap, tiny_skia::BlendMode)>>,
    approximated: bool,
}

impl Colr<'_> {
    /// Font units to this surface's pixels, under whatever the graph has pushed.
    ///
    /// One answer for every target: the surface and its layers are all the same
    /// size and origin, so nothing has to be re-based when a layer opens.
    fn transform(&self) -> Transform {
        self.transforms.iter().fold(self.placement, |acc, pushed| acc.pre_concat(*pushed))
    }

    /// The clip in force, which layers share because they share a space.
    ///
    /// The innermost level that actually narrowed something — a level that
    /// pushed `None` leaves whatever was already in force, which is the
    /// degraded answer constraint #13 asks for: ink stays inside the enclosing
    /// clip rather than escaping to the whole surface.
    fn mask(&self) -> Option<&Mask> {
        self.clips.iter().rev().find_map(Option::as_ref)
    }

    /// Where paint lands: the innermost open layer, or the glyph's surface.
    fn target(&mut self) -> &mut Pixmap {
        match self.layers.iter_mut().rev().find_map(Option::as_mut) {
            Some((layer, _)) => layer,
            None => self.canvas,
        }
    }
}

impl<'a> Painter<'a> for Colr<'_> {
    fn outline_glyph(&mut self, glyph: GlyphId) {
        let mut builder = PathBuilder::new();
        let mut sink = FontUnits { builder: &mut builder };
        let traced = match self.face.outline_glyph(glyph, &mut sink) {
            Some(_) => builder.finish(),
            None => None,
        };
        let at = self.transform();
        self.outline = traced.map(|path| (path, at));
    }

    fn paint(&mut self, paint: ttf_parser::colr::Paint<'a>) {
        let Some((outline, geometry)) = self.outline.clone() else {
            return;
        };

        // The shader may live under transforms the outline does not. `fill_path`
        // applies one transform to path and shader alike, so the difference
        // between them rides on the shader's own.
        let Some(back) = geometry.invert() else {
            return;
        };
        let (shader, exact) = shader_for(paint, back.pre_concat(self.transform()));
        self.approximated |= !exact;

        let paint = Paint { shader, anti_alias: true, ..Paint::default() };

        // Borrow discipline: the mask and the target both come out of `self`,
        // so the mask is cloned rather than held across the mutable borrow.
        let mask = self.mask().cloned();
        self.target().fill_path(&outline, &paint, FillRule::Winding, geometry, mask.as_ref());
    }

    fn push_clip(&mut self) {
        let Some((outline, geometry)) = self.outline.clone() else {
            self.clips.push(None);
            return;
        };
        self.narrow(|mask| mask.fill_path(&outline, FillRule::Winding, true, geometry));
    }

    fn push_clip_box(&mut self, clipbox: ClipBox) {
        let mut builder = PathBuilder::new();
        builder.move_to(clipbox.x_min, clipbox.y_min);
        builder.line_to(clipbox.x_max, clipbox.y_min);
        builder.line_to(clipbox.x_max, clipbox.y_max);
        builder.line_to(clipbox.x_min, clipbox.y_max);
        builder.close();
        let Some(path) = builder.finish() else {
            self.clips.push(None);
            return;
        };
        let transform = self.transform();
        self.narrow(|mask| mask.fill_path(&path, FillRule::Winding, true, transform));
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        let layer = (self.layers.len() < MAX_LAYER_DEPTH)
            .then(|| Pixmap::new(self.size.0, self.size.1))
            .flatten();

        if layer.is_none() {
            // Painting on into whatever is underneath is the degraded answer
            // constraint #13 asks for — the glyph comes out flatter, not
            // absent. The slot is still taken, so the pop that follows this
            // push does not composite a layer belonging to an outer scope.
            self.approximated = true;
        }
        self.layers.push(layer.map(|layer| (layer, blend_for(mode))));
    }

    fn pop_layer(&mut self) {
        let Some(popped) = self.layers.pop() else {
            return;
        };
        let Some((layer, blend)) = popped else {
            return;
        };
        let mask = self.mask().cloned();
        self.target().draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &PixmapPaint { blend_mode: blend, ..PixmapPaint::default() },
            Transform::identity(),
            mask.as_ref(),
        );
    }

    fn push_transform(&mut self, transform: ttf_parser::Transform) {
        self.transforms.push(Transform::from_row(
            transform.a,
            transform.b,
            transform.c,
            transform.d,
            transform.e,
            transform.f,
        ));
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }
}

impl Colr<'_> {
    /// Narrows the clip in force, or starts one covering the whole surface.
    ///
    /// Always takes a slot, even when the mask will not allocate — see `clips`.
    fn narrow(&mut self, fill: impl FnOnce(&mut Mask)) {
        let Some(mut mask) =
            self.mask().cloned().or_else(|| Mask::new(self.size.0, self.size.1))
        else {
            self.clips.push(None);
            return;
        };
        fill(&mut mask);
        self.clips.push(Some(mask));
    }
}

/// A glyph traced in the font's own units, y upward — COLR's coordinate space.
struct FontUnits<'a> {
    builder: &'a mut PathBuilder,
}

impl OutlineBuilder for FontUnits<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.builder.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.builder.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

fn to_rgba(color: RgbaColor) -> Rgba {
    Rgba { r: color.red, g: color.green, b: color.blue, a: color.alpha }
}

/// The shader a paint asks for, and whether it is exactly that paint.
///
/// `own` is the transform the paint sits under that its geometry does not — see
/// [`Painter::paint`].
fn shader_for(paint: ttf_parser::colr::Paint<'_>, own: Transform) -> (Shader<'static>, bool) {
    let flat = |color: RgbaColor| Shader::SolidColor(to_color(to_rgba(color)));

    match paint {
        ttf_parser::colr::Paint::Solid(color) => (flat(color), true),
        ttf_parser::colr::Paint::LinearGradient(gradient) => {
            let shader = LinearGradient::new(
                tiny_skia::Point::from_xy(gradient.x0, gradient.y0),
                tiny_skia::Point::from_xy(gradient.x1, gradient.y1),
                stops(gradient.stops(PALETTE, &[])),
                spread(gradient.extend),
                own,
            );
            fallback(shader, gradient.stops(PALETTE, &[]).next())
        }
        ttf_parser::colr::Paint::RadialGradient(gradient) => {
            let shader = RadialGradient::new(
                tiny_skia::Point::from_xy(gradient.x0, gradient.y0),
                gradient.r0.max(0.0),
                tiny_skia::Point::from_xy(gradient.x1, gradient.y1),
                gradient.r1.max(0.0),
                stops(gradient.stops(PALETTE, &[])),
                spread(gradient.extend),
                own,
            );
            fallback(shader, gradient.stops(PALETTE, &[]).next())
        }
        // A sweep gradient has no `tiny-skia` equivalent. Its first stop is a
        // closer answer than nothing, and the run is reported.
        ttf_parser::colr::Paint::SweepGradient(gradient) => {
            match gradient.stops(PALETTE, &[]).next() {
                Some(stop) => (flat(stop.color), false),
                None => (Shader::SolidColor(to_color(Rgba::OPAQUE_BLACK)), false),
            }
        }
    }
}

/// A gradient that `tiny-skia` refuses — degenerate geometry, or fewer than two
/// stops — falls back to its first colour rather than to nothing.
fn fallback(
    shader: Option<Shader<'static>>,
    first: Option<ttf_parser::colr::ColorStop>,
) -> (Shader<'static>, bool) {
    match (shader, first) {
        (Some(shader), _) => (shader, true),
        (None, Some(stop)) => (Shader::SolidColor(to_color(to_rgba(stop.color))), false),
        (None, None) => (Shader::SolidColor(to_color(Rgba::OPAQUE_BLACK)), false),
    }
}

fn stops(source: impl Iterator<Item = ttf_parser::colr::ColorStop>) -> Vec<GradientStop> {
    source
        .map(|stop| GradientStop::new(stop.stop_offset, to_color(to_rgba(stop.color))))
        .collect()
}

fn spread(extend: GradientExtend) -> SpreadMode {
    match extend {
        GradientExtend::Pad => SpreadMode::Pad,
        GradientExtend::Repeat => SpreadMode::Repeat,
        GradientExtend::Reflect => SpreadMode::Reflect,
    }
}

/// COLR's composite modes and `tiny-skia`'s are the same set, both taken from
/// the Porter-Duff and CSS blend vocabularies — so this is a rename, and there
/// is nothing here to approximate.
fn blend_for(mode: CompositeMode) -> tiny_skia::BlendMode {
    use tiny_skia::BlendMode as Skia;

    match mode {
        CompositeMode::Clear => Skia::Clear,
        CompositeMode::Source => Skia::Source,
        CompositeMode::Destination => Skia::Destination,
        CompositeMode::SourceOver => Skia::SourceOver,
        CompositeMode::DestinationOver => Skia::DestinationOver,
        CompositeMode::SourceIn => Skia::SourceIn,
        CompositeMode::DestinationIn => Skia::DestinationIn,
        CompositeMode::SourceOut => Skia::SourceOut,
        CompositeMode::DestinationOut => Skia::DestinationOut,
        CompositeMode::SourceAtop => Skia::SourceAtop,
        CompositeMode::DestinationAtop => Skia::DestinationAtop,
        CompositeMode::Xor => Skia::Xor,
        CompositeMode::Plus => Skia::Plus,
        CompositeMode::Screen => Skia::Screen,
        CompositeMode::Overlay => Skia::Overlay,
        CompositeMode::Darken => Skia::Darken,
        CompositeMode::Lighten => Skia::Lighten,
        CompositeMode::ColorDodge => Skia::ColorDodge,
        CompositeMode::ColorBurn => Skia::ColorBurn,
        CompositeMode::HardLight => Skia::HardLight,
        CompositeMode::SoftLight => Skia::SoftLight,
        CompositeMode::Difference => Skia::Difference,
        CompositeMode::Exclusion => Skia::Exclusion,
        CompositeMode::Multiply => Skia::Multiply,
        CompositeMode::Hue => Skia::Hue,
        CompositeMode::Saturation => Skia::Saturation,
        CompositeMode::Color => Skia::Color,
        CompositeMode::Luminosity => Skia::Luminosity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A painter over the bundled face, with nothing pushed yet.
    fn painter<'a>(face: &'a ttf_parser::Face<'a>, canvas: &'a mut Pixmap) -> Colr<'a> {
        let size = (canvas.width(), canvas.height());
        Colr {
            canvas,
            face,
            placement: Transform::identity(),
            size,
            outline: None,
            clips: Vec::new(),
            transforms: Vec::new(),
            layers: Vec::new(),
            approximated: false,
        }
    }

    fn bundled_face() -> ttf_parser::Face<'static> {
        ttf_parser::Face::parse(crate::bundled::NOTO_COLOR_EMOJI, 0).expect("the bundled face parses")
    }

    /// `ttf-parser` pops for every push it made, so a level this end declined to
    /// build still has to occupy a slot. It did not: a `PaintGlyph` with no
    /// contours pushed nothing, and its `pop_clip` took the base glyph's own
    /// clip box with it — every later paint in that scope drawing outside the
    /// box the face asked for, with no diagnostic.
    #[test]
    fn a_clip_that_could_not_be_built_still_takes_a_level() {
        let face = bundled_face();
        let mut canvas = Pixmap::new(32, 32).expect("a surface");
        let mut painter = painter(&face, &mut canvas);

        painter.push_clip_box(ClipBox { x_min: 0.0, y_min: 0.0, x_max: 10.0, y_max: 10.0 });
        let enclosing = painter.mask().cloned().expect("the clip box is in force");
        painter.push_clip(); // no outline traced — narrows nothing
        painter.pop_clip();

        let still = painter.mask().expect("the enclosing clip box survives its child's pop");
        assert_eq!(still.data(), enclosing.data(), "the surviving clip is the box, unchanged");
    }

    /// The same asymmetry one stack over. `PaintComposite` pushes two layers and
    /// pops two, so a push refused at the depth cap left the second pop
    /// compositing a layer that belonged to an outer scope — with that scope's
    /// blend mode applied to the wrong pixels.
    #[test]
    fn a_layer_the_depth_cap_refused_still_takes_a_level() {
        let face = bundled_face();
        let mut canvas = Pixmap::new(4, 4).expect("a surface");
        let mut painter = painter(&face, &mut canvas);

        for _ in 0..MAX_LAYER_DEPTH {
            painter.push_layer(CompositeMode::SourceOver);
        }
        painter.push_layer(CompositeMode::SourceOver);
        painter.pop_layer();

        assert_eq!(
            painter.layers.iter().filter(|layer| layer.is_some()).count(),
            MAX_LAYER_DEPTH,
            "the pop matching the refused push must not composite an outer layer"
        );
        assert!(painter.approximated, "the caller is told the glyph was flattened");
    }

    /// Nesting past the cap is a degraded render, not a failed one (#13).
    #[test]
    fn painting_past_the_depth_cap_still_lands_on_the_surface() {
        let face = bundled_face();
        let mut canvas = Pixmap::new(4, 4).expect("a surface");
        let mut painter = painter(&face, &mut canvas);

        for _ in 0..MAX_LAYER_DEPTH + 2 {
            painter.push_layer(CompositeMode::SourceOver);
        }
        painter.target().fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        for _ in 0..MAX_LAYER_DEPTH + 2 {
            painter.pop_layer();
        }

        assert!(
            canvas.pixels().iter().any(|pixel| pixel.alpha() > 0),
            "ink painted past the cap reaches the glyph's surface"
        );
    }
}
