//! `FontProvider` over the bundled face plus the project's own `fonts/` (§10).
//!
//! **Never calls `fontdb::load_system_fonts`, and never will.** Constraint #4
//! disables system fonts on both targets, native included, so that cloning a
//! project and rendering it produces the same pixels on a machine with a
//! different font book. Fonts live in the project; that is the whole point.
//!
//! Load order is fixed rather than incidental: the bundled face first, then the
//! project's files sorted by name. A directory listing's order is not a
//! stability guarantee, and `FontSet::first` — what a text block with no
//! declared family gets — reads off it.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use marquee_render::bundled;
use marquee_render::fonts::{FontFaceInfo, FontSet};
use marquee_render::ports::{FontProvider, FontRequest};
use marquee_scene::{Diagnostic, DiagnosticCode, Outcome};

use crate::fs::rootless;
use crate::paths::resolve_in_root;

/// Where §10 puts a project's own faces.
pub const FONTS_DIR: &str = "fonts";

/// What this build will parse.
///
/// A `ttc`/`otc` collection is read as its **first face only** — the other
/// weights packed into the file are not loaded. Splitting them out is a font
/// question, not a rendering one, and nothing in §6.3 asks for it yet.
const FACE_EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];

pub struct FsFontProvider {
    root: PathBuf,
}

impl FsFontProvider {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Every face this host can supply, in load order.
    ///
    /// Reads the files rather than remembering them: `marquee fonts list` runs
    /// once per invocation, and a cache would be one more thing that can be
    /// stale when someone drops a file into `fonts/`.
    fn faces(&self) -> (Vec<Arc<[u8]>>, Vec<Diagnostic>) {
        let mut faces: Vec<Arc<[u8]>> = vec![Arc::from(bundled::NOTO_SANS)];
        let mut diagnostics = Vec::new();

        // Through the choke point even though the name is a constant: a
        // project whose `fonts/` is a symlink pointing elsewhere is exactly the
        // case the containment check exists for, and routing every read through
        // one function is what keeps that claim true.
        let Ok(directory) = resolve_in_root(&self.root, FONTS_DIR) else {
            return (faces, diagnostics);
        };
        let Ok(entries) = fs::read_dir(&directory) else {
            // No `fonts/` at all is the normal case for a Latin-only project.
            return (faces, diagnostics);
        };

        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        FACE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
                    })
            })
            .collect();
        paths.sort();

        for path in paths {
            match fs::read(&path) {
                Ok(bytes) => faces.push(Arc::from(bytes)),
                Err(error) => diagnostics.push(
                    Diagnostic::warning(
                        rootless(),
                        DiagnosticCode::InvalidValue,
                        format!("{} could not be read: {error}", path.display()),
                        )
                    .with_hint("check the file's permissions"),
                ),
            }
        }

        (faces, diagnostics)
    }
}

impl FontProvider for FsFontProvider {
    /// Loads every available face, then applies the request's ordering.
    ///
    /// Everything is loaded rather than only the families the document names,
    /// because coverage is decided per grapheme cluster at layout time: a
    /// caption that reaches a fallback for one character needs that face
    /// present, and the document never names it.
    fn load(&self, request: &FontRequest) -> Outcome<FontSet> {
        let (fonts, mut diagnostics) = self.loaded();
        let mut fonts = fonts;

        fonts.set_fallbacks(request.fallbacks.clone());
        if let Some(emoji) = &request.emoji
            && !fonts.set_emoji(emoji)
        {
            diagnostics.push(
                Diagnostic::warning(
                    rootless(),
                    DiagnosticCode::GlyphCoverage { codepoints: Vec::new() },
                    format!("'{emoji}' is named as the emoji face but is not installed"),
                )
                .with_hint(format!("put the file in {FONTS_DIR}/ — see `marquee fonts add`")),
            );
        }

        // Hoisted: `available()` clones every face's info, and asking it once
        // per requested family made that quadratic for no reason.
        let installed = fonts.available();
        for family in &request.families {
            if installed.iter().all(|face| !face.family.as_str().eq_ignore_ascii_case(family.as_str()))
            {
                diagnostics.push(
                    Diagnostic::warning(
                        rootless(),
                        DiagnosticCode::GlyphCoverage { codepoints: Vec::new() },
                        format!("the document asks for '{family}', which is not installed"),
                    )
                    .with_hint(format!("put the file in {FONTS_DIR}/, or change the family")),
                );
            }
        }

        Outcome::with(fonts, diagnostics)
    }

    fn available(&self) -> Vec<FontFaceInfo> {
        self.loaded().0.available()
    }
}

impl FsFontProvider {
    /// Every face this host can supply, already parsed, with whatever went
    /// wrong on the way.
    ///
    /// One function for both port methods so `marquee fonts list` cannot report
    /// a different set from the one a render uses — and so the diagnostics
    /// reach the person asking what fonts they have, which is exactly who
    /// should hear that one of them will not parse.
    fn loaded(&self) -> (FontSet, Vec<Diagnostic>) {
        let (faces, mut diagnostics) = self.faces();
        let mut fonts = FontSet::default();

        for bytes in faces {
            let outcome = fonts.add_face(bytes, 0);
            diagnostics.extend(outcome.diagnostics.into_iter().map(demote));
        }

        (fonts, diagnostics)
    }
}

