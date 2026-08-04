//! The native side of the ports the renderer declares.
//!
//! Every one of these is a trust boundary: the paths they open come out of a
//! JSON document that a model may have written. They all reach the filesystem
//! through [`crate::paths::resolve_in_root`] and never by joining a path
//! themselves.
//!
//! Failures come back as diagnostics rather than as `Err`, because constraint
//! #13 wants a document with one missing screenshot to still render the other
//! nine. The driver decides what is fatal, from the severity.

pub mod assets;
pub mod fonts;
pub mod output;
pub mod store;

use std::fs;
use std::path::Path;

use marquee_scene::{Diagnostic, DiagnosticCode, JsonPointer};

pub use assets::FsAssetSource;
pub use fonts::FsFontProvider;
pub use output::FsOutputSink;
pub use store::FsSceneStore;

/// Writes beside the target and renames over it.
///
/// The temporary lives in the same directory so the rename stays on one
/// filesystem — across a mount boundary it would be a copy, and copies are not
/// atomic. Its name carries the process id: two `marquee` processes saving one
/// document would otherwise write the same temporary and interleave, and §4.2's
/// `serve` will hold this same store across concurrent requests.
///
/// It lives here rather than in one port because every write in this crate goes
/// through it: a half-written file is a file some other part of the product
/// will read and believe, whether it is a document or a face.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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

/// A filesystem failure as a diagnostic, without a document path.
///
/// A port sees a reference, not the slot that named it, so the pointer is left
/// empty for `Outcome::attributed_to` to fill in at the one call site that
/// knows the document.
fn failure(code: DiagnosticCode, message: impl Into<String>, hint: impl Into<String>) -> Diagnostic {
    Diagnostic::error(rootless(), code, message).with_hint(hint)
}

fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
pub mod testing {
    use std::fs;
    use std::path::{Path, PathBuf};

    /// A throwaway project directory that removes itself.
    ///
    /// Every port here is defined by what it does to a real filesystem —
    /// containment, atomic rename, directory creation — so the tests use one
    /// rather than a mock that would only prove the mock's own behaviour. The
    /// name keeps two tests from sharing a directory and racing.
    pub struct Project(PathBuf);

    impl Project {
        pub fn new(name: &str) -> Self {
            // Namespaced by crate: a same-named test in another crate would
            // otherwise race on this directory, and the loser sees files it
            // never wrote.
            let path = std::env::temp_dir().join(format!("marquee-cli-{name}"));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("the temporary directory is writable");
            Self(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }

        /// Writes a file, creating whatever directories it needs.
        pub fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("writable");
            }
            fs::write(path, bytes).expect("writable");
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
