//! Fonts: what each face covers, which face a cluster gets, and where the
//! glyphs land.
//!
//! The chain is **owned**, not inherited (§6.2, §6.3). No `fontdb`, no system
//! lookup, no first-match: a cluster is offered the declared family, then each
//! fallback in the order `theme.fallbacks` lists them, then the emoji face.
//! `fontdb`'s iteration order is not a stability guarantee, and non-determinism
//! entering through the fallback chain would be a miserable bug to trace.
//!
//! `cosmic-text` is deliberately absent. Its value is exactly the layer this
//! module replaces — font matching through `fontdb` — so it is `rustybuzz` for
//! shaping and `ttf-parser` for metrics and coverage, called directly.

use std::sync::Arc;

use marquee_scene::{Diagnostic, DiagnosticCode, FamilyName, FontSpec, JsonPointer, Outcome, Point};

/// Index into the set's faces. Small and `Copy` because it travels in every
/// glyph run.
///
/// Scoped to the `FontSet` that minted it. Ids are not portable between sets —
/// there is no global font registry, and each render owns its own faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId(pub u32);

/// A glyph index within one face. Not a character — shaping is what turns
/// characters into these, and the mapping is neither one-to-one nor ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphId(pub u16);

/// A glyph and where its own origin sits, relative to the run's origin.
///
/// Lives with `GlyphId` rather than in the IR: shaping produces these, and the
/// IR carrying the definition made the two modules import each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub id: GlyphId,
    pub at: Point,
}

/// What `marquee fonts list` shows, and what family matching reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFaceInfo {
    pub family: FamilyName,
    pub weight: u16,
    pub italic: bool,
    /// `Some` when the face draws its own colour. Which *kind* matters: the two
    /// take different paths through the rasterizer, and §13.2 is open about
    /// which one Noto Color Emoji will end up using here.
    pub color: Option<ColorGlyphs>,
}

/// How a colour face stores its glyphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorGlyphs {
    /// Layered outlines with a palette — COLR/CPAL. The one this build draws.
    Colr,
    /// Embedded bitmaps — CBDT/CBLC or sbix.
    Bitmap,
    /// SVG-in-OpenType. A different table needing a different renderer.
    Svg,
}

/// Vertical metrics, scaled to a requested size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceMetrics {
    /// Above the baseline, positive.
    pub ascent: f32,
    /// Below the baseline, positive — sign-normalized here, because the font
    /// tables disagree with each other about which way it points.
    pub descent: f32,
    pub line_gap: f32,
    pub cap_height: Option<f32>,
}

impl FaceMetrics {
    /// The face's own idea of one line's height, used when the document does
    /// not state a `lineHeight`.
    pub fn natural_line_height(&self) -> f32 {
        self.ascent + self.descent + self.line_gap
    }
}

/// One shaping request: text that has already been split so that a single face
/// and a single size cover all of it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub font: FontId,
    pub size_px: f32,
    pub letter_spacing: f32,
}

/// Positioned glyphs plus the width they occupy.
///
/// The advance is returned rather than left to be re-derived: line breaking and
/// `autoFit` both need the measurement, and recomputing it from the last glyph
/// would mean re-reading the face for one number that shaping already produced.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapedRun {
    pub glyphs: Vec<PositionedGlyph>,
    pub advance: f32,
}

/// The outcome of the ordered fallback walk for one grapheme cluster.
#[derive(Clone, Debug, PartialEq)]
pub enum ClusterFont {
    Found(FontId),
    /// Nothing loaded covers it. Layout still emits `.notdef` — a missing glyph
    /// renders as a box and reports (§6.4), it never panics or drops the text.
    Missing { codepoints: Vec<char> },
}

/// The faces one render has available, in the order they were loaded.
///
/// Carries the fallback order with them. The chain is a property of the loaded
/// set — the driver read it from `theme.fallbacks` when it decided which files
/// to load — and layout would otherwise need `Theme`, which resolution has
/// already consumed.
#[derive(Clone, Debug, Default)]
pub struct FontSet {
    faces: Vec<Face>,
    emoji: Option<FontId>,
    fallbacks: Vec<FamilyName>,
}

