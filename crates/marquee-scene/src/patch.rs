//! RFC 7386 merge patch, with per-property locks.
//!
//! The patch is applied to `serde_json::Value`, never to `Scene`. Merge-patch
//! `null` means *delete this key*; once typed, `Option<T>` cannot distinguish
//! "absent" from "explicitly null", so a typed apply silently loses delete
//! semantics.
//!
//! Locks are stripped from the patch *before* it is applied. Stripping
//! afterwards would mean diffing the pre- and post-patch documents to discover
//! what changed; stripping first is a direct pointer filter and produces the
//! list of rejected paths the AI panel reports back (§9.1).

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::devices::DeviceCatalog;
use crate::diagnostics::{Diagnostic, DiagnosticCode, Outcome};
use crate::parse::RawScene;
use crate::scene::Scene;
use crate::values::JsonPointer;

/// Properties the author pinned. A lock covers its own path and everything
/// beneath it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LockSet(BTreeSet<JsonPointer>);

impl LockSet {
    pub fn covers(&self, path: &JsonPointer) -> bool {
        self.0.iter().any(|lock| lock.covers(path))
    }

    /// Every pinned path, in pointer order.
    pub fn paths(&self) -> impl Iterator<Item = &JsonPointer> {
        self.0.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<JsonPointer> for LockSet {
    fn from_iter<I: IntoIterator<Item = JsonPointer>>(paths: I) -> Self {
        Self(paths.into_iter().collect())
    }
}

/// A patch as it arrives. The `Frame` form is the MCP convenience shape (§7.1);
/// array-index patching through `null` placeholders is awkward to write by hand.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum MergePatch {
    Frame { frame: usize, patch: Value },
    Document(Value),
}

#[derive(Clone, Debug)]
pub struct PatchResult {
    pub scene: Scene,
    pub raw: RawScene,
    /// Paths the patch tried to write that a lock protected.
    pub stripped: Vec<JsonPointer>,
}

impl Scene {
    /// The document's locks, in the shape `apply_patch` wants.
    pub fn locks(&self) -> LockSet {
        self.meta.locks.iter().cloned().collect()
    }

    /// Drops `meta.locks` and `meta.origins` entries whose path no longer
    /// resolves — after a frame is deleted, say.
    pub fn prune_metadata(&mut self) {
        let Ok(document) = serde_json::to_value(&*self) else {
            return;
        };
        let resolves = |path: &JsonPointer| document.pointer(path.as_str()).is_some();

        self.meta.locks.retain(&resolves);
        self.meta.origins.retain(|path, _| resolves(path));
    }
}

/// Normalize, strip locked paths, merge onto the untyped document, re-parse,
/// re-validate.
///
/// On a fatal outcome the caller's pre-patch scene is untouched — this function
/// never mutates `base`.
pub fn apply_patch(
    base: &RawScene,
    patch: &MergePatch,
    locks: &LockSet,
    catalog: &DeviceCatalog,
) -> Outcome<PatchResult> {
    let (payload, prefix) = match patch {
        MergePatch::Document(value) => (value.clone(), root()),
        MergePatch::Frame { frame, patch } => {
            (patch.clone(), root().child("frames").child(frame.to_string()))
        }
    };

    let mut stripped = Vec::new();
    let permitted = strip_locked(&payload, &prefix, locks, &mut stripped);

    let mut merged = base.as_value().clone();
    match patch {
        MergePatch::Document(_) => merge(&mut merged, &permitted),
        MergePatch::Frame { frame, .. } => {
            if let Err(diagnostic) = merge_into_frame(&mut merged, *frame, &permitted) {
                return Outcome::failed(vec![diagnostic]);
            }
        }
    }

    // Stripping keys out of the patch protects a lock only where the patch is
    // an *object* all the way down to it. RFC 7386 replaces an array
    // wholesale, so a document patch carrying `frames: [...]` — which is what
    // §9.1's own example asks for, "a darker palette across the set" — walks
    // straight past every lock beneath `/frames`. Restoring from the base after
    // the merge is the rule that holds for both shapes, and it states the
    // guarantee directly: a locked path keeps the value it had.
    restore_locked(base.as_value(), &mut merged, locks, &mut stripped);

    let mut diagnostics = lock_diagnostics(&stripped);

    let outcome = crate::parse::parse_value(merged);
    diagnostics.extend(outcome.diagnostics);
    let Some((mut scene, raw)) = outcome.output else {
        return Outcome::failed(diagnostics);
    };

    let invariants = scene.check_invariants(catalog);
    let fatal = invariants.iter().any(|d| d.severity == crate::diagnostics::Severity::Error);
    diagnostics.extend(invariants);
    if fatal {
        return Outcome::failed(diagnostics);
    }

    scene.prune_metadata();
    Outcome::with(PatchResult { scene, raw, stripped }, diagnostics)
}

/// The cascade is a merge patch: a frame states only what differs from
/// `defaults`, which is exactly merge-patch semantics. Shared so the two paths
/// cannot drift.
pub(crate) fn merge_for_cascade(base: &mut Value, overlay: &Value) {
    merge(base, overlay);
}

/// RFC 7386. Objects merge key by key, `null` deletes, everything else —
/// arrays included — replaces wholesale.
fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(fields) = patch else {
        *target = patch.clone();
        return;
    };

    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let target_fields = target.as_object_mut().expect("just ensured an object");

