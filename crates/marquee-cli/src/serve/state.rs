//! What every handler shares, and the two rules that make the write path safe.
//!
//! **The server is the sole writer.** The editor never touches `scene.json`
//! directly; it PUTs, and this module writes. That is what makes a single
//! revision counter meaningful, and it is what lets the watcher tell an
//! external edit apart from the editor's own autosave.
//!
//! **A revision is the content, not the clock.** `blake3` of the file's bytes,
//! computed with the same function [`AssetId`] uses, carried as an `ETag`.
//! Timestamp comparison would be fooled by a debounce firing late and by
//! editors that write the same file twice; a content hash is not.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use marquee_render::AssetId;
use serde::Serialize;
use tokio::sync::broadcast;

use crate::paths::{PathError, resolve_in_root};

/// How many change notifications a slow client may fall behind before it is
/// dropped. One editor with one socket never approaches this; the bound exists
/// so a stalled reader cannot grow the queue without limit.
const BROADCAST_DEPTH: usize = 16;

/// A scene revision: `blake3` of the file's bytes, in hex.
pub type Revision = String;

pub struct ServeState {
    pub root: PathBuf,
    /// The document `/api/scene` reads and writes, project-relative.
    pub scene: String,
    /// The revision this server most recently wrote, and the gate that
    /// serializes writing it.
    ///
    /// The watcher compares against it to recognize its own write coming back
    /// as a filesystem event. Without this, every autosave would bounce off the
    /// watcher and be broadcast to the editor that just made it.
    ///
    /// Held across the whole compare-and-write in [`ServeState::save_scene`],
    /// which is what makes the revision check mean anything under concurrent
    /// requests.
    written: Mutex<Option<Revision>>,
    pub changes: broadcast::Sender<SceneChanged>,
}

/// What a save did.
///
/// A conflict is a normal outcome of two windows on one project, not a failure
/// — it is the return type rather than the error channel so that a caller
/// cannot discard it by accident.
#[derive(Debug)]
pub enum Saved {
    Written(Revision),
    Conflict { current: Vec<u8>, revision: Revision },
}

/// What `/ws` sends when the document changes underneath the editor.
#[derive(Clone, Debug, Serialize)]
pub struct SceneChanged {
    pub revision: Revision,
    /// The whole document. The editor either adopts it or shows a conflict, and
    /// both need the text — a notification without it would be followed by a
    /// GET every time.
    pub body: String,
}

impl ServeState {
    pub fn new(root: &Path, scene: &str) -> io::Result<Self> {
        let (changes, _) = broadcast::channel(BROADCAST_DEPTH);
        Ok(Self {
            root: root.canonicalize()?,
            scene: scene.to_owned(),
            written: Mutex::new(None),
            changes,
        })
    }

    /// The absolute path of a project-relative reference, or why it was
    /// refused. The one door to the filesystem.
    pub fn resolve(&self, relative: &str) -> Result<PathBuf, PathError> {
        resolve_in_root(&self.root, relative)
    }

    pub fn scene_path(&self) -> Result<PathBuf, PathError> {
        self.resolve(&self.scene)
    }

    /// The document as it is on disk, with the revision that identifies it.
    pub fn read_scene(&self) -> io::Result<(Vec<u8>, Revision)> {
        let path = self.scene_path().map_err(io::Error::other)?;
        let bytes = fs::read(path)?;
        let revision = revision_of(&bytes);
        Ok((bytes, revision))
    }

    /// Writes the document if `expected` is still the revision on disk.
    ///
    /// Compare and write are **one operation**, holding the write lock for
    /// both. Two requests carrying the same revision would otherwise both find
    /// it current and both write, so one author's save would vanish behind a
    /// 200 — the lost update `If-Match` exists to prevent. Two browser tabs on
    /// one project is all it takes.
    ///
    /// Offered as a single method rather than as `read` plus `write` because a
    /// caller cannot then forget to hold anything: there is no way to spell the
    /// unsynchronized version.
    pub fn save_scene(&self, expected: &str, bytes: &[u8]) -> io::Result<Saved> {
        let mut written = self.written.lock().expect("the write lock outlives no panic");

        // A document that does not exist yet has no revision to match, so a
        // first write names the empty document's own hash rather than inventing
        // a rule for it.
        let (current, revision) = match self.read_scene() {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Vec::new(), revision_of(&[])),
            Err(error) => return Err(error),
        };

        if expected != revision {
            return Ok(Saved::Conflict { current, revision });
        }

        let path = self.scene_path().map_err(io::Error::other)?;
        write_atomic(&path, bytes)?;

        let revision = revision_of(bytes);
        *written = Some(revision.clone());
        Ok(Saved::Written(revision))
    }

    /// Whether a revision found on disk is the one this server just wrote.
    pub fn is_own_write(&self, revision: &str) -> bool {
        self.written.lock().expect("the write lock outlives no panic").as_deref() == Some(revision)
    }
}

/// A revision, from bytes. The same `blake3` the asset index is built on, so
/// the browser can compare hashes across both without knowing there were two
/// implementations to keep in step.
pub fn revision_of(bytes: &[u8]) -> Revision {
    AssetId::of(bytes).to_hex()
}

