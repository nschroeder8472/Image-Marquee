//! The template catalog — the starting points §12's Phase 7 calls a gallery.
//!
//! Embedded as JSON and deserialized through the same `serde` types as the
//! scene, exactly as [`crate::devices`] is, so a new template or a user-supplied
//! one lands without a rebuild (constraint #7).
//!
//! A template is a **style cycle**, not a fixed set of frames: the frame count
//! comes from the project's screenshots and the cycle repeats to cover them.
//! §9.2's `draft_scene` already hardcoded that rule; this generalizes it rather
//! than inventing a second convention.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::diagnostics::{Diagnostic, DiagnosticCode, Outcome};
use crate::scene::Scene;
use crate::values::{AssetRef, JsonPointer, TemplateId};

const BUNDLED_TEMPLATES: &str = include_str!("../templates.json");

/// A bundled starting point: a scene document, plus what a picker shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Template {
    /// Stable identifier, e.g. `aurora`.
    pub id: TemplateId,
    /// Human-facing name.
    pub name: String,
    pub description: String,
    /// SPDX identifier. `CC0-1.0` for everything bundled (§13.5), so shipping a
    /// commercial app from one needs no thought — which only holds if the
    /// answer travels with the template rather than sitting in a LICENSE file
    /// the picker cannot show.
    pub license: String,
    /// The document, before screenshots are wired in.
    document: Value,
}

impl Template {
    /// How many frames the cycle carries.
    ///
    /// Derived rather than stored: a count written beside the document it
    /// counts is a second source of truth, and the two disagree the first time
    /// someone edits one of them.
    pub fn frames(&self) -> usize {
        self.document.get("frames").and_then(Value::as_array).map_or(0, Vec::len)
    }

    /// The document this template produces for a project.
    ///
    /// `screenshots` sets the frame count — the cycle repeats to cover them, so
    /// seven screenshots through a two-frame template produce seven frames. An
    /// empty list leaves the cycle as authored, which is what the gallery
    /// previews for a project that has not dropped anything in yet.
    ///
    /// `current` is what §8.5 requires: *"locked properties survive template
    /// swaps"*. Every locked path that still resolves keeps its value and its
    /// origin; the rest are reported in [`Applied::locks_dropped`] rather than
    /// disappearing.
    pub fn apply(&self, screenshots: &[AssetRef], current: Option<&Scene>) -> Outcome<Applied> {
        let Some(cycle) = self.document.get("frames").and_then(Value::as_array) else {
            return Outcome::failed(vec![self.malformed("it declares no 'frames'")]);
        };
        if cycle.is_empty() {
            return Outcome::failed(vec![self.malformed("its 'frames' list is empty")]);
        }

        let mut scene = self.document.clone();
        if !screenshots.is_empty() {
            scene["frames"] = Value::Array(wire(cycle, screenshots));
        }

        let (locks_kept, locks_dropped) = match current {
            Some(current) => carry_locks(current, &mut scene),
            None => (Vec::new(), Vec::new()),
        };

        Outcome::ok(Applied { scene, locks_kept, locks_dropped })
    }

    fn malformed(&self, why: &str) -> Diagnostic {
        Diagnostic::error(
            root(),
            DiagnosticCode::InvalidValue,
            format!("template '{}' cannot be applied: {why}", self.id),
        )
        .with_hint("a bundled template is a build defect; a template in /data/templates is editable")
    }
}

/// What applying a template produced, beyond the document.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Applied {
    pub scene: Value,
    /// Locked paths whose values were carried across.
    pub locks_kept: Vec<JsonPointer>,
    /// Locked paths that no longer resolve in the new document, so the lock
    /// went with them. Reported rather than dropped in silence: a lock that
    /// vanishes is worse than a swap that refuses.
    pub locks_dropped: Vec<JsonPointer>,
}

