//! Captions: fallback per cluster, line breaking, `autoFit`, and the box behind
//! the words (§6.3, §6.4, §6.5, §8.3).
//!
//! Two things here are load-bearing beyond their size. The fallback walk is
//! per *cluster* and in the order the document gave, because that is the only
//! version of it that produces the same glyphs on every machine (§6.2). And a
//! cluster nothing covers still emits glyphs — `.notdef` renders as a box and
//! is reported (§6.4); it never panics and never silently drops the text.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use marquee_scene::{
    AssetRef, BoxFit, BoxSpec, ColorRef, ConcreteValue, Degrees, Diagnostic, DiagnosticCode,
    Dimension, FontRef, FontSpec, GlassSpec, GradientStop, Inset, JsonPointer, Point, Rect, Rgba,
    Stroke, TextAlign, TextBlock, TextFill,
};

use crate::fonts::{ClusterFont, ColorGlyphs, FontId, FontSet, PositionedGlyph, Shaper, TextRun};
use crate::layout::ir::{
    Affine, BlendMode, ColorStop, DrawOp, GlyphColor, GlyphRun, GlyphStroke, ImageAdjust,
    LayerEffect, Paint, PathData,
};
use crate::layout::{Pass, background, shadow};
use crate::ports::AssetSource;

/// The floor `autoFit` will not go below. Smaller than this is unreadable at
/// store size, so failing loudly beats shipping a caption nobody can read.
const MIN_AUTO_SIZE: f32 = 8.0;

/// `autoFit` results are snapped to this, so a size that lands on a float
/// boundary cannot differ between platforms (constraint #3).
const AUTO_QUANTUM: f32 = 0.5;

/// Bisection steps. Fourteen halvings resolve a 500 px range to well under the
/// quantum, so more would be arithmetic with no effect.
const AUTO_STEPS: usize = 14;

/// What a caption gets when it names no colour. Dark on light is the safer
/// default: a caption that vanished into a white background would look like a
/// missing string rather than a missing colour.
const DEFAULT_COLOUR: Rgba = Rgba::OPAQUE_BLACK;

/// Lays a caption out, and hands back the panel a glass box wants frosted.
///
/// The panel travels with the ops because the rectangle behind it is known here
/// and nowhere else — but what goes *under* it is everything the frame has drawn
/// so far, which only the caller can see. Hence two halves rather than one.
pub(crate) fn emit<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    block: &TextBlock,
    slot: Rect,
    at: &JsonPointer,
) -> (Vec<DrawOp>, Option<(PathData, GlassSpec)>) {
    let fonts = pass.fonts;
    let Some(text) = block.text.as_deref().map(str::trim).filter(|text| !text.is_empty()) else {
        return (Vec::new(), None);
    };
    let Some(spec) = requested_font(fonts, block) else {
        pass.report(
            Diagnostic::error(at.clone(), DiagnosticCode::GlyphCoverage { codepoints: Vec::new() }, "no fonts are loaded, so no text can be laid out")
                .with_hint("the driver must supply at least one face"),
        );
        return (Vec::new(), None);
    };

    // Line height and baseline come from the *declared* face, not from whichever
    // fallback a stray cluster reached — otherwise one emoji would change the
    // leading of the paragraph around it.
    let primary = fonts.face_for(&spec).or_else(|| fonts.first()).unwrap_or(FontId(0));
    let padding = block.r#box.as_ref().and_then(|spec| spec.padding).unwrap_or_default();
    let area = slot.deflated(padding);
    let Fitted { size, lines } = fit(pass, block, text, &spec, primary, area, at);
    if lines.is_empty() {
        return (Vec::new(), None);
    }

    let metrics = fonts.metrics(primary, size);
    let line_height = line_height(fonts, primary, block, size);
    let block_height = line_height * lines.len() as f32;
    let widest = lines.iter().fold(0.0f32, |widest, line| widest.max(line.width));

    // Centred in the slot: a one-line and a three-line caption then sit in the
    // same place, which is what makes a preset band look deliberate.
    let top = area.y + (area.h - block_height) / 2.0;
    let align = block.align.unwrap_or(TextAlign::Center);
    let bounds = Rect::new(
        match align {
            TextAlign::Left => area.x,
            TextAlign::Center => area.x + (area.w - widest) / 2.0,
            TextAlign::Right => area.right() - widest,
        },
        top,
        widest,
        block_height,
    );

    let runs = glyph_ops(&lines, area, top, line_height, metrics.ascent, align, size);
    let painted = paint_glyphs(pass, block, runs, bounds, at);
    let turn = turn(block, bounds);
    let (boxed, panel) = box_ops(pass, block, bounds, padding, slot, at, turn);

    publish(pass, at, bounds, turn);
    (decorate(block, boxed, painted, turn), panel)
}

