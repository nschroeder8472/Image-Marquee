//! `OutputSink` over `out/` (§10).
//!
//! Owns the naming scheme, because fastlane's directory layout is a filesystem
//! convention rather than a rendering one — the WASM driver hands the same
//! bytes to a download and has no opinion about directories.

use std::fs;
use std::path::PathBuf;

use marquee_render::ports::{OutputSink, OutputTarget};
use marquee_scene::{DiagnosticCode, NamingScheme, Outcome};

use crate::fs::failure;
use crate::paths::resolve_in_root;

/// Where §10 puts exports.
/// Where §10 puts exports. Public because the review page lands beside the
/// per-locale trees rather than inside one, and a second module spelling `"out"`
/// itself is how the two would eventually disagree.
pub const OUT_DIR: &str = "out";

/// The review page's name inside [`OUT_DIR`].
///
/// Here rather than in whichever module writes it: `marquee render` writes one
/// and `POST /api/contact-sheet` writes the other, and a browser export that
/// left its page under a different name would be a second artifact nobody
/// looks at rather than a replacement for the first.
pub const CONTACT_SHEET: &str = "contact-sheet.html";

/// The longest a generated slug may be.
///
/// Captions are prose and can be a sentence; a file name built from one has to
/// stop somewhere well short of any filesystem's limit.
const MAX_SLUG: usize = 40;

pub struct FsOutputSink {
    root: PathBuf,
    naming: NamingScheme,
}

impl FsOutputSink {
    pub fn new(root: impl Into<PathBuf>, naming: NamingScheme) -> Self {
        Self { root: root.into(), naming }
    }

    /// The project-relative path one frame is written to.
    ///
    /// `fastlane` mirrors `deliver`'s layout so `fastlane deliver` picks the
    /// directory up with no glue (§10); `sequential` drops the slug for people
    /// who want stable names across caption edits.
    fn relative(&self, target: &OutputTarget) -> String {
        let number = target.index + 1;
        let leaf = match self.naming {
            NamingScheme::Fastlane => match slug(&target.slug) {
                Some(slug) => format!("{number}_{slug}.png"),
                None => format!("{number}.png"),
            },
            NamingScheme::Sequential => format!("{number}.png"),
        };
        format!("{OUT_DIR}/{}/{}/{leaf}", target.locale, target.device)
    }
}

impl OutputSink for FsOutputSink {
    fn write(&self, target: &OutputTarget, bytes: &[u8]) -> Outcome<()> {
        let relative = self.relative(target);
        let resolved = match resolve_in_root(&self.root, &relative) {
            Ok(resolved) => resolved,
            Err(error) => {
                return Outcome::failed(vec![failure(
                    DiagnosticCode::InvalidValue,
                    error.to_string(),
                    "the locale and device ids become directory names",
                )]);
            }
        };

        let created = resolved
            .parent()
            .map(fs::create_dir_all)
            .unwrap_or(Ok(()))
            .and_then(|()| fs::write(&resolved, bytes));

        match created {
            Ok(()) => Outcome::ok(()),
            Err(error) => Outcome::failed(vec![failure(
                DiagnosticCode::InvalidValue,
                format!("{relative} could not be written: {error}"),
                "check that the project directory is writable",
            )]),
        }
    }
}

/// A caption reduced to something safe to put in a path.
///
/// Keeps ASCII letters, digits and single hyphens, which is what fastlane's
/// own examples look like. Everything else goes — not because it would break
/// this write, but because the file name ends up in `fastlane deliver`, in a
/// zip, and on someone else's filesystem, and a Windows reserved name or a
/// stray colon fails at whichever of those is least convenient.
///
/// `None` when nothing usable survives, which the caller renders as a bare
/// number rather than an empty segment. A non-Latin caption is that case: a
/// `ja-JP` export is numbered `1.png`, `2.png`, … because none of its
/// characters are in the safe set. That is the intended trade — a file name is
/// for `fastlane` and for whoever unzips it, not for reading the caption back —
/// but it is behaviour worth knowing rather than discovering.
fn slug(raw: &str) -> Option<String> {
    let mut slug = String::with_capacity(raw.len().min(MAX_SLUG));
    for character in raw.chars() {
        match character {
            'a'..='z' | '0'..='9' => slug.push(character),
            'A'..='Z' => slug.extend(character.to_lowercase()),
            _ if slug.ends_with('-') || slug.is_empty() => {}
            _ => slug.push('-'),
        }
        if slug.len() >= MAX_SLUG {
            break;
        }
    }

    let trimmed = slug.trim_end_matches('-');
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;
    use marquee_scene::{DeviceId, LocaleId};

    fn target(index: usize, slug: &str) -> OutputTarget {
        OutputTarget {
            locale: LocaleId::new("en-US").expect("valid"),
            device: DeviceId::new("iphone-6.9").expect("valid"),
            index,
            slug: slug.to_owned(),
        }
    }

    fn sink(project: &Project, naming: NamingScheme) -> FsOutputSink {
        FsOutputSink::new(project.path(), naming)
    }

    #[test]
    fn fastlane_naming_mirrors_the_deliver_layout() {
        let project = Project::new("output-fastlane");

        let path = sink(&project, NamingScheme::Fastlane).relative(&target(0, "Record anywhere"));

        assert_eq!(path, "out/en-US/iphone-6.9/1_record-anywhere.png");
    }

    #[test]
    fn frames_are_numbered_from_one_because_that_is_what_a_store_shows() {
        let project = Project::new("output-numbering");

        let path = sink(&project, NamingScheme::Fastlane).relative(&target(2, "Third"));

        assert!(path.ends_with("3_third.png"));
    }

    #[test]
    fn sequential_naming_leaves_the_caption_out() {
        let project = Project::new("output-sequential");

        let path = sink(&project, NamingScheme::Sequential).relative(&target(0, "Record anywhere"));

        assert_eq!(path, "out/en-US/iphone-6.9/1.png");
    }

    #[test]
    fn writing_creates_the_directories_the_layout_needs() {
        let project = Project::new("output-write");

        let outcome = sink(&project, NamingScheme::Fastlane).write(&target(0, "Hero"), b"png bytes");

        assert!(!outcome.has_errors());
        assert_eq!(
            fs::read(project.path().join("out/en-US/iphone-6.9/1_hero.png")).expect("written"),
            b"png bytes"
        );
    }

    #[test]
    fn a_caption_with_punctuation_becomes_a_usable_file_name() {
        assert_eq!(slug("Record: anywhere, instantly!").as_deref(), Some("record-anywhere-instantly"));
    }

    #[test]
    fn a_caption_of_only_punctuation_leaves_the_frame_numbered() {
        let project = Project::new("output-punctuation");

        let path = sink(&project, NamingScheme::Fastlane).relative(&target(0, "!!! ???"));

        assert_eq!(path, "out/en-US/iphone-6.9/1.png", "an empty segment is not a name");
    }

    #[test]
    fn a_sentence_long_caption_is_truncated_rather_than_carried_whole() {
        let long = "a".repeat(200);

        let slug = slug(&long).expect("letters survive");

        assert!(slug.len() <= MAX_SLUG);
    }

    #[test]
    fn a_caption_with_no_latin_characters_leaves_the_frame_numbered() {
        assert_eq!(slug("写真から日記を書く"), None, "a ja-JP set is numbered, not named");
    }

    /// A caption is prose from the document, so it reaches this function as
    /// untrusted input even though it never reaches `resolve_in_root` as one.
    #[test]
    fn a_caption_cannot_introduce_a_path_separator() {
        assert_eq!(slug("../../etc/passwd").as_deref(), Some("etc-passwd"));
    }
}
