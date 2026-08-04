//! What ships inside the binary.
//!
//! §6.3 requires a Latin sans that is always present, so a project that
//! provisions no fonts at all still renders text rather than tofu. It lives
//! here rather than in each driver because both the CLI and the WASM driver
//! need the same bytes, and two copies of a 550 KB face would be two things to
//! keep in step.
//!
//! Constraint #4 is what makes this necessary: system fonts are never loaded,
//! on either target, so "always present" has to mean compiled in.

/// Noto Sans Regular, under the SIL Open Font License — see `fonts/OFL.txt`.
pub const NOTO_SANS: &[u8] = include_bytes!("../fonts/NotoSans-Regular.ttf");

/// Noto Color Emoji, COLRv1, under the SIL Open Font License — see
/// `fonts/OFL-NotoColorEmoji.txt`. Pinned to `googlefonts/noto-emoji`
/// `f3ae03f5e9b3b8516fa151f7168159ca1a3e7515` (v2.051).
///
/// Bundled while serif, mono and every CJK subset are fetched, because this is
/// the face whose absence degrades *silently*: a missing serif family reports
/// through the coverage check and names the subset to add, while a missing
/// emoji face draws an outline where a colour glyph belongs — the failure §6.3
/// exists to prevent, and §6.1's own example caption is "Private by design 🔒".
///
/// The no-flags build: flag emoji are 1.9 MB of the 4.76 MB face, for the
/// glyphs a screenshot caption is least likely to use. They are a
/// `marquee fonts add` away.
pub const NOTO_COLOR_EMOJI: &[u8] = include_bytes!("../fonts/NotoColorEmoji-COLRv1.ttf");

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::{ClusterFont, ColorGlyphs, FontSet};
    use marquee_scene::FontSpec;

    #[test]
    fn the_bundled_face_loads_into_a_font_set() {
        let mut fonts = FontSet::default();

        let loaded = fonts.add_face(NOTO_SANS.into(), 0);

        assert!(loaded.output.is_some(), "the face that ships must always parse");
    }

    #[test]
    fn the_bundled_face_is_the_latin_sans_of_section_6_3() {
        let mut fonts = FontSet::default();
        let id = fonts.add_face(NOTO_SANS.into(), 0).output.expect("parses");

        assert_eq!(fonts.info(id).family.as_str(), "Noto Sans");
    }

    #[test]
    fn the_bundled_emoji_face_draws_its_own_colour_through_colr() {
        // §13.2 renders COLR and reports the other two mechanisms. A build of
        // this face carrying bitmaps instead would still load, still shape, and
        // draw every emoji as a flat outline — so what it is matters as much as
        // that it parses.
        let mut fonts = FontSet::default();

        let id = fonts.add_face(NOTO_COLOR_EMOJI.into(), 0).output.expect("parses");

        assert_eq!(fonts.color_glyphs(id), Some(ColorGlyphs::Colr));
    }

    #[test]
    fn the_bundled_emoji_face_covers_the_caption_section_6_1_uses() {
        let mut fonts = FontSet::default();
        let id = fonts.add_face(NOTO_COLOR_EMOJI.into(), 0).output.expect("parses");
        let spec = FontSpec {
            family: fonts.info(id).family.clone(),
            weight: fonts.info(id).weight,
            italic: false,
        };

        let found = fonts.resolve_cluster("🔒", &spec, &[]);

        assert!(
            matches!(found, ClusterFont::Found(_)),
            "\"Private by design 🔒\" is §6.1's own example caption"
        );
    }
}