// ------------------------------------------------------------------ sizing --

struct Fitted {
    size: f32,
    lines: Vec<Line>,
}

/// Resolves the caption's size, running the §6.5 binary search when it is
/// `auto`.
fn fit<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    block: &TextBlock,
    text: &str,
    spec: &FontSpec,
    primary: FontId,
    area: Rect,
    at: &JsonPointer,
) -> Fitted {
    let fonts = pass.fonts;
    let max_lines = block.max_lines;
    let balance = block.balance.unwrap_or(false);
    let measurer = Measurer::new(fonts, spec.clone(), block.letter_spacing.unwrap_or(0.0));
    let lay = |size: f32, missing: &mut BTreeSet<char>| {
        break_lines(&measurer, text, size, area.w, balance, missing)
    };

    let mut missing = BTreeSet::new();
    let stated = block.size.unwrap_or(Dimension::Auto);
    let size = match stated {
        Dimension::Px(px) => px,
        Dimension::Percent(percent) => percent / 100.0 * pass.geometry.frame.h as f32,
        Dimension::Auto => {
            let size = search(
                &mut |size| {
                    let lines = lay(size, &mut BTreeSet::new());
                    fits(&lines, area, block, line_height(fonts, primary, block, size))
                },
                area.h,
            );
            pass.computed.insert(at.child("size"), ConcreteValue::Number(f64::from(size)));
            size
        }
    };

    let lines = lay(size, &mut missing);
    if !missing.is_empty() {
        pass.report(
            Diagnostic::error(
                at.clone(),
                DiagnosticCode::GlyphCoverage { codepoints: missing.into_iter().collect() },
                format!("'{text}' has codepoints no loaded font covers"),
            )
            .with_hint("marquee fonts add <subset>"),
        );
    }
    if let Some(limit) = max_lines
        && lines.len() > usize::from(limit)
    {
        pass.report(Diagnostic::error(
            at.clone(),
            DiagnosticCode::CaptionOverflow {
                lines_needed: lines.len().min(usize::from(u8::MAX)) as u8,
                max_lines: limit,
                min_size_px: MIN_AUTO_SIZE,
            },
            format!("'{text}' needs {} lines and is allowed {limit}", lines.len()),
        ));
    }

    Fitted { size, lines }
}