#[derive(Clone, Debug)]
struct Face {
    bytes: Arc<[u8]>,
    index: u32,
    info: FontFaceInfo,
    coverage: Coverage,
    units_per_em: f32,
    ascent: f32,
    descent: f32,
    line_gap: f32,
    cap_height: Option<f32>,
}

impl FontSet {
    /// Adds a face from its file bytes, reading family, weight and style out of
    /// the file itself.
    ///
    /// The caller does not get to label it: a driver that mislabelled a face
    /// would silently redirect the fallback chain, which is the one thing §6.3
    /// exists to prevent.
    pub fn add_face(&mut self, bytes: Arc<[u8]>, index: u32) -> Outcome<FontId> {
        let parsed = match ttf_parser::Face::parse(&bytes, index) {
            Ok(face) => face,
            Err(error) => {
                return Outcome::failed(vec![
                    Diagnostic::error(
                        rootless(),
                        DiagnosticCode::InvalidValue,
                        format!("font face {index} could not be parsed: {error}"),
                    )
                    .with_hint("fonts must be TrueType or OpenType"),
                ]);
            }
        };

        let Some(family) = family_of(&parsed) else {
            return Outcome::failed(vec![Diagnostic::error(
                rootless(),
                DiagnosticCode::InvalidValue,
                format!("font face {index} declares no family name"),
            )]);
        };

        // Proven here, at the one point that has a diagnostic channel, so that
        // building a `Shaper` later cannot fail on bytes this set accepted.
        if rustybuzz::Face::from_slice(&bytes, index).is_none() {
            return Outcome::failed(vec![
                Diagnostic::error(
                    rootless(),
                    DiagnosticCode::InvalidValue,
                    format!("font face {index} parses but cannot be shaped"),
                )
                .with_hint("the face may be missing the tables shaping requires"),
            ]);
        }

        let units_per_em = f32::from(parsed.units_per_em());
        let face = Face {
            info: FontFaceInfo {
                family,
                weight: parsed.weight().to_number(),
                italic: parsed.is_italic(),
                color: draws_its_own_colour(&parsed),
            },
            coverage: Coverage::of(&parsed),
            units_per_em,
            ascent: f32::from(parsed.ascender()),
            descent: f32::from(parsed.descender()).abs(),
            line_gap: f32::from(parsed.line_gap()),
            cap_height: parsed.capital_height().map(f32::from),
            bytes: Arc::clone(&bytes),
            index,
        };

        let id = FontId(self.faces.len() as u32);
        let colour = face.info.color.is_some();
        self.faces.push(face);

        // The first colour face loaded becomes the emoji fallback unless a
        // document names one. §6.3 requires the emoji face to be *present*, and
        // presence is not reach: the cluster walk ends at `self.emoji`, which
        // only an explicit `theme.fonts` entry used to set — so a bundled face
        // nobody named was loaded, listed, and never consulted. An explicit
        // `set_emoji` still wins.
        if colour && self.emoji.is_none() {
            self.emoji = Some(id);
        }

        Outcome::ok(id)
    }

    /// Names the face colour clusters fall back to (§6.3). Reports whether the
    /// family was actually loaded, so a driver cannot believe it provisioned
    /// emoji when it did not.
    ///
    /// A family that was never loaded leaves the existing fallback in place.
    /// §6.3 bundles a colour face so that *something* renders; turning one
    /// missing family into tofu for every emoji in the document would spend
    /// that. The `false` is what the caller reports on.
    pub fn set_emoji(&mut self, family: &FamilyName) -> bool {
        let Some(at) = self.faces.iter().position(|face| &face.info.family == family) else {
            return false;
        };
        self.emoji = Some(FontId(at as u32));
        true
    }

    /// The order `theme.fallbacks` gave, honoured as given (§6.3).
    pub fn set_fallbacks(&mut self, fallbacks: Vec<FamilyName>) {
        self.fallbacks = fallbacks;
    }

    pub fn fallbacks(&self) -> &[FamilyName] {
        &self.fallbacks
    }

