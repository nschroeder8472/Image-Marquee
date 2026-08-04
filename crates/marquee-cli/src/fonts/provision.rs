//! Fetching a subset into a project's `fonts/` (§13.3).
//!
//! **This is a trust boundary.** Bytes arrive from a network and become a file
//! the renderer will load and draw with, so the rules are here rather than left
//! to the call site:
//!
//! - the URL comes from the compiled-in index, never from user input;
//! - the read is bounded by the size the index declares, before it is made;
//! - the hash is checked **before** the file is placed;
//! - the destination goes through `resolve_in_root`, like every other write;
//! - the file appears by rename, so no reader ever sees half a face.
//!
//! Hash-before-write is what keeps §2.7 true. An upstream that re-cuts a
//! release changes the hash, so the mismatch fails loudly instead of silently
//! changing what every later render produces.

use std::fs;
use std::path::Path;

use marquee_scene::{Diagnostic, DiagnosticCode, JsonPointer, Outcome};

use crate::fonts::index::Subset;
use crate::fs::fonts::FONTS_DIR;
use crate::fs::write_atomically;
use crate::paths::resolve_in_root;

/// The one seam the network sits behind.
///
/// Provisioning is testable without a socket, and nothing else in the CLI can
/// reach out by accident — a second caller would have to take this trait, which
/// is a visible change rather than an import.
pub trait Fetch {
    /// Reads at most `max_bytes`. Longer responses are an error, not a truncation.
    fn get(&self, url: &str, max_bytes: u64) -> Outcome<Vec<u8>>;
}

/// What provisioning did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provisioned {
    Fetched { bytes: u64 },
    /// Already in `fonts/` with the right hash. No request was made.
    AlreadyPresent,
}