/// Largest size that still fits, to within the quantum.
fn search(fits: &mut impl FnMut(f32) -> bool, ceiling: f32) -> f32 {
    let quantize = |size: f32| (size / AUTO_QUANTUM).floor() * AUTO_QUANTUM;
    let (mut low, mut high) = (MIN_AUTO_SIZE, ceiling.max(MIN_AUTO_SIZE));

    if fits(quantize(high)) {
        return quantize(high);
    }
    for _ in 0..AUTO_STEPS {
        let middle = quantize((low + high) / 2.0);
        if fits(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    quantize(low)
}

fn fits(lines: &[Line], area: Rect, block: &TextBlock, line_height: f32) -> bool {
    let within_lines = block.max_lines.is_none_or(|limit| lines.len() <= usize::from(limit));

    within_lines
        && lines.len() as f32 * line_height <= area.h
        && lines.iter().all(|line| line.width <= area.w)
}

/// One line's advance: the document's multiplier if it stated one, otherwise
/// the face's own idea of its leading. Used by both the fit search and the
/// emission, so the size chosen is the size that fits.
fn line_height(fonts: &FontSet, font: FontId, block: &TextBlock, size: f32) -> f32 {
    block
        .line_height
        .map_or_else(|| fonts.metrics(font, size).natural_line_height(), |ratio| ratio * size)
}

// ---------------------------------------------------------- line breaking --

struct Line {
    runs: Vec<Run>,
    width: f32,
}

struct Run {
    font: FontId,
    glyphs: Vec<PositionedGlyph>,
    advance: f32,
}

fn break_lines(
    measurer: &Measurer<'_>,
    text: &str,
    size: f32,
    max_width: f32,
    balance: bool,
    missing: &mut BTreeSet<char>,
) -> Vec<Line> {
    let width =
        if balance { balanced_width(measurer, text, size, max_width) } else { max_width };

    let mut lines = Vec::new();
    let mut current = String::new();
    for chunk in chunks(text) {
        let candidate = format!("{current}{chunk}");
        if !current.trim().is_empty() && measurer.width(candidate.trim_end(), size) > width {
            lines.push(measurer.line(current.trim_end(), size, missing));
            current = chunk.trim_start().to_owned();
        } else {
            current = candidate;
        }
    }
    if !current.trim().is_empty() {
        lines.push(measurer.line(current.trim_end(), size, missing));
    }

    lines
}

/// The narrowest width that still produces the same number of lines.
///
/// That is what `balance` means (§6.5): the ragged edge evens out because the
/// last line stops being the only short one, and the line count — the thing the
/// author actually sees — does not change.
fn balanced_width(measurer: &Measurer<'_>, text: &str, size: f32, max_width: f32) -> f32 {
    let count_at =
        |width: f32| break_lines(measurer, text, size, width, false, &mut BTreeSet::new()).len();
    let target = count_at(max_width);

    let (mut low, mut high) = (0.0, max_width);
    for _ in 0..AUTO_STEPS {
        let middle = (low + high) / 2.0;
        if count_at(middle) <= target {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

/// Break opportunities: after whitespace, and either side of a CJK character,
/// which is written without spaces and breaks per character.
fn chunks(text: &str) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();

    for character in text.chars() {
        if is_cjk(character) {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
            }
            chunks.push(character.to_string());
            continue;
        }
        current.push(character);
        if character.is_whitespace() {
            chunks.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }

    chunks
}

fn is_cjk(character: char) -> bool {
    matches!(character as u32,
        0x2E80..=0x9FFF      // radicals through unified ideographs, incl. kana
        | 0xAC00..=0xD7AF    // hangul syllables
        | 0xF900..=0xFAFF    // compatibility ideographs
        | 0x2_0000..=0x2_FA1F)
}

/// Measures text, and remembers what it measured.
///
/// Line breaking asks about the same candidate strings over and over: once per
/// bisection step of `balance`, and the whole thing again per step of
/// `autoFit`. Without the cache those two searches multiply — a three-frame
/// sheet with `balance` took 48 ms, against a 16.7 ms frame budget (§3.2). The
/// parsed faces are held for the same reason: re-parsing per shaped run was the
/// other half of that cost.
struct Measurer<'a> {
    fonts: &'a FontSet,
    shaper: Shaper<'a>,
    spec: FontSpec,
    spacing: f32,
    /// Keyed by size bits and text, so the key is exact rather than
    /// approximately equal — and `BTreeMap`, like every other map here.
    widths: RefCell<BTreeMap<(u32, String), f32>>,
}

impl<'a> Measurer<'a> {
    fn new(fonts: &'a FontSet, spec: FontSpec, spacing: f32) -> Self {
        Self { shaper: fonts.shaper(), fonts, spec, spacing, widths: RefCell::new(BTreeMap::new()) }
    }

    /// The width of a candidate line. The hot call — everything else runs once.
    fn width(&self, text: &str, size: f32) -> f32 {
        let key = (size.to_bits(), text.to_owned());
        if let Some(width) = self.widths.borrow().get(&key) {
            return *width;
        }

        let width = self.runs(text, size, &mut BTreeSet::new()).1;
        self.widths.borrow_mut().insert(key, width);
        width
    }

    fn line(&self, text: &str, size: f32, missing: &mut BTreeSet<char>) -> Line {
        let (runs, width) = self.runs(text, size, missing);
        Line { runs, width }
    }

    /// Splits a line into runs of one face each, shapes them, and reports
    /// anything no face covered.
    fn runs(&self, text: &str, size: f32, missing: &mut BTreeSet<char>) -> (Vec<Run>, f32) {
        let notdef = self.fonts.first().unwrap_or(FontId(0));
        let mut pieces: Vec<(FontId, String)> = Vec::new();

        for cluster in clusters(text) {
            let font = match self.fonts.resolve_cluster(cluster, &self.spec, self.fonts.fallbacks())
            {
                ClusterFont::Found(font) => font,
                ClusterFont::Missing { codepoints } => {
                    missing.extend(codepoints);
                    // Still typeset: .notdef renders as a box, which is visible
                    // and reportable, where dropping the run would be neither.
                    notdef
                }
            };
            match pieces.last_mut() {
                Some((last, accumulated)) if *last == font => accumulated.push_str(cluster),
                _ => pieces.push((font, cluster.to_owned())),
            }
        }

        let mut runs = Vec::with_capacity(pieces.len());
        let mut advance = 0.0;
        for (font, piece) in pieces {
            let shaped = self.shaper.shape(&TextRun {
                text: piece,
                font,
                size_px: size,
                letter_spacing: self.spacing,
            });
            runs.push(Run { font, glyphs: shaped.glyphs, advance: shaped.advance });
            advance += shaped.advance;
        }

        (runs, advance)
    }
}

/// Grapheme-ish clustering: a base character plus the marks, joiners and
/// variation selectors that belong to it.
///
/// Not full UAX #29 — that wants a table this crate would have to vendor. It
/// covers what captions actually contain: combining accents, emoji ZWJ
/// sequences, skin-tone modifiers and flags. The boundary is a function so a
/// real segmenter can replace it without touching the caller.
fn clusters(text: &str) -> Vec<&str> {
    const ZERO_WIDTH_JOINER: char = '\u{200D}';

    let mut starts = Vec::new();
    let mut after_joiner = false;
    let mut flag_open = false;

    for (at, character) in text.char_indices() {
        let regional = is_regional_indicator(character);
        // A regional indicator opens a flag; the next one closes it. Without
        // the pairing, four indicators in a row would read as one flag rather
        // than two.
        let extends = after_joiner || is_extender(character) || (regional && flag_open);
        after_joiner = character == ZERO_WIDTH_JOINER;
        flag_open = regional && !flag_open;

        if !extends {
            starts.push(at);
        }
    }

    if starts.first() != Some(&0) && !text.is_empty() {
        // The string opened with a mark that has nothing to attach to.
        starts.insert(0, 0);
    }
    starts.push(text.len());
    starts.windows(2).map(|pair| &text[pair[0]..pair[1]]).collect()
}

fn is_extender(character: char) -> bool {
    matches!(character as u32,
        0x0300..=0x036F        // combining diacritics
        | 0x200D               // zero-width joiner
        | 0xFE00..=0xFE0F      // variation selectors
        | 0x1_F3FB..=0x1_F3FF) // skin tone modifiers
}

fn is_regional_indicator(character: char) -> bool {
    matches!(character as u32, 0x1_F1E6..=0x1_F1FF)
}

// ---------------------------------------------------------------- emission --

fn glyph_ops(
    lines: &[Line],
    area: Rect,
    top: f32,
    line_height: f32,
    ascent: f32,
    align: TextAlign,
    size: f32,
) -> Vec<(FontId, GlyphRun)> {
    let mut ops = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        let baseline = top + ascent + line_height * index as f32;
        let mut pen = match align {
            TextAlign::Left => area.x,
            TextAlign::Center => area.x + (area.w - line.width) / 2.0,
            TextAlign::Right => area.right() - line.width,
        };

        for run in &line.runs {
            let origin = Point { x: pen, y: baseline };
            ops.push((
                run.font,
                GlyphRun {
                    font: run.font,
                    size_px: size,
                    origin,
                    glyphs: run.glyphs.clone(),
                    bounds: Rect::new(origin.x, baseline - ascent, run.advance, line_height),
                    // Replaced below, once the block's fill is known.
                    color: GlyphColor::Monochrome(Paint::Solid(DEFAULT_COLOUR)),
                    stroke: None,
                },
            ));
            pen += run.advance;
        }
    }

    ops
}

/// Applies the block's fill and stroke, and lets a colour face draw itself.
fn paint_glyphs<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    block: &TextBlock,
    runs: Vec<(FontId, GlyphRun)>,
    bounds: Rect,
    at: &JsonPointer,
) -> Vec<DrawOp> {
    let fonts = pass.fonts;
    let paint = fill_paint(pass, block, bounds, at);
    let stroke = block.stroke.as_ref().map(stroke_of);

    runs.into_iter()
        .map(|(font, run)| {
            let color = match fonts.color_glyphs(font) {
                Some(ColorGlyphs::Colr) => GlyphColor::Colr(paint.clone()),
                Some(ColorGlyphs::Bitmap) => GlyphColor::Bitmap,
                Some(ColorGlyphs::Svg) => GlyphColor::Svg,
                None => GlyphColor::Monochrome(paint.clone()),
            };
            DrawOp::Glyphs(GlyphRun { color, stroke, ..run })
        })
        .collect()
}

fn fill_paint<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    block: &TextBlock,
    bounds: Rect,
    at: &JsonPointer,
) -> Paint {
    match &block.fill {
        Some(TextFill::Solid { color }) => Paint::Solid(colour(color)),
        Some(TextFill::Gradient { stops, angle }) => gradient(stops, *angle, bounds),
        Some(TextFill::ClippedImage { src }) => clipped_image(pass, src, bounds, at),
        None => Paint::Solid(block.color.as_ref().map_or(DEFAULT_COLOUR, colour)),
    }
}