    pub fn available(&self) -> Vec<FontFaceInfo> {
        self.faces.iter().map(|face| face.info.clone()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// What a text block gets when it names no font at all. Load order is the
    /// driver's explicit choice, so "the first one" is a decision someone made
    /// rather than whatever a directory listing returned.
    pub fn first(&self) -> Option<FontId> {
        (!self.faces.is_empty()).then_some(FontId(0))
    }

    /// The spec of a loaded face, for filling in a block that named none.
    pub fn spec_of(&self, font: FontId) -> FontSpec {
        let info = &self.faces[font.0 as usize].info;
        FontSpec { family: info.family.clone(), weight: info.weight, italic: info.italic }
    }

    /// The ordered walk of §6.3: declared family, then each fallback in the
    /// order it was written, then emoji.
    ///
    /// Whole-cluster coverage, not per-codepoint: a base plus a combining mark
    /// split across two faces composes wrongly, so a face wins only if it
    /// covers all of it.
    pub fn resolve_cluster(
        &self,
        cluster: &str,
        family: &FontSpec,
        fallbacks: &[FamilyName],
    ) -> ClusterFont {
        let covers_all =
            |face: &Face| cluster.chars().filter(|c| !is_ignorable(*c)).all(|c| face.coverage.covers(c));

        if let Some(id) = self.best_match(family)
            && covers_all(&self.faces[id.0 as usize])
        {
            return ClusterFont::Found(id);
        }

        for fallback in fallbacks {
            let candidate = FontSpec { family: fallback.clone(), ..family.clone() };
            if let Some(id) = self.best_match(&candidate)
                && covers_all(&self.faces[id.0 as usize])
            {
                return ClusterFont::Found(id);
            }
        }

        if let Some(id) = self.emoji
            && covers_all(&self.faces[id.0 as usize])
        {
            return ClusterFont::Found(id);
        }

        ClusterFont::Missing {
            codepoints: cluster.chars().filter(|c| !is_ignorable(*c)).collect(),
        }
    }

    /// The face a spec names, ignoring coverage. What a block's line height and
    /// baseline are measured from, since those are properties of the declared
    /// face rather than of whichever fallback a stray cluster reached.
    pub fn face_for(&self, spec: &FontSpec) -> Option<FontId> {
        self.best_match(spec)
    }

    /// The face an id names.
    ///
    /// One place rather than five index expressions, and one message when it
    /// goes wrong. A `FontId` is scoped to the set that minted it — see the type
    /// — so reaching here with a foreign id is a caller defect, not a document
    /// problem, and it should say so rather than index into the wrong face.
    fn face(&self, font: FontId) -> &Face {
        self.faces.get(font.0 as usize).unwrap_or_else(|| foreign_id(font, self.faces.len()))
    }

    pub fn metrics(&self, font: FontId, size_px: f32) -> FaceMetrics {
        let face = self.face(font);
        let scale = size_px / face.units_per_em;
        FaceMetrics {
            ascent: face.ascent * scale,
            descent: face.descent * scale,
            line_gap: face.line_gap * scale,
            cap_height: face.cap_height.map(|height| height * scale),
        }
    }

    pub fn is_color(&self, font: FontId) -> bool {
        self.face(font).info.color.is_some()
    }

    pub fn color_glyphs(&self, font: FontId) -> Option<ColorGlyphs> {
        self.face(font).info.color
    }

    pub fn info(&self, font: FontId) -> &FontFaceInfo {
        &self.face(font).info
    }

    /// Parses every face once, for callers that shape more than a handful of
    /// runs — which is all of them: line breaking and `autoFit` both measure the
    /// same text repeatedly, and parsing per call dominated the cost.
    pub fn shaper(&self) -> Shaper<'_> {
        Shaper {
            faces: self
                .faces
                .iter()
                .map(|face| {
                    rustybuzz::Face::from_slice(&face.bytes, face.index)
                        .expect("add_face proved these bytes shape, and they are immutable")
                })
                .collect(),
            set: self,
        }
    }

    /// Shapes one run. Convenience over [`FontSet::shaper`] — it parses the
    /// faces, so anything measuring in a loop should hold a `Shaper` instead.
    pub fn shape(&self, run: &TextRun) -> ShapedRun {
        self.shaper().shape(run)
    }

    /// Parses every face once, for the rasterizer's glyph outlines.
    ///
    /// Separate from [`FontSet::shaper`] because outlining needs none of what
    /// shaping parses — one raster pass walks glyph ids that shaping already
    /// produced, and re-parsing per glyph is the cost the `Shaper` exists to
    /// avoid, restated.
    pub fn outliner(&self) -> Outliner<'_> {
        Outliner {
            faces: self
                .faces
                .iter()
                .map(|face| {
                    ttf_parser::Face::parse(&face.bytes, face.index)
                        .expect("add_face parsed these bytes, and they are immutable")
                })
                .collect(),
            set: self,
        }
    }
}

