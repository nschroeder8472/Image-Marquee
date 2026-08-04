//! The two ports, backed by bytes the browser uploaded.
//!
//! Neither reads a filesystem and neither queries the browser — no
//! `document.fonts`, no `ImageBitmap` (§6.2, constraint #4). The host hands
//! over encoded bytes and the renderer owns everything after that, which is the
//! only arrangement in which wasm and native can agree on a pixel.
//!
//! Both are `Rc`-shared handles rather than plain structs: `AssetCache` takes
//! ownership of its source, and the session still has to accept uploads after
//! that. Single-threaded by construction — §3.3's model is N independent
//! instances, one per worker, so there is no second thread to share with.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use marquee_render::bundled;
use marquee_render::fonts::{FontFaceInfo, FontSet};
use marquee_render::ports::{AssetSource, FontProvider, FontRequest, provision};
use marquee_render::{AssetCache, AssetId};
use marquee_scene::{AssetRef, Diagnostic, DiagnosticCode, JsonPointer, Outcome, Severity};

use crate::protocol::HostError;

/// How the host names one font face — the id it uploaded under and asks about.
pub type FaceId = String;

/// Assets by content and by the name the document uses for them.
///
/// Both maps exist because the document addresses a path and the host
/// deduplicates by hash: a screenshot dropped on four frames uploads once
/// (§8.6) and is reached from four paths.
#[derive(Clone, Default)]
pub struct RegistryAssets {
    inner: Rc<RefCell<Assets>>,
}

#[derive(Default)]
struct Assets {
    by_hash: BTreeMap<AssetId, Arc<[u8]>>,
    by_path: BTreeMap<AssetRef, AssetId>,
}

impl RegistryAssets {
    /// Takes bytes under their content hash and points a path at them.
    ///
    /// The hash the host supplies is *checked*, not trusted: it is what
    /// `has_asset` answered against, so a wrong one means every later frame
    /// draws a different screenshot from the one the server holds, silently.
    /// Verifying costs one blake3 pass over bytes that just crossed the
    /// boundary anyway.
    pub fn put(&self, path: &str, hash: &str, bytes: Arc<[u8]>) -> Result<(), HostError> {
        let path = reference(path)?;
        let claimed = AssetId::from_hex(hash)
            .ok_or_else(|| HostError::malformed(format!("'{hash}' is not a content hash")))?;
        let actual = AssetId::of(&bytes);

        if claimed != actual {
            return Err(HostError::malformed(format!(
                "'{path}' was uploaded as {hash} but hashes to {}",
                actual.to_hex()
            )));
        }

        let mut assets = self.inner.borrow_mut();
        assets.by_hash.insert(actual, bytes);
        assets.by_path.insert(path, actual);
        Ok(())
    }

    /// Points a path at bytes already held — the re-drop of a known file.
    pub fn map(&self, path: &str, hash: &str) -> Result<(), HostError> {
        let path = reference(path)?;
        let id = AssetId::from_hex(hash)
            .ok_or_else(|| HostError::malformed(format!("'{hash}' is not a content hash")))?;

        let mut assets = self.inner.borrow_mut();
        if !assets.by_hash.contains_key(&id) {
            return Err(HostError::malformed(format!(
                "nothing has been uploaded under {hash} — call put_asset first"
            )));
        }

        assets.by_path.insert(path, id);
        Ok(())
    }

    /// What the host asks before re-sending a file it uploaded last session.
    pub fn has(&self, hash: &str) -> bool {
        AssetId::from_hex(hash).is_some_and(|id| self.inner.borrow().by_hash.contains_key(&id))
    }
}

impl AssetSource for RegistryAssets {
    fn bytes(&self, asset: &AssetRef) -> Outcome<Arc<[u8]>> {
        let assets = self.inner.borrow();
        let held = assets.by_path.get(asset).and_then(|id| assets.by_hash.get(id));

        match held {
            Some(bytes) => Outcome::ok(Arc::clone(bytes)),
            // No path on the diagnostic: this port sees an `AssetRef`, not the
            // slot that named it. The caller stamps it.
            None => Outcome::failed(vec![
                Diagnostic::error(
                    rootless(),
                    DiagnosticCode::MissingAsset,
                    format!("'{asset}' has not been uploaded"),
                )
                .with_hint("drop the file on the frame, or reload the project"),
            ]),
        }
    }
}