fn clipped_image<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    src: &AssetRef,
    bounds: Rect,
    at: &JsonPointer,
) -> Paint {
    let Some(meta) = pass.asset(src, &at.child("fill").child("src")) else {
        return Paint::Solid(DEFAULT_COLOUR);
    };

    // Cover the type, so the image fills the letters whatever its aspect ratio.
    let scale = (bounds.w / meta.size.w as f32).max(bounds.h / meta.size.h as f32);
    let transform = Affine {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: scale,
        e: bounds.center().x - meta.size.w as f32 * scale / 2.0,
        f: bounds.center().y - meta.size.h as f32 * scale / 2.0,
    };

    Paint::Image { asset: meta.id, transform, adjust: ImageAdjust::default() }
}

fn gradient(stops: &[GradientStop], angle: Degrees, bounds: Rect) -> Paint {
    let radians = angle.0.to_radians();
    let (dx, dy) = (radians.cos(), radians.sin());
    let half = (dx.abs() * bounds.w + dy.abs() * bounds.h) / 2.0;
    let centre = bounds.center();

    Paint::LinearGradient {
        stops: stops.iter().map(|stop| ColorStop { color: colour(&stop.color), at: stop.at }).collect(),
        from: Point { x: centre.x - dx * half, y: centre.y - dy * half },
        to: Point { x: centre.x + dx * half, y: centre.y + dy * half },
    }
}