/// Faces parsed and held for the life of a raster pass.
pub struct Outliner<'a> {
    set: &'a FontSet,
    faces: Vec<ttf_parser::Face<'a>>,
}

impl Outliner<'_> {
    /// Traces one glyph into `sink`, in font units with y growing upward.
    ///
    /// `false` when the face has no outline for the glyph — an empty glyph like
    /// a space, or a colour face that stores bitmaps instead. Not an error: the
    /// caller decides what a shape-less glyph means.
    pub fn outline(
        &self,
        font: FontId,
        glyph: GlyphId,
        sink: &mut dyn ttf_parser::OutlineBuilder,
    ) -> bool {
        self.face(font).outline_glyph(ttf_parser::GlyphId(glyph.0), sink).is_some()
    }

    /// Font units per em, the divisor that turns an outline into pixels.
    pub fn units_per_em(&self, font: FontId) -> f32 {
        self.set.face(font).units_per_em
    }

    /// The parsed face, for the one caller that needs more of it than an
    /// outline: a COLR glyph is a graph of layers, not a path, so `raster/emoji`
    /// walks it through `ttf-parser` directly.
    pub fn parsed(&self, font: FontId) -> &ttf_parser::Face<'_> {
        self.face(font)
    }

    /// The parsed face an id names — see [`FontSet::face`] for why this is one
    /// accessor rather than a bare index.
    fn face(&self, font: FontId) -> &ttf_parser::Face<'_> {
        self.faces.get(font.0 as usize).unwrap_or_else(|| foreign_id(font, self.faces.len()))
    }
}

/// Faces parsed and held for the life of a layout pass.
///
/// Borrowing rather than owning is what makes this possible at all: a parsed
/// face borrows the bytes the `FontSet` owns, so the two have to live together.
pub struct Shaper<'a> {
    set: &'a FontSet,
    faces: Vec<rustybuzz::Face<'a>>,
}

impl Shaper<'_> {
    /// Shapes one run: `rustybuzz` handles Arabic contextual forms, Devanagari
    /// reordering and bidi within the run. Coverage was the problem, not this.
    ///
    /// Positions come back in font units and are scaled here, so the caller
    /// works in pixels throughout.
    pub fn shape(&self, run: &TextRun) -> ShapedRun {
        let face = self.set.face(run.font);
        let shaper = self
            .faces
            .get(run.font.0 as usize)
            .unwrap_or_else(|| foreign_id(run.font, self.faces.len()));

        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(&run.text);
        buffer.guess_segment_properties();
        let shaped = rustybuzz::shape(shaper, &[], buffer);

        let scale = run.size_px / face.units_per_em;
        let mut pen = 0.0;
        let mut glyphs = Vec::with_capacity(shaped.len());
        for (info, position) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            glyphs.push(PositionedGlyph {
                id: GlyphId(info.glyph_id as u16),
                at: Point {
                    x: pen + position.x_offset as f32 * scale,
                    // Font y grows upward, the sheet's y grows downward.
                    y: -(position.y_offset as f32) * scale,
                },
            });
            pen += position.x_advance as f32 * scale + run.letter_spacing;
        }

        ShapedRun { glyphs, advance: pen }
    }
}

/// The one message for an id that came from another `FontSet`.
///
/// A `FontId` is scoped to the set that minted it, so reaching any of the
/// lookups with a foreign one is a caller defect rather than a document
/// problem. Named once so every lookup says the same thing, instead of each
/// indexing into the wrong face or panicking with no explanation.
fn foreign_id(font: FontId, held: usize) -> ! {
    panic!(
        "FontId({}) does not belong to this FontSet, which holds {held} faces — \
         ids are not portable between sets",
        font.0
    )
}

