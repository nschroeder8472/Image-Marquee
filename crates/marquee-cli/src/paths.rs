//! The one place a document-supplied path becomes a filesystem path.
//!
//! `AssetRef` and `ScenePath` deliberately permit anything the domain cannot
//! judge — the domain crate has no filesystem and no idea what a project root
//! is. Containment is this module's job, and it is a hard requirement rather
//! than a nicety: §4.2's `serve` will expose the same input path over an
//! unauthenticated local API, so a mistake here is arbitrary file read and, on
//! the export side, arbitrary file write.
//!
//! One function, used by every implementation in `fs/`. A second join
//! somewhere else is the bug.

use std::fmt;
use std::path::{Component, Path, PathBuf};

/// Turns a project-relative reference into an absolute path inside `root`.
///
/// Refuses anything that could leave: an absolute path, a drive or UNC prefix,
/// a `..` component, or a path whose existing part resolves — through a
/// symlink — outside the root.
///
/// Works for paths that do not exist yet, which is what the export side needs:
/// the nearest existing ancestor is what gets resolved, because that is the
/// part a symlink could have redirected.
///
/// **Time of check, time of use.** The returned path is opened later, so a link
/// swapped in between leaves a window. Closing it needs the file held open from
/// the moment it is checked, which the ports are not shaped for. Acceptable for
/// a single-user CLI where the attacker would already have write access to the
/// project; worth revisiting for §4.2's `serve`, which will expose these same
/// inputs over an unauthenticated local API.
pub fn resolve_in_root(root: &Path, relative: &str) -> Result<PathBuf, PathError> {
    if relative.trim().is_empty() {
        return Err(PathError::new(relative, "is empty"));
    }

    let candidate = Path::new(relative);
    for part in candidate.components() {
        match part {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir => return Err(PathError::new(relative, "climbs out with `..`")),
            Component::RootDir | Component::Prefix(_) => {
                return Err(PathError::new(relative, "is absolute"));
            }
        }
    }

    let anchor = root
        .canonicalize()
        .map_err(|error| PathError::new(root.display(), format!("cannot be opened: {error}")))?;
    let joined = anchor.join(candidate);

    // Lexical checks cannot see a symlink. Whatever part of the path already
    // exists is resolved and re-checked, which is what catches
    // `shots/link -> /etc` and an output directory pointed somewhere else.
    let existing = nearest_existing(&joined);
    let resolved = existing
        .canonicalize()
        .map_err(|error| PathError::new(relative, format!("cannot be resolved: {error}")))?;
    if !resolved.starts_with(&anchor) {
        return Err(PathError::new(relative, "resolves outside the project directory"));
    }

    Ok(joined)
}

/// The longest ancestor of `path` that exists — `path` itself when it does.
fn nearest_existing(path: &Path) -> &Path {
    let mut candidate = path;
    while !candidate.exists() {
        match candidate.parent() {
            Some(parent) => candidate = parent,
            // Unreachable for a path built on a canonicalized root, which
            // exists by construction; falling back to the path keeps the
            // failure a reported one rather than a panic.
            None => return path,
        }
    }
    candidate
}

/// Why a path was refused, in terms the author can act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathError {
    path: String,
    reason: String,
}

impl PathError {
    fn new(path: impl fmt::Display, reason: impl Into<String>) -> Self {
        Self { path: path.to_string(), reason: reason.into() }
    }
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "'{}' {}", self.path, self.reason)
    }
}

impl std::error::Error for PathError {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    use crate::fs::testing::Project;

    #[test]
    fn a_relative_path_resolves_inside_the_project() {
        let project = Project::new("inside");
        fs::write(project.path().join("scene.json"), "{}").expect("writable");

        let resolved = resolve_in_root(project.path(), "scene.json").expect("stays inside");

        assert!(resolved.ends_with("scene.json"));
    }

    #[test]
    fn a_nested_path_resolves_inside_the_project() {
        let project = Project::new("nested");
        fs::create_dir_all(project.path().join("shots/en-US")).expect("writable");
        fs::write(project.path().join("shots/en-US/01.png"), []).expect("writable");

        assert!(resolve_in_root(project.path(), "shots/en-US/01.png").is_ok());
    }

    #[test]
    fn a_path_that_does_not_exist_yet_still_resolves() {
        let project = Project::new("absent");

        let resolved =
            resolve_in_root(project.path(), "out/en-US/iphone-6.9/1_hero.png").expect("writable");

        assert!(resolved.ends_with("1_hero.png"), "export writes to paths that do not exist yet");
    }

    #[test]
    fn a_parent_traversal_is_refused() {
        let project = Project::new("traversal");

        let refused = resolve_in_root(project.path(), "../../etc/passwd");

        assert!(refused.is_err_and(|error| error.to_string().contains("climbs out")));
    }

    #[test]
    fn a_traversal_hidden_mid_path_is_refused() {
        let project = Project::new("midpath");

        let refused = resolve_in_root(project.path(), "shots/../../secrets.json");

        assert!(refused.is_err(), "a `..` anywhere in the path leaves the root");
    }

    #[cfg(unix)]
    #[test]
    fn an_absolute_path_is_refused() {
        let project = Project::new("absolute");

        assert!(resolve_in_root(project.path(), "/etc/passwd").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn an_absolute_path_is_refused() {
        let project = Project::new("absolute");

        assert!(resolve_in_root(project.path(), r"C:\Windows\win.ini").is_err());
        assert!(resolve_in_root(project.path(), r"\\server\share\file").is_err());
    }

    #[test]
    fn an_empty_path_is_refused() {
        let project = Project::new("empty");

        assert!(resolve_in_root(project.path(), "   ").is_err());
    }

    /// The case lexical checks cannot see, and the reason this module
    /// canonicalizes at all.
    ///
    /// It must actually run. The first version returned early when the link
    /// could not be created, which on Windows — where `symlink_dir` needs a
    /// privilege developer machines usually lack — meant it reported "ok" in no
    /// time while testing nothing. A **junction** needs no privilege and
    /// redirects a directory the same way, so the platform that could not run
    /// the test gets a mechanism it can run, and a failure to create either one
    /// now fails the test rather than skipping it.
    #[test]
    fn a_link_pointing_out_of_the_project_is_refused() {
        let project = Project::new("symlink");
        let outside = std::env::temp_dir().join("marquee-paths-symlink-outside");
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&outside).expect("writable");
        fs::write(outside.join("secrets.json"), "{}").expect("writable");
        let link = project.path().join("escape");

        let made = link_dir(&outside, &link);

        let refused = resolve_in_root(project.path(), "escape/secrets.json");
        let _ = fs::remove_dir_all(&outside);
        assert!(made, "the test needs a real link to mean anything");
        assert!(
            refused.is_err_and(|error| error.to_string().contains("outside")),
            "a link is exactly what a lexical check misses"
        );
    }

    #[cfg(unix)]
    fn link_dir(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    /// A symlink first, then a junction. `mklink /J` needs no privilege, which
    /// is what makes this assertion run on an ordinary Windows machine.
    #[cfg(windows)]
    fn link_dir(target: &Path, link: &Path) -> bool {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &link.display().to_string(), &target.display().to_string()])
            .output()
            .is_ok_and(|output| output.status.success())
    }
}