fn stroke_of(stroke: &Stroke) -> GlyphStroke {
    GlyphStroke { width: stroke.width, color: colour(&stroke.color) }
}

/// The box behind the words (§8.3): shadow, border, fill.
///
/// Returns the panel a glass box frosts alongside its ops, rather than leaving
/// the caller to read the rectangle back out of `pass.bounds`. The published
/// rect is hit-test geometry and follows the block's rotation; the panel is a
/// drawing input and does not. One field cannot be both.
fn box_ops<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    block: &TextBlock,
    text_bounds: Rect,
    padding: Inset,
    slot: Rect,
    at: &JsonPointer,
    turn: Option<Affine>,
) -> (Vec<DrawOp>, Option<(PathData, GlassSpec)>) {
    let Some(spec) = block.r#box.as_ref() else {
        return (Vec::new(), None);
    };

    let rect = box_rect(spec, text_bounds, padding, slot);
    let radius = spec.radius.and_then(|radius| radius.to_px(rect.h)).unwrap_or(0.0);
    let border = spec.border_width.and_then(|width| width.to_px(rect.w)).unwrap_or(0.0);
    let path = PathData::RoundedRect { rect, radius };

    let mut ops = Vec::new();
    if let Some(shadow_spec) = shadow::concrete(spec.shadow.as_ref()) {
        ops.extend(shadow::cast(&shadow_spec, vec![filled(path, shadow::colour(&shadow_spec))]));
    }
    if border > 0.0 && let Some(color) = spec.border_color.as_ref() {
        ops.push(filled(path, colour(color)));
    }
    if let Some(fill) = spec.fill.as_ref() {
        let inner = PathData::RoundedRect {
            rect: rect.inflated(-border),
            radius: (radius - border).max(0.0),
        };
        let opacity = spec.fill_opacity.unwrap_or(1.0);
        ops.push(filled(inner, faded(colour(fill), opacity)));
    }

    publish(pass, &at.child("box"), rect, turn);
    (ops, background::concrete_glass(spec.glass.as_ref()).map(|glass| (path, glass)))
}

/// Records where an element is, for hit-testing and handles (§8.6).
///
/// The rectangle is always the box around what is *drawn* — so a turned element
/// publishes the box around its turned shape, never the one it had before the
/// transform. The corners go alongside it only when there is a turn, which is
/// what keeps `outlines` sparse.
fn publish<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    at: &JsonPointer,
    rect: Rect,
    turn: Option<Affine>,
) {
    match turn {
        Some(affine) => {
            let corners = affine.map_quad(rect);
            pass.bounds.insert(at.clone(), corners.bounds());
            pass.outlines.insert(at.clone(), corners);
        }
        None => {
            pass.bounds.insert(at.clone(), rect);
        }
    }
}

/// The block's rotation as a transform, or `None` when it is upright.
///
/// One place decides it. `decorate` is handed the transform rather than reading
/// `block.rotation` a second time, so the shape that is drawn and the shape that
/// is published cannot disagree about the angle or about the threshold below
/// which there is no turn at all.
fn turn(block: &TextBlock, bounds: Rect) -> Option<Affine> {
    let Degrees(degrees) = block.rotation.filter(|angle| angle.0 != 0.0)?;
    Some(Affine::rotate_about(degrees, bounds.center()))
}

fn box_rect(spec: &BoxSpec, text: Rect, padding: Inset, slot: Rect) -> Rect {
    let hugged = Rect::new(
        text.x - padding.left,
        text.y - padding.top,
        text.w + padding.left + padding.right,
        text.h + padding.top + padding.bottom,
    );

    match spec.fit.unwrap_or(BoxFit::Hug) {
        BoxFit::Hug => hugged,
        BoxFit::Fixed => slot,
        BoxFit::FullWidth => Rect::new(slot.x, hugged.y, slot.w, hugged.h),
    }
}

