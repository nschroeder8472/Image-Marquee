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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::FontSet;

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
}
