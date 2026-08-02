//! `AssetSource` over a project directory.
//!
//! Hands over **encoded** bytes and nothing else. Decoding lives in the
//! renderer so that the native and wasm targets cannot disagree about a pixel
//! (constraint #3), which makes this the thinnest of the four ports and
//! deliberately so.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use marquee_render::ports::AssetSource;
use marquee_scene::{AssetRef, DiagnosticCode, Outcome};

use crate::fs::failure;
use crate::paths::resolve_in_root;

pub struct FsAssetSource {
    root: PathBuf,
}

impl FsAssetSource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl AssetSource for FsAssetSource {
    fn bytes(&self, asset: &AssetRef) -> Outcome<Arc<[u8]>> {
        let resolved = match resolve_in_root(&self.root, asset.as_str()) {
            Ok(resolved) => resolved,
            Err(error) => {
                return Outcome::failed(vec![failure(
                    DiagnosticCode::MissingAsset,
                    error.to_string(),
                    "assets are referenced relative to the project directory",
                )]);
            }
        };

        match fs::read(&resolved) {
            Ok(bytes) => Outcome::ok(Arc::from(bytes)),
            Err(error) => Outcome::failed(vec![failure(
                DiagnosticCode::MissingAsset,
                format!("'{asset}' could not be read: {error}"),
                "check the path — screenshots live in shots/{locale}/",
            )]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;

    fn asset(path: &str) -> AssetRef {
        AssetRef::new(path).expect("a valid reference")
    }

    #[test]
    fn an_asset_in_the_project_is_handed_over_encoded() {
        let project = Project::new("assets-read");
        project.write("shots/en-US/01.png", b"\x89PNG\r\n\x1a\n");
        let source = FsAssetSource::new(project.path());

        let bytes = source.bytes(&asset("shots/en-US/01.png")).output.expect("reads");

        assert_eq!(&bytes[..4], b"\x89PNG", "the host does not decode");
    }

    #[test]
    fn a_missing_asset_is_reported_at_no_document_path() {
        let project = Project::new("assets-absent");
        let source = FsAssetSource::new(project.path());

        let outcome = source.bytes(&asset("shots/en-US/absent.png"));

        assert!(outcome.output.is_none() && outcome.has_errors());
        assert_eq!(outcome.diagnostics[0].path.as_str(), "", "the caller knows the slot");
    }

    /// Layer 1's review left this as a hard requirement here: `AssetRef`
    /// permits traversal because the domain has no filesystem, so containment
    /// has to be enforced at the one place that knows the project root.
    #[test]
    fn an_asset_reaching_outside_the_project_is_refused() {
        let project = Project::new("assets-escape");
        let source = FsAssetSource::new(project.path());

        let outcome = source.bytes(&asset("../../../etc/passwd"));

        assert!(outcome.has_errors());
        assert!(outcome.diagnostics[0].message.contains("climbs out"));
    }

    #[test]
    fn an_absolute_asset_path_is_refused() {
        let project = Project::new("assets-absolute");
        let source = FsAssetSource::new(project.path());

        let outcome = source.bytes(&asset(if cfg!(windows) { r"C:\Windows\win.ini" } else { "/etc/passwd" }));

        assert!(outcome.has_errors());
    }
}