    for (key, value) in fields {
        if value.is_null() {
            target_fields.remove(key);
        } else {
            merge(target_fields.entry(key.clone()).or_insert(Value::Null), value);
        }
    }
}

/// Applies a frame-scoped patch to one element of `frames`.
///
/// Flow E normalizes this form to `{"frames": [null, null, {…}]}`. Under strict
/// RFC 7386 that would replace the whole array with those three elements and
/// destroy the sibling frames, because 7386 has no array-index semantics. So
/// the merge is aimed at the element instead, which is what the normalization
/// was describing and leaves the rest of the array alone.
fn merge_into_frame(document: &mut Value, index: usize, patch: &Value) -> Result<(), Diagnostic> {
    let at = root().child("frames").child(index.to_string());
    let frames = document
        .get_mut("frames")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| {
            Diagnostic::error(
                root().child("frames"),
                DiagnosticCode::InvalidValue,
                "the document has no frames array to patch",
            )
        })?;

    let count = frames.len();
    let frame = frames.get_mut(index).ok_or_else(|| {
        Diagnostic::error(
            at,
            DiagnosticCode::InvalidValue,
            format!("frame {index} does not exist; the scene has {count}"),
        )
    })?;

    merge(frame, patch);
    Ok(())
}

/// Rebuilds the patch without any path a lock protects, recording what it
/// removed.
///
/// A fully stripped patch is the *empty object*, never `Value::Null`. Under
/// RFC 7386 a null patch deletes its target, so returning null when a lock
/// covers the whole target would destroy exactly what the lock exists to
/// protect. An empty object merges as a no-op, which is what a fully locked
/// patch means.
fn strip_locked(
    patch: &Value,
    at: &JsonPointer,
    locks: &LockSet,
    stripped: &mut Vec<JsonPointer>,
) -> Value {
    if locks.covers(at) {
        stripped.push(at.clone());
        return Value::Object(Map::new());
    }

    let Value::Object(fields) = patch else {
        return patch.clone();
    };

    let mut kept = Map::new();
    for (key, value) in fields {
        let child_path = at.child(key);
        if locks.covers(&child_path) {
            stripped.push(child_path);
            continue;
        }
        kept.insert(key.clone(), strip_locked(value, &child_path, locks, stripped));
    }
    Value::Object(kept)
}

/// Puts back anything a lock covers that the merge changed anyway.
///
/// Only what the base actually had: a lock on a path the document never
/// carried protects nothing, and inventing a value for it would write
/// something the author never set.
fn restore_locked(
    base: &Value,
    merged: &mut Value,
    locks: &LockSet,
    stripped: &mut Vec<JsonPointer>,
) {
    for lock in locks.paths() {
        let pointer = lock.as_str();
        let Some(before) = base.pointer(pointer) else {
            continue;
        };
        if merged.pointer(pointer) == Some(before) {
            continue;
        }
        // `pointer_mut` fails when the merge removed an ancestor — a locked
        // caption inside a frame the patch deleted. That is a lock that could
        // not be honoured rather than one that was, so it is not recorded as
        // stripped; `check_invariants` speaks for the document that results.
        if let Some(slot) = merged.pointer_mut(pointer) {
            *slot = before.clone();
            if !stripped.contains(lock) {
                stripped.push(lock.clone());
            }
        }
    }
}