/// Fetches `subset` into `<root>/fonts/`, or reports why it could not.
pub fn provision(root: &Path, subset: &Subset, net: &dyn Fetch) -> Outcome<Provisioned> {
    let relative = format!("{FONTS_DIR}/{}", subset.file);
    let destination = match resolve_in_root(root, &relative) {
        Ok(path) => path,
        Err(error) => return Outcome::failed(vec![failure(format!("{error}"))]),
    };

    if let Ok(existing) = fs::read(&destination)
        && hash(&existing) == subset.blake3
    {
        return Outcome::ok(Provisioned::AlreadyPresent);
    }

    let fetched = net.get(&subset.url, subset.bytes);
    let Some(bytes) = fetched.output else {
        return Outcome::failed(fetched.diagnostics);
    };

    // Before anything is written. A file that fails this check must never exist
    // on disk, or the next run finds it and believes it.
    let actual = hash(&bytes);
    if actual != subset.blake3 {
        return Outcome::failed(vec![
            failure(format!(
                "'{}' did not match its recorded hash — expected {}, got {actual}",
                subset.name, subset.blake3
            ))
            .with_hint("the upstream release may have been re-cut; this build will not install it"),
        ]);
    }

    // Through the rename, like every other write in this crate. A face that
    // appeared in pieces would be loaded in pieces: `render` and a running
    // `serve` both read this directory without knowing a fetch is under way.
    if let Err(error) = write_atomically(&destination, &bytes) {
        return Outcome::failed(vec![failure(format!("'{}' could not be written: {error}", subset.file))]);
    }

    Outcome::ok(Provisioned::Fetched { bytes: bytes.len() as u64 })
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn failure(message: String) -> Diagnostic {
    Diagnostic::error(rootless(), DiagnosticCode::InvalidValue, message)
}

fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;

    /// Hands back whatever it was built with, and records what was asked for.
    struct Canned {
        body: Vec<u8>,
        limit: std::cell::Cell<u64>,
        calls: std::cell::Cell<usize>,
    }

    impl Canned {
        fn new(body: &[u8]) -> Self {
            Self {
                body: body.to_vec(),
                limit: std::cell::Cell::new(0),
                calls: std::cell::Cell::new(0),
            }
        }
    }

    impl Fetch for Canned {
        fn get(&self, _url: &str, max_bytes: u64) -> Outcome<Vec<u8>> {
            self.limit.set(max_bytes);
            self.calls.set(self.calls.get() + 1);
            Outcome::ok(self.body.clone())
        }
    }

    struct Offline;

    impl Fetch for Offline {
        fn get(&self, _url: &str, _max_bytes: u64) -> Outcome<Vec<u8>> {
            Outcome::failed(vec![failure("no network".into())])
        }
    }

    fn subset_for(body: &[u8]) -> Subset {
        Subset {
            name: "test-subset".into(),
            file: "TestFace.ttf".into(),
            covers: "a test".into(),
            url: "https://example.invalid/TestFace.ttf".into(),
            blake3: hash(body),
            bytes: body.len() as u64,
        }
    }

    #[test]
    fn a_subset_is_written_into_the_projects_fonts_directory() {
        let project = Project::new("provision-writes");
        let body = b"pretend font bytes";

        let outcome = provision(project.path(), &subset_for(body), &Canned::new(body));

        assert_eq!(outcome.output, Some(Provisioned::Fetched { bytes: body.len() as u64 }));
        assert_eq!(fs::read(project.path().join("fonts/TestFace.ttf")).expect("written"), body);
    }

    /// The rename is what makes the face appear whole; a temporary left beside
    /// it would be picked up by the font provider's own directory scan.
    #[test]
    fn provisioning_leaves_nothing_beside_the_face_it_wrote() {
        let project = Project::new("provision-atomic");
        let body = b"pretend font bytes";

        provision(project.path(), &subset_for(body), &Canned::new(body));

        let written: Vec<String> = fs::read_dir(project.path().join(FONTS_DIR))
            .expect("the directory exists")
            .map(|entry| entry.expect("readable").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(written, ["TestFace.ttf"]);
    }

    #[test]
    fn bytes_that_do_not_match_the_recorded_hash_are_never_written() {
        let project = Project::new("provision-hash");
        let mut subset = subset_for(b"the bytes we recorded");
        subset.bytes = 64;

        let outcome = provision(project.path(), &subset, &Canned::new(b"different bytes entirely"));

        assert!(outcome.output.is_none(), "a mismatch must not succeed");
        assert!(
            !project.path().join("fonts/TestFace.ttf").exists(),
            "a file that failed its hash must not exist for the next run to find"
        );
    }

    #[test]
    fn the_read_is_bounded_by_the_size_the_index_declares() {
        let project = Project::new("provision-bound");
        let body = b"pretend font bytes";
        let net = Canned::new(body);

        provision(project.path(), &subset_for(body), &net);

        assert_eq!(net.limit.get(), body.len() as u64, "an unbounded read is the whole risk");
    }

    #[test]
    fn a_face_already_present_and_matching_is_not_fetched_again() {
        let project = Project::new("provision-present");
        let body = b"pretend font bytes";
        project.write("fonts/TestFace.ttf", body);
        let net = Canned::new(body);

        let outcome = provision(project.path(), &subset_for(body), &net);

        assert_eq!(outcome.output, Some(Provisioned::AlreadyPresent));
        assert_eq!(net.calls.get(), 0, "nothing to do means no request");
    }

    #[test]
    fn a_face_present_but_wrong_is_replaced_rather_than_trusted() {
        let project = Project::new("provision-stale");
        let body = b"the bytes we recorded";
        project.write("fonts/TestFace.ttf", b"something else that got there first");
        let net = Canned::new(body);

        let outcome = provision(project.path(), &subset_for(body), &net);

        assert_eq!(outcome.output, Some(Provisioned::Fetched { bytes: body.len() as u64 }));
        assert_eq!(net.calls.get(), 1);
    }

    #[test]
    fn being_offline_is_reported_rather_than_swallowed() {
        let project = Project::new("provision-offline");

        let outcome = provision(project.path(), &subset_for(b"anything"), &Offline);

        assert!(outcome.output.is_none());
        assert!(!outcome.diagnostics.is_empty(), "a failed fetch has to reach someone");
    }

    #[test]
    fn a_subset_naming_a_path_outside_the_project_is_refused() {
        // The index is compiled in, so this is defence in depth rather than a
        // reachable input — and it is the same choke point every other write
        // uses, which is what keeps "every path is checked" true.
        let project = Project::new("provision-escape");
        let body = b"pretend font bytes";
        let mut subset = subset_for(body);
        subset.file = "../../escaped.ttf".into();

        let outcome = provision(project.path(), &subset, &Canned::new(body));

        assert!(outcome.output.is_none(), "containment is not optional for a write");
    }
}