/// A read-only registry of templates, ordered by id so iteration is
/// deterministic.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TemplateCatalog {
    templates: BTreeMap<TemplateId, Template>,
}

impl TemplateCatalog {
    /// The catalog compiled into the binary.
    ///
    /// # Panics
    /// If `templates.json` is malformed. That file ships with the binary, so a
    /// failure here is a build defect rather than a runtime condition — the
    /// same argument, and the same behaviour, as [`crate::devices`].
    pub fn bundled() -> Self {
        let templates: Vec<Template> =
            serde_json::from_str(BUNDLED_TEMPLATES).expect("bundled templates.json must be valid");
        Self::from_templates(templates)
    }

    /// Adds or replaces templates from `/data/templates/*.json`. A later
    /// template with the same id wins, which is what makes a user override an
    /// override.
    pub fn with_overrides(mut self, extra: &[Template]) -> Outcome<Self> {
        let mut diagnostics = Vec::new();

        for template in extra {
            if self.templates.contains_key(&template.id) {
                diagnostics.push(
                    Diagnostic::warning(
                        // The catalog is not part of the scene, so there is no
                        // document path to point at, and inventing one would
                        // break §9.2's promise that every pointer navigates the
                        // document.
                        root(),
                        DiagnosticCode::InvalidValue,
                        format!("template '{}' replaces a bundled definition", template.id),
                    )
                    .with_hint("rename the id to add a template rather than replace one"),
                );
            }
            self.templates.insert(template.id.clone(), template.clone());
        }

        Outcome::with(self, diagnostics)
    }

    pub fn get(&self, id: &TemplateId) -> Option<&Template> {
        self.templates.get(id)
    }

    /// Every template, ordered by id — what the gallery and `list_templates`
    /// both walk.
    pub fn all(&self) -> impl Iterator<Item = &Template> {
        self.templates.values()
    }

    pub fn is_empty(&self) -> bool {
        self.templates.is_empty()
    }

    fn from_templates(templates: impl IntoIterator<Item = Template>) -> Self {
        let templates =
            templates.into_iter().map(|template| (template.id.clone(), template)).collect();
        Self { templates }
    }
}

/// One frame per screenshot, styled by the cycle it lands on.
fn wire(cycle: &[Value], screenshots: &[AssetRef]) -> Vec<Value> {
    screenshots
        .iter()
        .enumerate()
        .map(|(index, screenshot)| {
            let mut frame = cycle[index % cycle.len()].clone();
            if !frame.is_object() {
                frame = Value::Object(Map::new());
            }
            frame["device"] = match frame.get("device") {
                Some(Value::Object(device)) => {
                    let mut device = device.clone();
                    device.insert("source".into(), Value::String(screenshot.as_str().into()));
                    Value::Object(device)
                }
                _ => serde_json::json!({ "source": screenshot.as_str() }),
            };
            frame
        })
        .collect()
}

/// Carries the locked values, locks and origins of `current` into `scene`.
///
/// A sibling of `patch::restore_locked` rather than a caller of it, because the
/// two report different things: a patch says which edits a lock *prevented*,
/// while a swap says what it *carried* and what it *lost*. Both walk the same
/// `serde_json` pointers to do it.
///
/// An origin survives only where its lock did. Everywhere else the value now
/// comes from the template, so a retained origin would put §8.2's revert arrow
/// on a value nothing ever expanded — a note explaining a substitution that did
/// not happen.
fn carry_locks(current: &Scene, scene: &mut Value) -> (Vec<JsonPointer>, Vec<JsonPointer>) {
    let Ok(base) = serde_json::to_value(current) else {
        return (Vec::new(), Vec::new());
    };
    let locks = current.locks();
    let (mut kept, mut dropped) = (Vec::new(), Vec::new());

    for lock in locks.paths() {
        // A lock the old document never carried was protecting nothing, and
        // inventing a value for it would write something the author never set —
        // the same rule `patch::restore_locked` follows.
        let Some(held) = base.pointer(lock.as_str()) else {
            dropped.push(lock.clone());
            continue;
        };

        if write_at(scene, lock, held.clone()) {
            kept.push(lock.clone());
        } else {
            dropped.push(lock.clone());
        }
    }

    write_metadata(current, scene, &kept);
    (kept, dropped)
}