/// Distinguishes one write from every other one in this process.
///
/// The process id alone is not enough: this server answers requests
/// concurrently, so two writes to one path would otherwise share a temporary
/// and interleave into it — and what gets renamed into place is then neither
/// document.
static WRITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Writes beside the target and renames over it.
///
/// The watcher is reading this file while the editor writes it, so a truncated
/// document must never be observable. The temporary lives in the same directory
/// to keep the rename on one filesystem — across a mount boundary it is a copy,
/// and copies are not atomic.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;

    let temporary = path.with_extension(format!(
        "marquee-serve-{}-{}",
        std::process::id(),
        WRITE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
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

    fn state(project: &Project) -> ServeState {
        ServeState::new(project.path(), "scene.json").expect("the project directory exists")
    }

    #[test]
    fn a_revision_is_the_content_and_nothing_else() {
        assert_eq!(revision_of(b"{}"), revision_of(b"{}"));
        assert_ne!(revision_of(b"{}"), revision_of(b"{ }"));
    }

    #[test]
    fn a_revision_is_the_hash_the_asset_index_uses() {
        assert_eq!(revision_of(b"{}"), AssetId::of(b"{}").to_hex());
    }

    #[test]
    fn writing_the_document_records_the_revision_as_our_own() {
        let project = Project::new("serve-state-write");
        project.write("scene.json", b"{}");
        let state = state(&project);

        let saved = state.save_scene(&revision_of(b"{}"), br#"{"version":1}"#).expect("writes");

        let Saved::Written(revision) = saved else { panic!("the revision matched") };
        assert!(state.is_own_write(&revision), "the watcher must recognize this as an echo");
    }

    /// Two windows on one project saving at the same moment against the same
    /// revision. Exactly one may land; the other must be told to reconcile.
    ///
    /// Run repeatedly and from real threads, because one round proves nothing
    /// about a race — an unsynchronized compare-then-write passes a single
    /// attempt whenever the timing happens to be kind. Sixty-four rounds is
    /// where "it happened not to interleave" stops being an explanation.
    #[test]
    fn concurrent_saves_on_one_revision_produce_exactly_one_winner() {
        let project = Project::new("serve-state-race");
        project.write("scene.json", b"{}");
        let state = state(&project);

        for round in 0..64u32 {
            let revision = state.read_scene().expect("readable").1;
            let first = format!(r#"{{"version":1,"round":{round},"by":"first"}}"#);
            let second = format!(r#"{{"version":1,"round":{round},"by":"second"}}"#);

            let (a, b) = std::thread::scope(|scope| {
                let a = scope.spawn(|| state.save_scene(&revision, first.as_bytes()));
                let b = scope.spawn(|| state.save_scene(&revision, second.as_bytes()));
                (a.join().expect("no panic"), b.join().expect("no panic"))
            });

            let landed = [a.expect("writable"), b.expect("writable")]
                .iter()
                .filter(|saved| matches!(saved, Saved::Written(_)))
                .count();
            assert_eq!(landed, 1, "round {round}: one save lands, the other conflicts");

            let document =
                String::from_utf8(std::fs::read(project.path().join("scene.json")).expect("readable"))
                    .expect("text");
            assert!(
                document.contains("first") ^ document.contains("second"),
                "round {round}: the document is one save or the other, not a mix: {document}"
            );
        }
    }

    #[test]
    fn a_revision_this_server_did_not_write_is_not_an_echo() {
        let project = Project::new("serve-state-foreign");
        project.write("scene.json", b"{}");
        let state = state(&project);

        state.save_scene(&revision_of(b"{}"), br#"{"version":1}"#).expect("writes");

        assert!(!state.is_own_write(&revision_of(b"something else")));
    }

    #[test]
    fn reading_reports_the_revision_of_what_is_on_disk() {
        let project = Project::new("serve-state-read");
        project.write("scene.json", br#"{"version":1}"#);
        let state = state(&project);

        let (bytes, revision) = state.read_scene().expect("reads");

        assert_eq!(bytes, br#"{"version":1}"#);
        assert_eq!(revision, revision_of(br#"{"version":1}"#));
    }

    /// The watcher reads this file while the editor writes it. A reader must
    /// never see a partial document — which is what the rename buys.
    #[test]
    fn an_atomic_write_leaves_no_temporary_behind() {
        let project = Project::new("serve-state-atomic");
        let target = project.path().join("scene.json");

        write_atomic(&target, br#"{"version":1}"#).expect("writes");

        let strays: Vec<_> = fs::read_dir(project.path())
            .expect("readable")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("marquee-serve"))
            .collect();
        assert!(strays.is_empty(), "the temporary is renamed, not left");
        assert_eq!(fs::read(&target).expect("reads"), br#"{"version":1}"#);
    }

    #[test]
    fn a_path_that_climbs_out_of_the_project_is_refused() {
        let project = Project::new("serve-state-traversal");
        let state = state(&project);

        assert!(state.resolve("../../etc/passwd").is_err());
    }
}