/// Rotation, opacity and the text's own shadow, applied to the finished block.
fn decorate(
    block: &TextBlock,
    boxed: Vec<DrawOp>,
    glyphs: Vec<DrawOp>,
    turn: Option<Affine>,
) -> Vec<DrawOp> {
    let mut ops = boxed;
    if let Some(spec) = shadow::concrete(block.shadow.as_ref()) {
        ops.extend(shadow::cast(&spec, silhouette(&glyphs, shadow::colour(&spec))));
    }
    ops.extend(glyphs);

    if let Some(opacity) = block.opacity.filter(|opacity| *opacity < 1.0) {
        ops = vec![DrawOp::Layer { ops, effect: LayerEffect::Opacity(opacity) }];
    }
    if let Some(affine) = turn {
        ops = vec![DrawOp::Layer { ops, effect: LayerEffect::Transform(affine) }];
    }

    ops
}

/// The same glyphs in one flat colour — what a text shadow is a blurred copy of.
fn silhouette(glyphs: &[DrawOp], color: Rgba) -> Vec<DrawOp> {
    glyphs
        .iter()
        .filter_map(|op| match op {
            DrawOp::Glyphs(run) => Some(DrawOp::Glyphs(GlyphRun {
                color: GlyphColor::Monochrome(Paint::Solid(color)),
                stroke: None,
                ..run.clone()
            })),
            _ => None,
        })
        .collect()
}

fn filled(path: PathData, color: Rgba) -> DrawOp {
    DrawOp::FillPath { path, paint: Paint::Solid(color), blend: BlendMode::Normal }
}

fn faded(color: Rgba, opacity: f32) -> Rgba {
    Rgba { a: (f32::from(color.a) * opacity.clamp(0.0, 1.0)) as u8, ..color }
}

fn colour(color: &ColorRef) -> Rgba {
    match color {
        ColorRef::Literal(rgba) => *rgba,
        ColorRef::Token(_) => DEFAULT_COLOUR,
    }
}