/// The `cmap` of one face as a bitset, so a coverage question is an array index
/// rather than a table walk on every cluster of every caption.
#[derive(Clone, Debug, Default, PartialEq)]
struct Coverage {
    bits: Vec<u64>,
}

impl Coverage {
    fn of(face: &ttf_parser::Face<'_>) -> Self {
        let mut coverage = Self::default();
        let Some(cmap) = face.tables().cmap else {
            return coverage;
        };

        for subtable in cmap.subtables.into_iter().filter(ttf_parser::cmap::Subtable::is_unicode) {
            subtable.codepoints(|codepoint| coverage.insert(codepoint));
        }
        coverage
    }

    fn insert(&mut self, codepoint: u32) {
        let (word, bit) = (codepoint as usize / 64, codepoint as usize % 64);
        if word >= self.bits.len() {
            self.bits.resize(word + 1, 0);
        }
        self.bits[word] |= 1 << bit;
    }

    fn covers(&self, character: char) -> bool {
        let (word, bit) = (character as usize / 64, character as usize % 64);
        self.bits.get(word).is_some_and(|word| word & (1 << bit) != 0)
    }
}

impl FontSet {
    /// The loaded face closest to what was asked for: the family must match,
    /// then the nearest weight, preferring the requested slant.
    ///
    /// Family matching is case-insensitive because `"Inter"` and `"inter"` name
    /// the same file to every author who has ever written either.
    fn best_match(&self, wanted: &FontSpec) -> Option<FontId> {
        let distance = |face: &Face| {
            let weight = face.info.weight.abs_diff(wanted.weight) as u32;
            let slant = u32::from(face.info.italic != wanted.italic);
            // Slant outranks weight: an upright face at the wrong weight reads
            // far closer to the intent than an italic one at the right weight.
            slant * 1_000 + weight
        };

        self.faces
            .iter()
            .enumerate()
            .filter(|(_, face)| face.info.family.as_str().eq_ignore_ascii_case(wanted.family.as_str()))
            .min_by_key(|(_, face)| distance(face))
            .map(|(at, _)| FontId(at as u32))
    }
}

/// Codepoints that carry no glyph and are consumed by shaping.
///
/// Coverage is about what a face can *draw*, and these are instructions rather
/// than characters — a variation selector says "use the colour form of the
/// codepoint before me", a zero-width joiner says "combine". No font maps them,
/// so counting them as coverage misses made `❤️` — U+2764 followed by U+FE0F —
/// fail §6.4 with an error naming a subset that could not have fixed it.
fn is_ignorable(c: char) -> bool {
    matches!(c,
        '\u{200B}'..='\u{200F}'      // zero-width space through RTL/LTR marks
        | '\u{2060}'..='\u{2064}'    // word joiner and invisible operators
        | '\u{FE00}'..='\u{FE0F}'    // variation selectors 1–16
        | '\u{FEFF}'                 // zero-width no-break space
        | '\u{E0000}'..='\u{E007F}'  // tag characters, as used by flag sequences
    )
}

/// Prefers the typographic family (name id 16) over the legacy one (id 1):
/// "Inter" rather than "Inter SemiBold", so weights of one family stay one
/// family and the fallback chain is not defeated by a style suffix.
fn family_of(face: &ttf_parser::Face<'_>) -> Option<FamilyName> {
    const TYPOGRAPHIC_FAMILY: u16 = 16;
    const FAMILY: u16 = 1;

    let named = |id: u16| {
        face.names()
            .into_iter()
            .filter(|name| name.name_id == id && name.is_unicode())
            .find_map(|name| name.to_string())
    };

    named(TYPOGRAPHIC_FAMILY)
        .or_else(|| named(FAMILY))
        .and_then(|raw| FamilyName::new(raw).ok())
}

