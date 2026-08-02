//! `SceneStore` over a project directory (§10).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use marquee_scene::{
    DiagnosticCode, LocaleId, Outcome, RawScene, ScenePath, SceneStore, StringKey, StringTable,
};

use crate::fs::failure;
use crate::paths::resolve_in_root;

/// Where §11 keeps translated captions.
const STRINGS_DIR: &str = "strings";

pub struct FsSceneStore {
    root: PathBuf,
}

impl FsSceneStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl SceneStore for FsSceneStore {
    fn load(&self, path: &ScenePath) -> Outcome<Vec<u8>> {
        let resolved = match resolve_in_root(&self.root, path.as_str()) {
            Ok(resolved) => resolved,
            Err(error) => {
                return Outcome::failed(vec![failure(
                    DiagnosticCode::InvalidValue,
                    error.to_string(),
                    "scene paths are relative to the project directory",
                )]);
            }
        };

        match fs::read(&resolved) {
            Ok(bytes) => Outcome::ok(bytes),
            Err(error) => Outcome::failed(vec![failure(
                DiagnosticCode::MalformedJson,
                format!("'{path}' could not be read: {error}"),
                "check the path, or run `marquee init` to scaffold a project",
            )]),
        }
    }

    /// Writes through a temporary file and a rename.
    ///
    /// A half-written `scene.json` is a document the editor's own file watcher
    /// would read back and reject, and on a crash it is the author's work. The
    /// rename is what makes the swap atomic for any reader.
    fn save(&self, path: &ScenePath, raw: &RawScene) -> Outcome<()> {
        let resolved = match resolve_in_root(&self.root, path.as_str()) {
            Ok(resolved) => resolved,
            Err(error) => {
                return Outcome::failed(vec![failure(
                    DiagnosticCode::InvalidValue,
                    error.to_string(),
                    "scene paths are relative to the project directory",
                )]);
            }
        };

        let Ok(text) = serde_json::to_string_pretty(raw.as_value()) else {
            return Outcome::failed(vec![failure(
                DiagnosticCode::InvalidValue,
                format!("'{path}' could not be serialized"),
                "this is a defect — the document was parsed from JSON",
            )]);
        };

        match write_atomically(&resolved, text.as_bytes()) {
            Ok(()) => Outcome::ok(()),
            Err(error) => Outcome::failed(vec![failure(
                DiagnosticCode::InvalidValue,
                format!("'{path}' could not be written: {error}"),
                "check that the project directory is writable",
            )]),
        }
    }

    /// `strings/{locale}.json` (§11).
    ///
    /// A missing file is an empty table and nothing else — not even a warning.
    /// A single-locale project has no `strings/` at all, and a caption that
    /// names a key no table defines is reported by resolution, at the slot that
    /// named it. Saying it here too would report the same fact twice, once
    /// without a document path, on every run of a project that is fine.
    fn read_strings(&self, locale: &LocaleId) -> Outcome<StringTable> {
        let relative = format!("{STRINGS_DIR}/{locale}.json");
        let Ok(resolved) = resolve_in_root(&self.root, &relative) else {
            return Outcome::failed(vec![failure(
                DiagnosticCode::InvalidValue,
                format!("'{locale}' is not usable as a file name"),
                "locales are BCP 47 tags, e.g. `en-US`",
            )]);
        };

        if !resolved.exists() {
            return Outcome::ok(StringTable::default());
        }

        // Read as a plain map and collected, because a string table is exactly
        // that on disk — the domain type is a wrapper, not a document shape.
        let parsed = fs::read(&resolved)
            .map(|bytes| serde_json::from_slice::<BTreeMap<StringKey, String>>(&bytes));
        match parsed {
            Ok(Ok(entries)) => Outcome::ok(entries.into_iter().collect()),
            Ok(Err(error)) => Outcome::failed(vec![failure(
                DiagnosticCode::MalformedJson,
                format!("{relative} is not valid JSON: {error}"),
                "a string table is a flat object of key to translated text",
            )]),
            Err(error) => Outcome::failed(vec![failure(
                DiagnosticCode::MissingStringKey,
                format!("{relative} could not be read: {error}"),
                "check the file's permissions",
            )]),
        }
    }
}