fn lock_diagnostics(stripped: &[JsonPointer]) -> Vec<Diagnostic> {
    stripped
        .iter()
        .map(|path| {
            Diagnostic::warning(
                path.clone(),
                DiagnosticCode::PatchRejectedByLock,
                format!("'{path}' is locked; the patch did not change it"),
            )
            .with_hint("unlock the property to allow this edit")
        })
        .collect()
}

fn root() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{Bezel, DeviceSpec};
    use crate::values::{DeviceId, Rgba, SizePx};

    fn catalog() -> DeviceCatalog {
        let spec = DeviceSpec {
            id: DeviceId::new("test-device").unwrap(),
            label: "Test".into(),
            screen: SizePx { w: 100, h: 200 },
            bezel: Bezel { width: 4.0, color: Rgba::OPAQUE_BLACK, corner_radius: 12.0 },
            thickness: 8.0,
            cutout: None,
            buttons: Vec::new(),
            store_sizes: vec![SizePx { w: 100, h: 200 }],
        };
        DeviceCatalog::default().with_overrides(&[spec]).output.expect("catalog builds")
    }

    fn base() -> RawScene {
        RawScene::new(serde_json::json!({
            "version": 1,
            "output": { "devices": ["test-device"] },
            "frames": [
                { "caption": { "text": "first" } },
                { "caption": { "text": "second" } },
                { "caption": { "text": "third" } }
            ]
        }))
    }

    fn locks_on(paths: &[&str]) -> LockSet {
        paths.iter().map(|p| JsonPointer::new(*p).unwrap()).collect()
    }

    fn caption_of(scene: &Scene, index: usize) -> Option<String> {
        scene.frames[index].caption.as_ref().and_then(|c| c.text.clone())
    }

    #[test]
    fn a_document_patch_replaces_only_the_keys_it_names() {
        let patch = MergePatch::Document(serde_json::json!({ "meta": { "name": "renamed" } }));

        let outcome = apply_patch(&base(), &patch, &LockSet::default(), &catalog());

        let result = outcome.output.expect("a valid patch applies");
        assert_eq!(result.scene.meta.name.as_deref(), Some("renamed"));
        assert_eq!(result.scene.frames.len(), 3);
    }

    #[test]
    fn a_null_in_a_patch_deletes_the_key() {
        let with_name = RawScene::new(serde_json::json!({
            "version": 1,
            "meta": { "name": "original" },
            "output": { "devices": ["test-device"] },
            "frames": [ {} ]
        }));
        let patch = MergePatch::Document(serde_json::json!({ "meta": { "name": null } }));

        let outcome = apply_patch(&with_name, &patch, &LockSet::default(), &catalog());

        let result = outcome.output.expect("a valid patch applies");
        assert_eq!(result.scene.meta.name, None);
    }

    #[test]
    fn a_frame_scoped_patch_leaves_its_sibling_frames_intact() {
        let patch = MergePatch::Frame {
            frame: 2,
            patch: serde_json::json!({ "caption": { "text": "Summaries you trust" } }),
        };

        let outcome = apply_patch(&base(), &patch, &LockSet::default(), &catalog());

        let scene = outcome.output.expect("a valid patch applies").scene;
        assert_eq!(caption_of(&scene, 2).as_deref(), Some("Summaries you trust"));
        assert_eq!(caption_of(&scene, 0).as_deref(), Some("first"));
        assert_eq!(caption_of(&scene, 1).as_deref(), Some("second"));
    }

    #[test]
    fn patching_a_frame_that_does_not_exist_fails_without_touching_the_document() {
        let patch = MergePatch::Frame { frame: 9, patch: serde_json::json!({}) };

        let outcome = apply_patch(&base(), &patch, &LockSet::default(), &catalog());

        assert!(outcome.output.is_none());
        assert!(outcome.has_errors());
    }

    #[test]
    fn a_locked_path_is_stripped_before_the_patch_is_applied() {
        let patch = MergePatch::Frame {
            frame: 0,
            patch: serde_json::json!({ "caption": { "text": "overwritten" } }),
        };

        let outcome = apply_patch(
            &base(),
            &patch,
            &locks_on(&["/frames/0/caption/text"]),
            &catalog(),
        );

        let scene = outcome.output.expect("a stripped patch still applies").scene;
        assert_eq!(caption_of(&scene, 0).as_deref(), Some("first"));
    }

    #[test]
    fn stripped_paths_are_reported_back_to_the_caller() {
        let patch = MergePatch::Frame {
            frame: 0,
            patch: serde_json::json!({ "caption": { "text": "overwritten" } }),
        };

        let outcome = apply_patch(
            &base(),
            &patch,
            &locks_on(&["/frames/0/caption/text"]),
            &catalog(),
        );

        let stripped = outcome.output.expect("applies").stripped;
        assert_eq!(stripped, vec![JsonPointer::new("/frames/0/caption/text").unwrap()]);
    }

    #[test]
    fn a_lock_covers_everything_beneath_it() {
        let patch = MergePatch::Frame {
            frame: 0,
            patch: serde_json::json!({ "caption": { "text": "overwritten", "opacity": 0.5 } }),
        };

        let outcome =
            apply_patch(&base(), &patch, &locks_on(&["/frames/0/caption"]), &catalog());

        let result = outcome.output.expect("applies");
        assert_eq!(caption_of(&result.scene, 0).as_deref(), Some("first"));
        assert_eq!(result.stripped.len(), 1);
    }

    #[test]
    fn a_stripped_path_warns_rather_than_failing() {
        let patch = MergePatch::Frame {
            frame: 0,
            patch: serde_json::json!({ "caption": { "text": "overwritten" } }),
        };

        let outcome = apply_patch(
            &base(),
            &patch,
            &locks_on(&["/frames/0/caption/text"]),
            &catalog(),
        );

        assert!(!outcome.has_errors());
        assert_eq!(outcome.diagnostics[0].code, DiagnosticCode::PatchRejectedByLock);
    }

    /// Regression: a lock covering the whole patch target used to strip the
    /// patch down to `Value::Null`, which merge-patch reads as *delete* — so
    /// locking a frame and patching it destroyed the frame and failed the
    /// re-parse. A fully stripped patch is an empty object, i.e. a no-op.
    #[test]
    fn a_lock_covering_the_whole_patch_target_leaves_the_frame_untouched() {
        let patch = MergePatch::Frame {
            frame: 0,
            patch: serde_json::json!({ "caption": { "text": "overwritten" } }),
        };

        let outcome = apply_patch(&base(), &patch, &locks_on(&["/frames/0"]), &catalog());

        let result = outcome.output.expect("a fully locked patch is a no-op, not a failure");
        assert_eq!(caption_of(&result.scene, 0).as_deref(), Some("first"));
        assert_eq!(result.scene.frames.len(), 3);
    }

    #[test]
    fn a_lock_covering_the_whole_patch_target_warns_rather_than_failing() {
        let patch = MergePatch::Frame {
            frame: 0,
            patch: serde_json::json!({ "caption": { "text": "overwritten" } }),
        };

        let outcome = apply_patch(&base(), &patch, &locks_on(&["/frames/0"]), &catalog());

        assert!(!outcome.has_errors());
        assert_eq!(outcome.diagnostics[0].code, DiagnosticCode::PatchRejectedByLock);
        assert_eq!(
            outcome.output.expect("applies").stripped,
            vec![JsonPointer::new("/frames/0").unwrap()]
        );
    }

    #[test]
    fn a_lock_on_the_document_root_makes_every_patch_a_no_op() {
        let patch = MergePatch::Document(serde_json::json!({ "meta": { "name": "renamed" } }));

        let outcome = apply_patch(&base(), &patch, &locks_on(&[""]), &catalog());

        let result = outcome.output.expect("a fully locked patch is a no-op, not a failure");
        assert_eq!(result.scene.meta.name, None);
        assert_eq!(result.scene.frames.len(), 3);
    }

    #[test]
    fn a_patch_that_breaks_an_invariant_is_rejected() {
        let patch = MergePatch::Document(serde_json::json!({ "version": 99 }));

        let outcome = apply_patch(&base(), &patch, &LockSet::default(), &catalog());

        assert!(outcome.output.is_none(), "the pre-patch scene must survive");
        assert!(outcome.has_errors());
    }

    #[test]
    fn the_frame_convenience_form_parses_ahead_of_the_document_form() {
        let patch: MergePatch =
            serde_json::from_str(r#"{ "frame": 2, "patch": { "caption": { "text": "x" } } }"#)
                .unwrap();

        assert!(matches!(patch, MergePatch::Frame { frame: 2, .. }));
    }

    #[test]
    fn locks_covering_a_deleted_frame_are_pruned() {
        let mut scene: Scene = serde_json::from_value(serde_json::json!({
            "version": 1,
            "meta": { "locks": ["/frames/0/caption", "/frames/7/caption"] },
            "output": { "devices": ["test-device"] },
            "frames": [ { "caption": { "text": "only" } } ]
        }))
        .unwrap();

        scene.prune_metadata();

        let remaining: Vec<&str> = scene.meta.locks.iter().map(|p| p.as_str()).collect();
        assert_eq!(remaining, vec!["/frames/0/caption"]);
    }

    /// §9.1: "Hand-tune frame 2, then ask for a darker palette across the set,
    /// and frame 2's locked values survive."
    ///
    /// Regression. Locks were enforced by stripping keys out of the *patch*,
    /// which only reaches a locked path when the patch is an object all the way
    /// down to it. RFC 7386 replaces an array wholesale, so a document patch
    /// carrying `frames: [...]` — the literal shape of "across the set" —
    /// walked past every lock beneath `/frames` and rewrote them. Invisible
    /// until Phase 6, because the editor patches one path at a time and the
    /// `{"frame": n}` convenience form targets the element.
    #[test]
    fn a_lock_survives_a_patch_that_replaces_the_whole_frames_array() {
        let locks: LockSet =
            [JsonPointer::new("/frames/1/caption/text").expect("a pointer")].into_iter().collect();
        let patch = MergePatch::Document(serde_json::json!({
            "frames": [
                { "caption": { "text": "changed" } },
                { "caption": { "text": "should not land" } },
            ],
        }));

        let outcome = apply_patch(&base(), &patch, &locks, &catalog());

        let result = outcome.output.expect("the patch applies");
        let captions: Vec<&str> = result
            .scene
            .frames
            .iter()
            .map(|frame| {
                frame.caption.as_ref().and_then(|caption| caption.text.as_deref()).unwrap_or("")
            })
            .collect();
        assert_eq!(captions[0], "changed", "an unlocked frame still takes the patch");
        assert_eq!(captions[1], "second", "the locked caption keeps the value it had");
        assert_eq!(
            result.stripped,
            vec![JsonPointer::new("/frames/1/caption/text").expect("a pointer")],
            "and the caller is told which lock refused it"
        );
    }

    /// A lock on something the document never carried protects nothing — and
    /// must not invent a value to protect.
    #[test]
    fn a_lock_on_an_absent_path_neither_restores_nor_reports() {
        let locks: LockSet =
            [JsonPointer::new("/frames/0/subcaption/text").expect("a pointer")].into_iter().collect();
        let patch = MergePatch::Document(serde_json::json!({
            "frames": [{ "subcaption": { "text": "new" } }, {}],
        }));

        let outcome = apply_patch(&base(), &patch, &locks, &catalog());

        let result = outcome.output.expect("the patch applies");
        assert!(result.stripped.is_empty(), "nothing was there to keep");
        assert_eq!(
            result.scene.frames[0]
                .subcaption
                .as_ref()
                .and_then(|block| block.text.as_deref()),
            Some("new"),
        );
    }
}