/// COLR is checked first: a face carrying both COLR and a bitmap strike renders
/// better from the outlines at export resolution, and COLR is the one mechanism
/// this build can draw.
///
/// SVG is its own answer rather than sharing COLR's. The two were reported
/// together while neither was implemented, which read as harmless and was not:
/// an SVG-only face would have taken the COLR path, found no paint graph, and
/// drawn nothing while claiming to be handled.
fn draws_its_own_colour(face: &ttf_parser::Face<'_>) -> Option<ColorGlyphs> {
    let tables = face.tables();
    if tables.colr.is_some() {
        Some(ColorGlyphs::Colr)
    } else if tables.cbdt.is_some() || tables.sbix.is_some() {
        Some(ColorGlyphs::Bitmap)
    } else if tables.svg.is_some() {
        Some(ColorGlyphs::Svg)
    } else {
        None
    }
}

fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fonts;

    fn family(name: &str) -> FamilyName {
        FamilyName::new(name).unwrap()
    }

    fn spec(name: &str) -> FontSpec {
        FontSpec { family: family(name), weight: 400, italic: false }
    }

    fn loaded() -> FontSet {
        let mut set = FontSet::default();
        set.add_face(test_fonts::sans(), 0).output.expect("the bundled test face parses");
        set
    }

    #[test]
    fn a_face_reports_the_family_the_file_declares() {
        let set = loaded();

        assert_eq!(set.info(FontId(0)).family, family(test_fonts::SANS_FAMILY));
    }

    #[test]
    fn a_latin_cluster_resolves_to_the_declared_family() {
        let set = loaded();

        let resolved = set.resolve_cluster("a", &spec(test_fonts::SANS_FAMILY), &[]);

        assert_eq!(resolved, ClusterFont::Found(FontId(0)));
    }

    #[test]
    fn an_uncovered_cluster_reports_its_codepoints_rather_than_a_face() {
        let set = loaded();

        let resolved = set.resolve_cluster("写", &spec(test_fonts::SANS_FAMILY), &[]);

        assert_eq!(resolved, ClusterFont::Missing { codepoints: vec!['写'] });
    }

    #[test]
    fn an_unknown_family_falls_back_to_the_first_fallback_that_covers_it() {
        let set = loaded();

        let resolved = set.resolve_cluster("a", &spec("Nonexistent"), &[family(test_fonts::SANS_FAMILY)]);

        assert_eq!(resolved, ClusterFont::Found(FontId(0)));
    }

    #[test]
    fn fallbacks_are_walked_in_the_order_they_were_given() {
        let set = loaded();

        let resolved = set.resolve_cluster(
            "a",
            &spec("Nonexistent"),
            &[family("Also Nonexistent"), family(test_fonts::SANS_FAMILY)],
        );

        assert_eq!(resolved, ClusterFont::Found(FontId(0)), "an absent earlier entry must not stop the walk");
    }

    #[test]
    fn a_cluster_needs_one_face_covering_all_of_it() {
        let set = loaded();

        let resolved = set.resolve_cluster("a写", &spec(test_fonts::SANS_FAMILY), &[]);

        assert_eq!(
            resolved,
            ClusterFont::Missing { codepoints: vec!['a', '写'] },
            "splitting a cluster across faces composes it wrongly"
        );
    }

    /// Regression: `❤️` is U+2764 followed by U+FE0F, and no font maps a
    /// variation selector. Counting it as a coverage miss failed §6.4 with an
    /// error naming a subset that could not have fixed it — on one of the most
    /// common emoji in an App Store caption.
    #[test]
    fn a_variation_selector_is_not_a_coverage_miss() {
        let mut fonts = FontSet::default();
        let id = fonts.add_face(crate::bundled::NOTO_COLOR_EMOJI.into(), 0).output.expect("parses");
        let spec = FontSpec {
            family: fonts.info(id).family.clone(),
            weight: fonts.info(id).weight,
            italic: false,
        };

        let found = fonts.resolve_cluster("\u{2764}\u{FE0F}", &spec, &[]);

        assert!(matches!(found, ClusterFont::Found(_)), "❤️ is coverable: {found:?}");
    }

    #[test]
    fn a_codepoint_no_face_covers_is_still_reported_without_its_selectors() {
        let mut fonts = FontSet::default();
        let id = fonts.add_face(test_fonts::sans(), 0).output.expect("parses");
        let spec = FontSpec {
            family: fonts.info(id).family.clone(),
            weight: fonts.info(id).weight,
            italic: false,
        };

        let found = fonts.resolve_cluster("\u{1F600}\u{FE0F}", &spec, &[]);

        let ClusterFont::Missing { codepoints } = found else {
            panic!("a Latin face does not cover an emoji");
        };
        assert_eq!(codepoints, vec!['\u{1F600}'], "the selector is not what is missing");
    }

    #[test]
    fn a_colour_face_becomes_the_emoji_fallback_without_being_named() {
        // §6.3 requires the emoji face to be present; presence is not reach.
        // The cluster walk ends at the emoji slot, which only an explicit
        // `theme.fonts` entry used to fill — so a bundled face nobody named was
        // loaded, listed, and never consulted.
        let mut fonts = FontSet::default();
        let latin = fonts.add_face(test_fonts::sans(), 0).output.expect("parses");
        fonts.add_face(crate::bundled::NOTO_COLOR_EMOJI.into(), 0).output.expect("parses");
        let spec = FontSpec {
            family: fonts.info(latin).family.clone(),
            weight: fonts.info(latin).weight,
            italic: false,
        };

        let found = fonts.resolve_cluster("🔒", &spec, &[]);

        assert!(matches!(found, ClusterFont::Found(_)), "the bundled face is the fallback");
    }

    #[test]
    fn setting_an_emoji_family_that_was_never_loaded_reports_failure() {
        let mut set = loaded();

        assert!(!set.set_emoji(&family("Noto Color Emoji")));
    }

    #[test]
    fn a_malformed_face_is_reported_rather_than_panicking() {
        let mut set = FontSet::default();

        let outcome = set.add_face(vec![0u8; 16].into(), 0);

        assert!(outcome.output.is_none() && outcome.has_errors());
    }

    #[test]
    fn metrics_scale_with_the_requested_size() {
        let set = loaded();

        let small = set.metrics(FontId(0), 20.0);
        let large = set.metrics(FontId(0), 40.0);

        assert!((large.ascent - small.ascent * 2.0).abs() < 0.01);
    }

    #[test]
    fn descent_is_reported_as_a_positive_distance() {
        let set = loaded();

        let metrics = set.metrics(FontId(0), 32.0);

        assert!(metrics.descent > 0.0, "the tables disagree about sign; this type does not");
    }

    #[test]
    fn shaping_produces_one_glyph_per_latin_character() {
        let set = loaded();
        let run = TextRun {
            text: "Hello".into(),
            font: FontId(0),
            size_px: 32.0,
            letter_spacing: 0.0,
        };

        let shaped = set.shape(&run);

        assert_eq!(shaped.glyphs.len(), 5);
        assert!(shaped.advance > 0.0);
    }

    #[test]
    fn letter_spacing_widens_the_run_by_one_step_per_glyph() {
        let set = loaded();
        let run = |letter_spacing| TextRun {
            text: "Hello".into(),
            font: FontId(0),
            size_px: 32.0,
            letter_spacing,
        };

        let tight = set.shape(&run(0.0));
        let loose = set.shape(&run(4.0));

        assert!((loose.advance - tight.advance - 20.0).abs() < 0.01);
    }

    #[test]
    fn shaping_through_a_held_shaper_matches_the_convenience_call() {
        let set = loaded();
        let run = TextRun {
            text: "Hello".into(),
            font: FontId(0),
            size_px: 32.0,
            letter_spacing: 0.0,
        };

        let held = set.shaper().shape(&run);

        assert_eq!(held, set.shape(&run), "the fast path must not be a different path");
    }

    #[test]
    #[should_panic(expected = "does not belong to this FontSet")]
    fn a_font_id_from_another_set_is_refused_by_name() {
        let set = loaded();

        set.metrics(FontId(7), 32.0);
    }

    #[test]
    fn glyphs_advance_left_to_right_from_the_run_origin() {
        let set = loaded();
        let run = TextRun { text: "ab".into(), font: FontId(0), size_px: 32.0, letter_spacing: 0.0 };

        let shaped = set.shape(&run);

        assert_eq!(shaped.glyphs[0].at.x, 0.0);
        assert!(shaped.glyphs[1].at.x > 0.0);
    }
}