/// Writes beside the target and renames over it.
///
/// The temporary lives in the same directory so the rename stays on one
/// filesystem — across a mount boundary it would be a copy, and copies are not
/// atomic. Its name carries the process id: two `marquee` processes saving one
/// document would otherwise write the same temporary and interleave, and §4.2's
/// `serve` will hold this same store across concurrent requests.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;

    let temporary = path.with_extension(format!("marquee-tmp-{}", std::process::id()));
    fs::write(&temporary, bytes)?;
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;

    fn scene_path() -> ScenePath {
        ScenePath::new("scene.json").expect("a valid path")
    }

    #[test]
    fn a_document_in_the_project_loads() {
        let project = Project::new("store-load");
        project.write("scene.json", br#"{"version":1}"#);
        let store = FsSceneStore::new(project.path());

        let loaded = store.load(&scene_path());

        assert_eq!(loaded.output.expect("reads"), br#"{"version":1}"#);
    }

    #[test]
    fn a_missing_document_is_reported_rather_than_panicking() {
        let project = Project::new("store-absent");
        let store = FsSceneStore::new(project.path());

        let loaded = store.load(&scene_path());

        assert!(loaded.output.is_none() && loaded.has_errors());
    }

    #[test]
    fn a_document_outside_the_project_is_refused() {
        let project = Project::new("store-escape");
        let store = FsSceneStore::new(project.path());
        let outside = ScenePath::new("../scene.json").expect("a valid reference");

        let loaded = store.load(&outside);

        assert!(loaded.has_errors(), "the store is a trust boundary");
    }

    #[test]
    fn a_saved_document_can_be_read_back() {
        let project = Project::new("store-save");
        project.write("scene.json", b"{}");
        let store = FsSceneStore::new(project.path());
        let raw = RawScene::new(serde_json::json!({ "version": 1 }));

        store.save(&scene_path(), &raw);

        let reloaded = store.load(&scene_path()).output.expect("reads");
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&reloaded).expect("valid"), *raw.as_value());
    }

    #[test]
    fn saving_leaves_no_temporary_behind() {
        let project = Project::new("store-temp");
        project.write("scene.json", b"{}");
        let store = FsSceneStore::new(project.path());

        store.save(&scene_path(), &RawScene::new(serde_json::json!({})));

        let leftovers = fs::read_dir(project.path())
            .expect("readable")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("marquee-tmp"))
            .count();
        assert_eq!(leftovers, 0, "the rename consumes it");
    }

    #[test]
    fn a_string_table_is_read_from_the_locale_it_names() {
        let project = Project::new("store-strings");
        project.write("strings/en-US.json", br#"{"caption.1":"Record anywhere"}"#);
        let store = FsSceneStore::new(project.path());

        let table = store
            .read_strings(&LocaleId::new("en-US").expect("valid"))
            .output
            .expect("reads");

        assert_eq!(table.get(&StringKey::new("caption.1").expect("valid")), Some("Record anywhere"));
    }

    /// A project with no `strings/` is the normal single-locale case, and the
    /// resolver already reports any key that actually goes unresolved. Saying
    /// it here as well would put a warning on every clean run.
    #[test]
    fn a_project_with_no_strings_directory_reports_nothing_at_all() {
        let project = Project::new("store-nostrings");
        let store = FsSceneStore::new(project.path());

        let outcome = store.read_strings(&LocaleId::new("en-US").expect("valid"));

        assert!(outcome.output.is_some(), "a single-locale project has no strings/");
        assert!(outcome.diagnostics.is_empty(), "unexpected: {:?}", outcome.diagnostics);
    }

    #[test]
    fn a_malformed_string_table_is_an_error() {
        let project = Project::new("store-badstrings");
        project.write("strings/en-US.json", b"{ not json");
        let store = FsSceneStore::new(project.path());

        let outcome = store.read_strings(&LocaleId::new("en-US").expect("valid"));

        assert!(outcome.has_errors());
    }
}