/// Writes `value` at `pointer`, creating the objects along the way.
///
/// `pointer_mut` alone is not enough, and the difference is the whole of §8.5:
/// a user pins `/frames/0/device/pose` on a document that states the pose per
/// frame, then swaps to a template that states it in `defaults`. The slot is
/// absent from the new document but the *frame* is there and the cascade fills
/// it — so the lock survives, and refusing it would silently unpin a property
/// the user deliberately held.
///
/// Returns `false` where the container itself is gone: a missing array index is
/// a frame the new document does not have (`/frames/6` under a two-frame
/// template), and a token addressing a non-object is a slot whose shape
/// changed. Both are locks that cannot be honoured, and both are reported.
fn write_at(scene: &mut Value, pointer: &JsonPointer, value: Value) -> bool {
    let mut tokens = decode(pointer).into_iter().peekable();
    let mut cursor = scene;

    while let Some(token) = tokens.next() {
        let last = tokens.peek().is_none();

        match cursor {
            Value::Object(map) => {
                if last {
                    map.insert(token, value);
                    return true;
                }
                cursor = map.entry(token).or_insert_with(|| Value::Object(Map::new()));
            }
            Value::Array(items) => {
                let Ok(index) = token.parse::<usize>() else {
                    return false;
                };
                let Some(item) = items.get_mut(index) else {
                    return false;
                };
                if last {
                    *item = value;
                    return true;
                }
                cursor = item;
            }
            _ => return false,
        }
    }

    // The root pointer, which addresses the whole document. Nothing locks it.
    false
}

/// RFC 6901 reference tokens, unescaped.
fn decode(pointer: &JsonPointer) -> Vec<String> {
    pointer
        .as_str()
        .split('/')
        .skip(1)
        .map(|token| token.replace("~1", "/").replace("~0", "~"))
        .collect()
}

/// Puts the surviving locks and their origins into the new document's `meta`.
///
/// Already pruned by construction — only kept pointers are written — so
/// `Scene::prune_metadata` has nothing left to remove.
fn write_metadata(current: &Scene, scene: &mut Value, kept: &[JsonPointer]) {
    if kept.is_empty() {
        return;
    }

    let origins: Map<String, Value> = kept
        .iter()
        .filter_map(|path| {
            let origin = current.meta.origins.get(path)?;
            Some((path.as_str().to_owned(), serde_json::to_value(origin).ok()?))
        })
        .collect();

    let meta = scene
        .as_object_mut()
        .expect("a template document is an object")
        .entry("meta")
        .or_insert_with(|| Value::Object(Map::new()));
    if !meta.is_object() {
        *meta = Value::Object(Map::new());
    }

    meta["locks"] =
        Value::Array(kept.iter().map(|path| Value::String(path.as_str().into())).collect());
    if !origins.is_empty() {
        meta["origins"] = Value::Object(origins);
    }
}