/// Faces the browser uploaded, plus the bundled Latin sans.
///
/// A sequence rather than a map: the order faces are uploaded in **is** the
/// order the host listed them in — `/api/fonts` answers in the native driver's
/// own load order and both upload paths walk that list in order — and load
/// order decides what `FontSet::first` returns. Sorting by id instead put
/// `bundled:noto-color-emoji` ahead of `bundled:noto-sans-regular`, which is a
/// browser whose default face is an emoji font.
#[derive(Clone, Default)]
pub struct RegistryFonts {
    faces: Rc<RefCell<FaceList>>,
}

/// Face ids and their bytes, in the order the host uploaded them.
type FaceList = Vec<(FaceId, Arc<[u8]>)>;

impl RegistryFonts {
    /// Re-uploading a face replaces its bytes **in place**: a face that changes
    /// must not change where it sits in the fallback walk.
    pub fn put(&self, face_id: &str, bytes: Arc<[u8]>) {
        let mut faces = self.faces.borrow_mut();
        match faces.iter_mut().find(|(id, _)| id == face_id) {
            Some((_, held)) => *held = bytes,
            None => faces.push((face_id.to_owned(), bytes)),
        }
    }

    pub fn has(&self, face_id: &str) -> bool {
        self.faces.borrow().iter().any(|(id, _)| id == face_id)
    }

    /// Every face this host can supply, in load order.
    ///
    /// The bundled face first, then the uploaded ones in the order the host
    /// listed them. Order is fixed rather than incidental because
    /// `FontSet::first` — what a text block with no declared family gets —
    /// reads off it, and the native driver's listing is the one order both
    /// targets can agree on.
    ///
    /// The built-in copy is skipped when an upload carries the same bytes. The
    /// host discovers its font set from `theme.fallbacks` and fetches each face
    /// from `/api/fonts`, which serves the bundled face like any other — so the
    /// ordinary cold start uploads a face this driver already holds. Two copies
    /// would give the browser a `FontSet` the native build does not have, and
    /// the two targets agreeing about faces is what constraint #2 rests on.
    fn loaded(&self) -> (FontSet, Vec<Diagnostic>) {
        let mut fonts = FontSet::default();
        let mut diagnostics = Vec::new();

        let uploaded: Vec<Arc<[u8]>> =
            self.faces.borrow().iter().map(|(_, bytes)| Arc::clone(bytes)).collect();
        let already_uploaded =
            uploaded.iter().any(|bytes| bytes.as_ref() == bundled::NOTO_SANS);
        let built_in = (!already_uploaded).then(|| Arc::<[u8]>::from(bundled::NOTO_SANS));

        for bytes in built_in.into_iter().chain(uploaded) {
            diagnostics.extend(fonts.add_face(bytes, 0).diagnostics.into_iter().map(demote));
        }

        (fonts, diagnostics)
    }
}

impl FontProvider for RegistryFonts {
    fn load(&self, request: &FontRequest) -> Outcome<FontSet> {
        let (mut fonts, mut diagnostics) = self.loaded();

        diagnostics.extend(provision(&mut fonts, request));

        Outcome::with(fonts, diagnostics)
    }

    fn available(&self) -> Vec<FontFaceInfo> {
        self.loaded().0.available()
    }
}

/// An upload that will not parse is one face lost, not a failed render: the
/// rest still load and the fallback chain still works.
fn demote(mut diagnostic: Diagnostic) -> Diagnostic {
    diagnostic.severity = Severity::Warning;
    diagnostic
}

/// The document's own spelling of an asset path.
fn reference(path: &str) -> Result<AssetRef, HostError> {
    AssetRef::new(path)
        .map_err(|_| HostError::malformed(format!("'{path}' is not a usable asset path")))
}

fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is valid")
}

/// Wires a registry into the cache that decodes what it holds.
///
/// Returned as a pair because the cache takes ownership of the source and the
/// session still needs to accept uploads.
pub fn cached() -> (RegistryAssets, AssetCache<RegistryAssets>) {
    let registry = RegistryAssets::default();
    let cache = AssetCache::new(registry.clone());
    (registry, cache)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::HostErrorKind;

    const BYTES: &[u8] = b"\x89PNG\r\n\x1a\n pretend screenshot";

    fn hash_of(bytes: &[u8]) -> String {
        AssetId::of(bytes).to_hex()
    }

    fn asset(path: &str) -> AssetRef {
        AssetRef::new(path).expect("a valid reference")
    }

    #[test]
    fn an_uploaded_asset_is_served_back_encoded() {
        let registry = RegistryAssets::default();

        registry.put("shots/en-US/01.png", &hash_of(BYTES), BYTES.into()).expect("uploads");
        let served = registry.bytes(&asset("shots/en-US/01.png")).output.expect("is held");

        assert_eq!(&served[..4], b"\x89PNG", "the host does not decode");
    }

    #[test]
    fn an_asset_nobody_uploaded_is_reported_at_no_document_path() {
        let registry = RegistryAssets::default();

        let outcome = registry.bytes(&asset("shots/en-US/absent.png"));

        assert!(outcome.output.is_none() && outcome.has_errors());
        assert_eq!(outcome.diagnostics[0].path.as_str(), "", "the caller knows the slot");
    }

    /// The hash is what `has_asset` answered against, so a wrong one would let
    /// every later frame draw a screenshot the server never sent.
    #[test]
    fn bytes_that_do_not_match_their_claimed_hash_are_refused() {
        let registry = RegistryAssets::default();

        let refused = registry
            .put("shots/en-US/01.png", &hash_of(b"different bytes entirely"), BYTES.into())
            .expect_err("the claim is checked");

        assert_eq!(refused.kind, HostErrorKind::MalformedRequest);
        assert!(!registry.has(&hash_of(BYTES)), "and nothing was stored");
    }

    #[test]
    fn a_hash_that_is_not_a_hash_is_refused() {
        let registry = RegistryAssets::default();

        let refused = registry.put("shots/en-US/01.png", "beef", BYTES.into());

        assert!(refused.is_err());
    }

    #[test]
    fn a_second_path_can_point_at_bytes_already_held() {
        let registry = RegistryAssets::default();
        registry.put("shots/en-US/01.png", &hash_of(BYTES), BYTES.into()).expect("uploads");

        registry.map("shots/de-DE/01.png", &hash_of(BYTES)).expect("maps");

        assert!(registry.bytes(&asset("shots/de-DE/01.png")).output.is_some(), "uploaded once");
    }

    #[test]
    fn mapping_a_path_to_bytes_nobody_uploaded_is_refused() {
        let registry = RegistryAssets::default();

        let refused = registry.map("shots/en-US/01.png", &hash_of(BYTES));

        assert!(refused.is_err(), "the host must upload before it maps");
    }

    #[test]
    fn the_host_can_ask_whether_it_already_uploaded_something() {
        let registry = RegistryAssets::default();

        assert!(!registry.has(&hash_of(BYTES)));
        registry.put("shots/en-US/01.png", &hash_of(BYTES), BYTES.into()).expect("uploads");
        assert!(registry.has(&hash_of(BYTES)), "a reload fetches only what the worker lacks");
    }

    /// This host has no filesystem, so a traversal path is nothing but an
    /// unusual map key — the registry can only ever serve what was handed to
    /// it. Containment is enforced where a path meets a disk: `resolve_in_root`
    /// in `serve`, and the native `FsAssetSource`. Asserting a refusal here
    /// would claim a guard this layer does not have and does not need.
    #[test]
    fn a_traversal_path_reaches_nothing_that_was_not_uploaded() {
        let registry = RegistryAssets::default();
        registry.put("shots/en-US/01.png", &hash_of(BYTES), BYTES.into()).expect("uploads");

        let outcome = registry.bytes(&asset("../../../etc/passwd"));

        assert!(outcome.output.is_none() && outcome.has_errors());
    }

    #[test]
    fn the_bundled_face_is_present_before_anything_is_uploaded() {
        let fonts = RegistryFonts::default();

        let set = fonts.load(&FontRequest::default()).output.expect("loads");

        assert!(!set.is_empty(), "§6.3's Latin sans is always present");
    }

    /// A *different file* that parses to the same face.
    ///
    /// `ttf-parser` reads tables by offset and ignores what follows them, so a
    /// trailing byte makes a distinct upload out of the one face this
    /// repository vendors. Enough to tell "an upload joined the set" from "the
    /// built-in was counted twice" without vendoring a second font to maintain.
    fn a_second_file() -> Arc<[u8]> {
        let mut bytes = bundled::NOTO_SANS.to_vec();
        bytes.push(0);
        Arc::from(bytes)
    }

    #[test]
    fn a_project_with_no_uploads_still_has_a_deterministic_default_face() {
        let fonts = RegistryFonts::default();

        let set = fonts.load(&FontRequest::default()).output.expect("loads");
        let first = set.first().expect("at least one face");

        assert_eq!(
            set.spec_of(first).family.as_str(),
            "Noto Sans",
            "a text block naming no family reads off this"
        );
    }

    /// The cold start fetches every face in `theme.fallbacks` from
    /// `/api/fonts`, which serves the bundled face like any other. Holding it
    /// twice would give the browser a set the native build does not have.
    #[test]
    fn uploading_the_bundled_face_does_not_hold_it_twice() {
        let fonts = RegistryFonts::default();
        fonts.put("bundled:noto-sans-regular", bundled::NOTO_SANS.into());

        assert_eq!(fonts.available().len(), 1, "the same bytes are the same face");
    }

    /// The host lists its faces in one order and uploads them in that order —
    /// `bundled:noto-sans-regular` first, `bundled:noto-color-emoji` second,
    /// then whatever is in `fonts/`. `FontSet::first` reads off position 0, so
    /// the two targets agree about the default face only if this driver keeps
    /// the order it was given rather than imposing one of its own.
    #[test]
    fn the_default_face_is_the_one_the_host_listed_first() {
        let fonts = RegistryFonts::default();
        fonts.put("bundled:noto-sans-regular", bundled::NOTO_SANS.into());
        fonts.put("bundled:noto-color-emoji", bundled::NOTO_COLOR_EMOJI.into());

        let set = fonts.load(&FontRequest::default()).output.expect("loads");
        let first = set.first().expect("at least one face");

        assert_eq!(
            set.spec_of(first).family.as_str(),
            "Noto Sans",
            "an emoji face at position 0 makes every unstyled caption tofu"
        );
    }

    #[test]
    fn an_uploaded_face_joins_the_set() {
        let fonts = RegistryFonts::default();
        fonts.put("extra", a_second_file());

        assert_eq!(fonts.available().len(), 2, "bundled plus the upload");
    }

    #[test]
    fn an_upload_that_will_not_parse_warns_without_failing_the_render() {
        let fonts = RegistryFonts::default();
        fonts.put("broken", Arc::from(&b"not a font at all"[..]));

        let outcome = fonts.load(&FontRequest::default());

        assert!(outcome.output.is_some(), "the bundled face still loads");
        assert!(!outcome.has_errors(), "constraint #13: one bad upload is not a failed preview");
        assert_eq!(outcome.diagnostics.len(), 1);
    }

    #[test]
    fn the_host_can_ask_whether_it_already_uploaded_a_face() {
        let fonts = RegistryFonts::default();

        assert!(!fonts.has("noto-sans"));
        fonts.put("noto-sans", bundled::NOTO_SANS.into());
        assert!(fonts.has("noto-sans"));
    }
}