/// The face the block asked for, or the first one loaded when it asked for
/// none. `None` only when nothing at all was loaded.
fn requested_font(fonts: &FontSet, block: &TextBlock) -> Option<FontSpec> {
    match &block.font {
        Some(FontRef::Literal(spec)) => Some(spec.clone()),
        Some(FontRef::Token(_)) | None => fonts.first().map(|font| fonts.spec_of(font)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::tests::{a_pass, no_assets};

    const SLOT: Rect = Rect { x: 0.0, y: 0.0, w: 600.0, h: 400.0 };

    fn block(json: &str) -> TextBlock {
        serde_json::from_str(json).expect("fixture should parse")
    }

    fn root() -> JsonPointer {
        JsonPointer::new("/frames/0/caption").unwrap()
    }

    fn glyph_runs(ops: &[DrawOp]) -> Vec<&GlyphRun> {
        ops.iter()
            .flat_map(|op| match op {
                DrawOp::Glyphs(run) => vec![run],
                DrawOp::Layer { ops, .. } => glyph_runs(ops),
                _ => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn a_caption_becomes_one_glyph_run_per_line() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let (ops, _) = emit(&mut pass, &block(r#"{"text":"Hello","size":40}"#), SLOT, &root());

        assert_eq!(glyph_runs(&ops).len(), 1);
    }

    #[test]
    fn an_empty_caption_emits_nothing() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let (ops, _) = emit(&mut pass, &block(r#"{"text":"   "}"#), SLOT, &root());

        assert!(ops.is_empty());
    }

    #[test]
    fn a_long_caption_wraps_within_the_slot() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let text = r#"{"text":"Every word you write is captured on device","size":48}"#;

        let (ops, _) = emit(&mut pass, &block(text), SLOT, &root());

        let runs = glyph_runs(&ops);
        assert!(runs.len() > 1, "a caption wider than its slot must break");
        assert!(runs.iter().all(|run| run.bounds.w <= SLOT.w));
    }

    #[test]
    fn an_auto_size_is_written_back_as_a_computed_value() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        emit(&mut pass, &block(r#"{"text":"Capture","size":"auto"}"#), SLOT, &root());

        assert!(matches!(
            pass.computed.get(&root().child("size")),
            Some(ConcreteValue::Number(_))
        ));
    }

    #[test]
    fn an_auto_size_shrinks_to_honour_max_lines() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let long = r#"{"text":"Every single word you write is captured on device instantly","size":"auto","maxLines":2}"#;

        let (ops, _) = emit(&mut pass, &block(long), SLOT, &root());

        assert!(glyph_runs(&ops).len() <= 2, "autoFit exists to keep the line budget");
    }

    #[test]
    fn a_caption_that_cannot_fit_its_line_budget_is_reported() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let narrow = Rect::new(0.0, 0.0, 40.0, 30.0);
        let text = r#"{"text":"Extraordinarily unwrappable","size":60,"maxLines":1}"#;

        emit(&mut pass, &block(text), narrow, &root());

        assert!(
            pass.diagnostics.iter().any(|d| matches!(d.code, DiagnosticCode::CaptionOverflow { .. })),
            "silent overflow is the failure §6.4 exists to prevent"
        );
    }

    #[test]
    fn an_uncovered_caption_still_emits_glyphs_and_reports_coverage() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let (ops, _) = emit(&mut pass, &block(r#"{"text":"写真から日記","size":40}"#), SLOT, &root());

        assert!(!glyph_runs(&ops).is_empty(), "tofu renders; dropping the text does not");
        assert!(
            pass.diagnostics.iter().any(|d| matches!(d.code, DiagnosticCode::GlyphCoverage { .. }))
        );
    }

    #[test]
    fn a_centred_caption_sits_centred_in_its_slot() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let (ops, _) = emit(&mut pass, &block(r#"{"text":"Hi","size":40,"align":"center"}"#), SLOT, &root());

        let run = glyph_runs(&ops)[0];
        let left = run.bounds.x - SLOT.x;
        let right = SLOT.right() - run.bounds.right();
        assert!((left - right).abs() < 1.0);
    }

    #[test]
    fn a_left_aligned_caption_starts_at_the_slot_edge() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let (ops, _) = emit(&mut pass, &block(r#"{"text":"Hi","size":40,"align":"left"}"#), SLOT, &root());

        assert_eq!(glyph_runs(&ops)[0].bounds.x, SLOT.x);
    }

    #[test]
    fn a_caption_publishes_its_bounds_for_the_inspector() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        emit(&mut pass, &block(r#"{"text":"Hi","size":40}"#), SLOT, &root());

        assert!(pass.bounds.contains_key(&root()), "Phase 3 hit-tests against this");
    }

    #[test]
    fn a_box_is_drawn_behind_the_text() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let text = r##"{"text":"Hi","size":40,"box":{"fill":"#FF0000","radius":12,"padding":{"top":8,"right":8,"bottom":8,"left":8}}}"##;

        let (ops, _) = emit(&mut pass, &block(text), SLOT, &root());

        assert!(matches!(ops[0], DrawOp::FillPath { path: PathData::RoundedRect { .. }, .. }));
        assert!(pass.bounds.contains_key(&root().child("box")));
    }

    #[test]
    fn a_hugging_box_wraps_the_text_plus_its_padding() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let text = r##"{"text":"Hi","size":40,"box":{"fill":"#FF0000","fit":"hug","padding":{"top":10,"right":10,"bottom":10,"left":10}}}"##;

        emit(&mut pass, &block(text), SLOT, &root());

        let text_bounds = pass.bounds[&root()];
        let box_bounds = pass.bounds[&root().child("box")];
        assert!((box_bounds.w - text_bounds.w - 20.0).abs() < 0.01);
    }

    #[test]
    fn a_rotated_caption_is_wrapped_in_a_transform() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let (ops, _) = emit(&mut pass, &block(r#"{"text":"Hi","size":40,"rotation":15}"#), SLOT, &root());

        assert!(matches!(ops[..], [DrawOp::Layer { effect: LayerEffect::Transform(_), .. }]));
    }

    /// The defect this design was scoped around: `bounds` was inserted before
    /// `decorate` rotated the ops, so a turned caption published the rectangle
    /// it had *before* the turn — selectable where nothing was drawn, and not
    /// selectable where it was.
    #[test]
    fn a_rotated_caption_publishes_the_box_around_what_was_drawn() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let upright = r#"{"text":"Hi","size":40}"#;
        let turned = r#"{"text":"Hi","size":40,"rotation":45}"#;

        emit(&mut pass, &block(upright), SLOT, &root());
        let flat = pass.bounds[&root()];
        emit(&mut pass, &block(turned), SLOT, &root());

        let published = pass.bounds[&root()];
        assert_ne!(published, flat, "a 45° turn does not leave the bounding box alone");
        assert_eq!(
            published,
            pass.outlines[&root()].bounds(),
            "the rect is the box around the corners, so containment holds by construction"
        );
    }

    #[test]
    fn a_rotated_caption_publishes_corners_that_match_the_transform_it_is_drawn_with() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let (ops, _) =
            emit(&mut pass, &block(r#"{"text":"Hi","size":40,"rotation":15}"#), SLOT, &root());

        let [DrawOp::Layer { effect: LayerEffect::Transform(drawn), .. }] = ops[..] else {
            panic!("a rotated caption is one transformed group");
        };
        // Undoing the transform the ops are drawn with must leave the published
        // corners axis-aligned. Rebuilding the quad from `emit`'s own arithmetic
        // instead would agree with the code by construction rather than by being
        // right — and comparing the two float paths directly only measures
        // rounding.
        let back = drawn.inverted().expect("a rotation is invertible");
        let [top_left, top_right, _, bottom_left] =
            pass.outlines[&root()].0.map(|corner| back.apply(corner));
        assert!(
            (top_left.y - top_right.y).abs() < 0.01 && (top_left.x - bottom_left.x).abs() < 0.01,
            "published and drawn disagree about the angle: un-turning left {top_left:?}, \
             {top_right:?}, {bottom_left:?} out of square"
        );
    }

    #[test]
    fn an_upright_caption_publishes_no_corners() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        emit(&mut pass, &block(r#"{"text":"Hi","size":40}"#), SLOT, &root());

        assert!(pass.outlines.is_empty(), "sparse: nothing is turned");
    }

    #[test]
    fn a_rotated_box_publishes_its_own_corners_beside_the_blocks() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let text = r##"{"text":"Hi","size":40,"rotation":20,"box":{"fill":"#FF0000"}}"##;

        emit(&mut pass, &block(text), SLOT, &root());

        assert!(pass.outlines.contains_key(&root().child("box")), "the box is selectable too");
        assert_eq!(
            pass.bounds[&root().child("box")],
            pass.outlines[&root().child("box")].bounds()
        );
    }

    /// A glass panel is a *drawing* input and is emitted outside the block's
    /// rotation, so it keeps the box's own rectangle — which is why it no longer
    /// reads the published hit-test rect.
    #[test]
    fn a_rotated_glass_box_frosts_its_own_rectangle_not_its_bounding_box() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let text = r##"{"text":"Hi","size":40,"rotation":30,"box":{"fill":"#FF0000","glass":"frosted"}}"##;

        let (_, panel) = emit(&mut pass, &block(text), SLOT, &root());

        let Some((PathData::RoundedRect { rect, .. }, _)) = panel else {
            panic!("a glass box hands back the panel to frost");
        };
        let published = pass.bounds[&root().child("box")];
        assert!(
            rect.w < published.w && rect.h < published.h,
            "frosting {rect:?} rather than the larger box {published:?} around it"
        );
    }

    #[test]
    fn a_caption_shadow_is_cast_before_the_glyphs() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let (ops, _) = emit(&mut pass, &block(r#"{"text":"Hi","size":40,"shadow":"soft"}"#), SLOT, &root());

        assert!(matches!(ops[0], DrawOp::Layer { .. }), "the shadow is drawn under the text");
        assert!(matches!(ops.last(), Some(DrawOp::Glyphs(_))));
    }

    #[test]
    fn a_gradient_fill_paints_the_glyphs_rather_than_a_box() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let text = r##"{"text":"Hi","size":40,"fill":{"type":"gradient","stops":[{"color":"#FF0000","at":0},{"color":"#0000FF","at":1}],"angle":90}}"##;

        let (ops, _) = emit(&mut pass, &block(text), SLOT, &root());

        let GlyphColor::Monochrome(Paint::LinearGradient { .. }) = &glyph_runs(&ops)[0].color else {
            panic!("expected the run to carry the gradient");
        };
    }

    #[test]
    fn letter_spacing_widens_the_measured_line() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let mut measured = |json: &str| {
            let (ops, _) = emit(&mut pass, &block(json), SLOT, &root());
            glyph_runs(&ops)[0].bounds.w
        };

        let tight = measured(r#"{"text":"Hello","size":40}"#);
        let loose = measured(r#"{"text":"Hello","size":40,"letterSpacing":6}"#);

        assert!(loose > tight);
    }

    #[test]
    fn clustering_keeps_a_combining_mark_with_its_base() {
        assert_eq!(clusters("e\u{0301}a"), vec!["e\u{0301}", "a"]);
    }

    #[test]
    fn clustering_keeps_an_emoji_joiner_sequence_whole() {
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";

        assert_eq!(clusters(family), vec![family]);
    }

    #[test]
    fn breaking_offers_an_opportunity_between_two_cjk_characters() {
        assert_eq!(chunks("写真"), vec!["写", "真"]);
    }

    #[test]
    fn breaking_keeps_a_latin_word_together_with_its_trailing_space() {
        assert_eq!(chunks("two words"), vec!["two ", "words"]);
    }
}