/// A face that will not parse is one face lost, not a failed render: the rest
/// still load and the fallback chain still works, so it is reported as a
/// warning even though `add_face` calls it an error.
fn demote(mut diagnostic: Diagnostic) -> Diagnostic {
    diagnostic.severity = marquee_scene::Severity::Warning;
    diagnostic
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;
    use marquee_scene::FamilyName;

    fn family(name: &str) -> FamilyName {
        FamilyName::new(name).expect("a valid family")
    }

    #[test]
    fn a_project_with_no_fonts_directory_still_gets_the_bundled_face() {
        let project = Project::new("fonts-bare");
        let provider = FsFontProvider::new(project.path());

        let fonts = provider.load(&FontRequest::default()).output.expect("loads");

        assert!(!fonts.is_empty(), "§6.3's Latin sans is always present");
    }

    #[test]
    fn the_bundled_face_is_first_so_an_unnamed_family_is_deterministic() {
        let project = Project::new("fonts-order");
        project.write("fonts/AAA-Impostor.ttf", marquee_render::bundled::NOTO_SANS);
        let provider = FsFontProvider::new(project.path());

        let fonts = provider.load(&FontRequest::default()).output.expect("loads");
        let first = fonts.first().expect("at least one face");

        assert_eq!(fonts.spec_of(first).family.as_str(), "Noto Sans");
    }

    #[test]
    fn a_face_in_the_project_is_loaded() {
        let project = Project::new("fonts-project");
        project.write("fonts/Extra.ttf", marquee_render::bundled::NOTO_SANS);
        let provider = FsFontProvider::new(project.path());

        assert_eq!(provider.available().len(), 2, "bundled plus the project's own");
    }

    #[test]
    fn a_file_that_is_not_a_font_is_ignored_rather_than_reported() {
        let project = Project::new("fonts-readme");
        project.write("fonts/README.md", b"# put fonts here");
        let provider = FsFontProvider::new(project.path());

        let outcome = provider.load(&FontRequest::default());

        assert_eq!(outcome.diagnostics.len(), 0, "a non-font file is not a font problem");
    }

    /// The person asking what fonts they have is the one who needs to hear
    /// that one of them is broken — `available()` used to swallow that.
    #[test]
    fn listing_the_available_faces_omits_one_that_will_not_parse() {
        let project = Project::new("fonts-list-broken");
        project.write("fonts/Broken.ttf", b"not a font at all");
        let provider = FsFontProvider::new(project.path());

        let listed = provider.available();

        assert_eq!(listed.len(), 1, "only the bundled face survives");
        assert!(!provider.load(&FontRequest::default()).diagnostics.is_empty(), "and it is reported");
    }

    #[test]
    fn a_face_that_will_not_parse_warns_without_failing_the_render() {
        let project = Project::new("fonts-corrupt");
        project.write("fonts/Broken.ttf", b"not a font at all");
        let provider = FsFontProvider::new(project.path());

        let outcome = provider.load(&FontRequest::default());

        assert!(outcome.output.is_some(), "the bundled face still loads");
        assert!(!outcome.has_errors(), "constraint #13: one bad file is not a failed export");
        assert_eq!(outcome.diagnostics.len(), 1);
    }

    #[test]
    fn a_family_the_document_names_but_the_project_lacks_is_reported() {
        let project = Project::new("fonts-missing");
        let provider = FsFontProvider::new(project.path());
        let request = FontRequest { families: vec![family("Inter")], ..FontRequest::default() };

        let outcome = provider.load(&request);

        assert!(outcome.diagnostics.iter().any(|d| d.message.contains("Inter")));
    }

    #[test]
    fn a_family_the_project_does_have_is_not_reported() {
        let project = Project::new("fonts-present");
        let provider = FsFontProvider::new(project.path());
        let request = FontRequest { families: vec![family("Noto Sans")], ..FontRequest::default() };

        let outcome = provider.load(&request);

        assert!(outcome.diagnostics.is_empty(), "unexpected: {:?}", outcome.diagnostics);
    }

    #[test]
    fn an_emoji_family_that_is_not_installed_is_reported() {
        let project = Project::new("fonts-emoji");
        let provider = FsFontProvider::new(project.path());
        let request =
            FontRequest { emoji: Some(family("Noto Color Emoji")), ..FontRequest::default() };

        let outcome = provider.load(&request);

        assert!(outcome.diagnostics.iter().any(|d| d.message.contains("emoji face")));
    }

    #[test]
    fn the_fallback_order_is_the_one_the_request_gave() {
        let project = Project::new("fonts-fallbacks");
        let provider = FsFontProvider::new(project.path());
        let wanted = vec![family("Noto Sans JP"), family("Noto Sans")];
        let request = FontRequest { fallbacks: wanted.clone(), ..FontRequest::default() };

        let fonts = provider.load(&request).output.expect("loads");

        assert_eq!(fonts.fallbacks(), wanted.as_slice(), "§6.3 forbids re-sorting");
    }
}