fn root() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceCatalog;
    use crate::parse::parse_value;

    fn shot(path: &str) -> AssetRef {
        AssetRef::new(path).expect("fixture should be a valid asset path")
    }

    fn id(raw: &str) -> TemplateId {
        TemplateId::new(raw).expect("fixture should be a valid template id")
    }

    fn aurora() -> Template {
        TemplateCatalog::bundled().get(&id("aurora")).expect("aurora ships").clone()
    }

    fn scene_from(json: serde_json::Value) -> Scene {
        parse_value(json).output.expect("fixture should parse into a scene").0
    }

    #[test]
    fn the_bundled_catalog_parses_and_is_not_empty() {
        let catalog = TemplateCatalog::bundled();

        assert!(!catalog.is_empty(), "the binary must ship with at least one template");
    }

    #[test]
    fn every_bundled_template_is_cc0() {
        let catalog = TemplateCatalog::bundled();

        let other: Vec<_> = catalog
            .all()
            .filter(|template| template.license != "CC0-1.0")
            .map(|template| template.id.to_string())
            .collect();
        assert!(other.is_empty(), "§13.5 requires CC0 for bundled templates: {other:?}");
    }

    #[test]
    fn every_bundled_template_produces_a_document_that_parses() {
        // Walks the list rather than checking one: a template added without a
        // test is exactly the one that ships broken.
        for template in TemplateCatalog::bundled().all() {
            let applied = template
                .apply(&[shot("shots/01.png")], None)
                .output
                .unwrap_or_else(|| panic!("'{}' should apply", template.id));

            let parsed = parse_value(applied.scene);
            assert!(
                parsed.output.is_some(),
                "'{}' produced a document that does not parse: {:?}",
                template.id,
                parsed.diagnostics
            );
        }
    }

    #[test]
    fn every_bundled_template_survives_its_own_invariant_check() {
        let catalog = DeviceCatalog::bundled();

        for template in TemplateCatalog::bundled().all() {
            let applied = template.apply(&[shot("shots/01.png")], None).output.expect("applies");
            let scene = parse_value(applied.scene).output.expect("parses").0;

            let errors: Vec<_> = scene
                .check_invariants(&catalog)
                .into_iter()
                .filter(|diagnostic| diagnostic.severity == crate::diagnostics::Severity::Error)
                .collect();
            assert!(errors.is_empty(), "'{}' is not renderable: {errors:?}", template.id);
        }
    }

    #[test]
    fn one_frame_is_produced_per_screenshot() {
        let template = aurora();

        let applied = template
            .apply(&[shot("a.png"), shot("b.png"), shot("c.png")], None)
            .output
            .expect("applies");

        let frames = applied.scene["frames"].as_array().expect("frames");
        assert_eq!(frames.len(), 3);
    }

    #[test]
    fn the_style_cycle_repeats_to_cover_the_screenshots() {
        let template = aurora();

        let applied =
            template.apply(&[shot("a.png"), shot("b.png"), shot("c.png")], None).output.expect("applies");

        let frames = applied.scene["frames"].as_array().expect("frames");
        assert_eq!(
            frames[0].get("layout"),
            frames[2].get("layout"),
            "frame 2 must reuse the cycle's first style"
        );
        assert_ne!(frames[0].get("layout"), frames[1].get("layout"), "the cycle must alternate");
    }

    #[test]
    fn each_frame_carries_its_own_screenshot() {
        let template = aurora();

        let applied = template.apply(&[shot("a.png"), shot("b.png")], None).output.expect("applies");

        let frames = applied.scene["frames"].as_array().expect("frames");
        assert_eq!(frames[0]["device"]["source"], Value::String("a.png".into()));
        assert_eq!(frames[1]["device"]["source"], Value::String("b.png".into()));
    }

    #[test]
    fn wiring_a_screenshot_keeps_the_styles_the_cycle_set_on_the_device() {
        let template = aurora();

        let applied = template.apply(&[shot("a.png")], None).output.expect("applies");

        // `aurora` sets its device styling in `defaults`, so the frame's own
        // device object must not have been replaced wholesale by the source.
        let device = &applied.scene["frames"][0]["device"];
        assert!(device.get("source").is_some(), "the screenshot must be wired in");
        assert_eq!(
            applied.scene["defaults"]["device"]["reflection"],
            Value::String("subtle".into()),
            "the template's own styling must survive wiring"
        );
    }

    #[test]
    fn a_project_with_no_screenshots_keeps_the_cycle_as_authored() {
        let template = aurora();

        let applied = template.apply(&[], None).output.expect("applies");

        let frames = applied.scene["frames"].as_array().expect("frames");
        assert_eq!(frames.len(), template.frames());
    }

    #[test]
    fn a_locked_value_survives_the_swap() {
        let current = scene_from(serde_json::json!({
            "version": 1,
            "meta": { "locks": ["/frames/0/caption/text"] },
            "output": { "devices": ["iphone-6.9"] },
            "frames": [{ "caption": { "text": "Hand-tuned" }, "device": { "source": "a.png" } }],
        }));

        let applied =
            aurora().apply(&[shot("a.png")], Some(&current)).output.expect("applies");

        assert_eq!(applied.scene["frames"][0]["caption"]["text"], Value::String("Hand-tuned".into()));
        assert_eq!(applied.locks_kept.len(), 1);
    }

    #[test]
    fn a_carried_lock_is_still_locked_in_the_new_document() {
        let current = scene_from(serde_json::json!({
            "version": 1,
            "meta": { "locks": ["/frames/0/caption/text"] },
            "output": { "devices": ["iphone-6.9"] },
            "frames": [{ "caption": { "text": "Hand-tuned" }, "device": { "source": "a.png" } }],
        }));

        let applied = aurora().apply(&[shot("a.png")], Some(&current)).output.expect("applies");

        let scene = parse_value(applied.scene).output.expect("parses").0;
        assert!(
            scene.locks().covers(&JsonPointer::new("/frames/0/caption/text").expect("a pointer")),
            "a lock that survived must still be a lock, or the next swap loses it"
        );
    }

    #[test]
    fn a_lock_the_new_document_cannot_hold_is_reported_rather_than_dropped_silently() {
        // Locked on frame 6 of a seven-frame project, swapped onto two frames.
        let current = scene_from(serde_json::json!({
            "version": 1,
            "meta": { "locks": ["/frames/6/caption/text"] },
            "output": { "devices": ["iphone-6.9"] },
            "frames": (0..7)
                .map(|index| serde_json::json!({
                    "caption": { "text": format!("Frame {index}") },
                    "device": { "source": "a.png" },
                }))
                .collect::<Vec<_>>(),
        }));

        let applied =
            aurora().apply(&[shot("a.png"), shot("b.png")], Some(&current)).output.expect("applies");

        assert_eq!(
            applied.locks_dropped,
            vec![JsonPointer::new("/frames/6/caption/text").expect("a pointer")]
        );
        assert!(applied.locks_kept.is_empty());
    }

    #[test]
    fn an_origin_survives_only_where_its_lock_did() {
        let current = scene_from(serde_json::json!({
            "version": 1,
            "meta": {
                "locks": ["/frames/0/device/pose"],
                "origins": {
                    "/frames/0/device/pose": { "preset": "iso-left" },
                    "/frames/1/device/pose": { "preset": "tilt-right" },
                },
            },
            "output": { "devices": ["iphone-6.9"] },
            "frames": [
                { "device": { "source": "a.png", "pose": { "rotateY": -22.0, "rotateX": 6.0, "rotateZ": 0.0, "focal": 2000.0 } } },
                { "device": { "source": "b.png", "pose": { "rotateY": 14.0, "rotateX": 4.0, "rotateZ": 0.0, "focal": 2000.0 } } },
            ],
        }));

        let applied =
            aurora().apply(&[shot("a.png"), shot("b.png")], Some(&current)).output.expect("applies");

        let origins = applied.scene["meta"]["origins"].as_object().expect("origins");
        assert!(origins.contains_key("/frames/0/device/pose"), "a carried lock keeps its origin");
        assert!(
            !origins.contains_key("/frames/1/device/pose"),
            "an unlocked path now holds the template's value, so its origin would explain nothing"
        );
    }

    #[test]
    fn a_lock_survives_onto_a_template_that_states_the_property_in_defaults() {
        // The user pinned a per-frame pose; `aurora` states poses in
        // `defaults`, so the slot does not exist in the new document — but the
        // frame does, and §8.5 says the lock survives a swap.
        let current = scene_from(serde_json::json!({
            "version": 1,
            "meta": { "locks": ["/frames/0/device/pose"] },
            "output": { "devices": ["iphone-6.9"] },
            "frames": [{ "device": { "source": "a.png", "pose": "tilt-right" } }],
        }));

        let applied = aurora().apply(&[shot("a.png")], Some(&current)).output.expect("applies");

        assert_eq!(
            applied.scene["frames"][0]["device"]["pose"],
            Value::String("tilt-right".into())
        );
        assert!(applied.locks_dropped.is_empty(), "the frame is still there, so the lock is");
    }

    #[test]
    fn carrying_a_lock_does_not_disturb_its_siblings() {
        let current = scene_from(serde_json::json!({
            "version": 1,
            "meta": { "locks": ["/frames/0/device/scale"] },
            "output": { "devices": ["iphone-6.9"] },
            "frames": [{ "device": { "source": "a.png", "scale": 1.4 } }],
        }));

        let applied = aurora().apply(&[shot("a.png")], Some(&current)).output.expect("applies");

        let device = &applied.scene["frames"][0]["device"];
        // Compared approximately: the carried value comes back through the
        // typed `Scene`, so it carries `f32` precision like every other float
        // the document round-trips. Not specific to locks.
        let scale = device["scale"].as_f64().expect("a number");
        assert!((scale - 1.4).abs() < 1e-6, "the locked value must survive, got {scale}");
        assert_eq!(device["source"], Value::String("a.png".into()), "wiring must survive the carry");
    }

    #[test]
    fn a_document_with_no_locks_gains_no_meta_locks_key() {
        let current = scene_from(serde_json::json!({
            "version": 1,
            "output": { "devices": ["iphone-6.9"] },
            "frames": [{ "device": { "source": "a.png" } }],
        }));

        let applied = aurora().apply(&[shot("a.png")], Some(&current)).output.expect("applies");

        assert!(
            applied.scene.pointer("/meta/locks").is_none(),
            "an empty lock set must not be written: {}",
            applied.scene
        );
    }

    #[test]
    fn a_template_with_no_frames_cannot_be_applied() {
        let template = Template {
            id: id("broken"),
            name: "Broken".into(),
            description: String::new(),
            license: "CC0-1.0".into(),
            document: serde_json::json!({ "version": 1 }),
        };

        let applied = template.apply(&[shot("a.png")], None);

        assert!(applied.output.is_none(), "a template with no cycle produces nothing");
        assert!(applied.has_errors());
    }

    #[test]
    fn a_user_template_replacing_a_bundled_id_is_reported() {
        let replacement = Template {
            id: id("aurora"),
            name: "Mine".into(),
            description: String::new(),
            license: "CC0-1.0".into(),
            document: serde_json::json!({ "version": 1, "frames": [{}] }),
        };

        let catalog = TemplateCatalog::bundled().with_overrides(&[replacement]);

        assert_eq!(catalog.diagnostics.len(), 1);
        let replaced = catalog.output.expect("a catalog");
        assert_eq!(replaced.get(&id("aurora")).expect("replaced").name, "Mine");
    }

    #[test]
    fn templates_are_returned_in_a_stable_order() {
        let catalog = TemplateCatalog::bundled();

        let first: Vec<_> = catalog.all().map(|template| template.id.to_string()).collect();
        let second: Vec<_> = catalog.all().map(|template| template.id.to_string()).collect();

        assert_eq!(first, second);
        assert!(first.windows(2).all(|pair| pair[0] <= pair[1]), "ordered by id: {first:?}");
    }

    #[test]
    fn the_frame_count_is_read_from_the_document_it_describes() {
        let template = aurora();

        let frames = template.frames();

        assert_eq!(frames, template.document["frames"].as_array().expect("frames").len());
    }
}
