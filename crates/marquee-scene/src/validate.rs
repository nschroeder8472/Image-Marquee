//! Document invariants and store-compliance rules.
//!
//! Two checks with different jobs. `check_invariants` asks whether the document
//! is internally coherent — right version, devices that exist, tokens that
//! resolve. `check_compliance` asks whether what it describes could be accepted
//! by the store (§5.5). Both return diagnostics rather than failing: the editor
//! shows them, the CLI turns errors into an exit code.

use std::borrow::Cow;
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::devices::DeviceCatalog;
use crate::diagnostics::{Diagnostic, DiagnosticCode};
use crate::scene::Scene;
use crate::values::{JsonPointer, Rgb, SchemaVersion, SizePx, TokenName};

/// Beyond this, a set is unwieldy and most stores stop showing them (§5.5).
///
/// Public because it bounds more than validation: a renderer sizing a cache
/// wants the largest filmstrip that can exist, and deriving that from a second
/// copy of the number is how the two would eventually disagree.
pub const MAX_FRAMES: usize = 10;

/// What an encoded PNG must satisfy before it is written.
#[derive(Clone, Debug, PartialEq)]
pub struct ComplianceProfile {
    pub expect: SizePx,
    pub flatten: FlattenPolicy,
    pub bit_depth: BitDepth,
    pub interlace: bool,
}

impl ComplianceProfile {
    /// The store's rules: exact dimensions, alpha flattened, 8-bit,
    /// non-interlaced.
    pub fn for_size(expect: SizePx) -> Self {
        Self {
            expect,
            flatten: FlattenPolicy::Onto(Rgb::WHITE),
            bit_depth: BitDepth::Eight,
            interlace: false,
        }
    }
}

/// How the alpha channel is removed. The backdrop is explicit rather than
/// implied — leaving it to the rasterizer's default would make export output
/// depend on a library choice, which constraint #3 forbids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlattenPolicy {
    Onto(Rgb),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BitDepth {
    #[default]
    Eight,
}

impl Scene {
    /// Whether this document holds together: a version this build understands,
    /// devices the catalog knows, tokens the theme defines, at least one frame.
    pub fn check_invariants(&self, catalog: &DeviceCatalog) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();

        self.check_version(&mut diagnostics);
        self.check_frames_present(&mut diagnostics);
        self.check_devices_resolve(catalog, &mut diagnostics);

        // Serialized once for both walkers. This runs on every preview, and
        // two full serializations of the document per frame is a cost on the
        // one path §3.2 budgets at 16.7 ms.
        if let Ok(document) = serde_json::to_value(self) {
            self.check_tokens_resolve(&document, &mut diagnostics);
            check_ranges(&document, &mut diagnostics);
        }

        diagnostics
    }

    fn check_version(&self, into: &mut Vec<Diagnostic>) {
        if self.version != SchemaVersion::CURRENT {
            into.push(
                Diagnostic::error(
                    root().child("version"),
                    DiagnosticCode::UnsupportedVersion,
                    format!(
                        "schema version {} is not supported; this build understands {}",
                        self.version.0,
                        SchemaVersion::CURRENT.0
                    ),
                )
                .with_hint("upgrade marquee, or migrate the document"),
            );
        }
    }

    fn check_frames_present(&self, into: &mut Vec<Diagnostic>) {
        if self.frames.is_empty() {
            into.push(Diagnostic::error(
                root().child("frames"),
                DiagnosticCode::FrameCountExceeded { count: 0 },
                "a scene needs at least one frame",
            ));
        }
    }

    fn check_devices_resolve(&self, catalog: &DeviceCatalog, into: &mut Vec<Diagnostic>) {
        let at = root().child("output").child("devices");

        if self.output.devices.is_empty() {
            into.push(
                Diagnostic::error(
                    at.clone(),
                    DiagnosticCode::UnknownDevice,
                    "no output devices declared, so there is nothing to render",
                )
                .with_hint("add a device id — `marquee devices` lists them"),
            );
            return;
        }

        for (index, id) in self.output.devices.iter().enumerate() {
            if !catalog.contains(id) {
                into.push(
                    Diagnostic::error(
                        at.child(index.to_string()),
                        DiagnosticCode::UnknownDevice,
                        format!("'{id}' is not a device this build knows"),
                    )
                    .with_hint("run `marquee devices` for the catalog"),
                );
            }
        }
    }

    /// Finds every `@token` reference anywhere in the document and checks that
    /// the theme defines it.
    ///
    /// Walks the serialized form rather than the typed tree. A typed walk would
    /// have to visit each of the ~30 places a `ColorRef` or `FontRef` can
    /// appear, and would silently stop covering the schema the first time a
    /// field was added and the walker was not updated — the same decay the
    /// inspector's coverage check exists to prevent.
    ///
    /// The cost is that a font token used where a colour belongs passes here.
    /// Resolution catches that, because it is the stage that knows which kind
    /// each slot wants.
    fn check_tokens_resolve(&self, document: &Value, into: &mut Vec<Diagnostic>) {
        let defined = |name: &TokenName| {
            self.theme.palette.contains_key(name) || self.theme.fonts.contains_key(name)
        };

        for (path, name) in token_references(document, &root()) {
            if !defined(&name) {
                into.push(
                    Diagnostic::error(
                        path,
                        DiagnosticCode::UnresolvedToken,
                        format!("'@{name}' is not defined in theme.palette or theme.fonts"),
                    )
                    .with_hint(format!("add '{name}' to theme.palette, or use a literal value")),
                );
            }
        }
    }
}

/// How many `$ref` and optionality layers one slot may be wrapped in.
const MAX_SCHEMA_UNWRAP: usize = 8;

/// The published schema, built once.
///
/// `check_invariants` runs on every preview, and `schema_for!` is not cheap —
/// rebuilding it per frame would spend the §3.2 budget describing the document
/// instead of drawing it.
fn schema_document() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::to_value(Scene::json_schema()).unwrap_or(Value::Null))
}

/// Reports every number the document holds outside the bounds its slot declares.
///
/// Walks the document against the *schema* rather than over the typed tree, for
/// the same reason `check_tokens_resolve` walks the serialized form: a typed
/// check would have to name each bounded field, and would stop covering the
/// schema the first time someone added a bound without also editing this file.
/// Reading the bounds from the schema makes the annotation itself the check —
/// and the inspector's slider reads that same annotation, so a value this
/// rejects is one the slider could never have produced.
fn check_ranges(document: &Value, into: &mut Vec<Diagnostic>) {
    let schema = schema_document();

    for found in out_of_range(document, schema, schema, &root(), 0) {
        into.push(
            Diagnostic::warning(
                found.at,
                DiagnosticCode::ValueOutOfRange { min: found.min, max: found.max },
                format!("{} is outside the range {}…{}", found.value, found.min, found.max),
            )
            .with_hint(format!("use a value between {} and {}", found.min, found.max)),
        );
    }
}

/// One number outside its declared bounds, and where it is.
struct OutOfRange {
    at: JsonPointer,
    value: f64,
    min: f64,
    max: f64,
}

fn out_of_range(
    value: &Value,
    schema: &Value,
    root_schema: &Value,
    at: &JsonPointer,
    depth: usize,
) -> Vec<OutOfRange> {
    if depth > MAX_SCHEMA_UNWRAP {
        return Vec::new();
    }
    let schema = dereferenced(schema, root_schema);
    let schema = schema.as_ref();

    if let Some(branches) = union_branches(schema) {
        return match chosen(&branches, value, root_schema) {
            Some(branch) => out_of_range(value, branch.as_ref(), root_schema, at, depth + 1),
            None => Vec::new(),
        };
    }

    match value {
        Value::Number(number) => bounds_broken(number.as_f64(), schema, at),
        Value::Object(fields) => fields
            .iter()
            .filter_map(|(key, child)| Some((key, child, member_schema(schema, key)?)))
            .flat_map(|(key, child, child_schema)| {
                out_of_range(child, child_schema, root_schema, &at.child(key), depth + 1)
            })
            .collect(),
        Value::Array(items) => schema
            .get("items")
            .map(|item_schema| {
                items
                    .iter()
                    .enumerate()
                    .flat_map(|(index, child)| {
                        out_of_range(
                            child,
                            item_schema,
                            root_schema,
                            &at.child(index.to_string()),
                            depth + 1,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn bounds_broken(value: Option<f64>, schema: &Value, at: &JsonPointer) -> Vec<OutOfRange> {
    let (Some(value), Some(min), Some(max)) = (
        value,
        schema.get("minimum").and_then(Value::as_f64),
        schema.get("maximum").and_then(Value::as_f64),
    ) else {
        return Vec::new();
    };

    if value < min || value > max {
        vec![OutOfRange { at: at.clone(), value, min, max }]
    } else {
        Vec::new()
    }
}

/// Follows a `$ref`, keeping the keywords declared beside it.
///
/// The siblings are the point: a bound on a newtype field is written next to
/// the reference rather than inside the definition, because the definition is
/// shared — `Degrees` is a tilt here and a gradient angle there.
///
/// Borrows unless there is something to merge. Most nodes carry no `$ref` at
/// all, and this is called at every node of every document on the preview path
/// — cloning each subtree on the way past cost 23× the whole check.
fn dereferenced<'a>(schema: &'a Value, root_schema: &'a Value) -> Cow<'a, Value> {
    let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
        return Cow::Borrowed(schema);
    };
    let Some(name) = reference.strip_prefix("#/$defs/") else {
        return Cow::Borrowed(schema);
    };
    let Some(target) = root_schema.pointer(&format!("/$defs/{name}")) else {
        return Cow::Borrowed(schema);
    };

    let siblings = schema.as_object().is_some_and(|node| node.len() > 1);
    if !siblings {
        return Cow::Borrowed(target);
    }

    let mut merged = target.clone();
    if let (Some(into), Some(from)) = (merged.as_object_mut(), schema.as_object()) {
        for (key, value) in from.iter().filter(|(key, _)| key.as_str() != "$ref") {
            into.insert(key.clone(), value.clone());
        }
    }
    Cow::Owned(merged)
}

/// The branches of a union, without the `null` arm optionality adds.
fn union_branches(schema: &Value) -> Option<Vec<&Value>> {
    let branches = schema.get("anyOf").or_else(|| schema.get("oneOf"))?.as_array()?;

    Some(
        branches
            .iter()
            .filter(|branch| branch.get("type").and_then(Value::as_str) != Some("null"))
            .collect(),
    )
}

/// Which branch of a union this value is.
///
/// A discriminated union names itself — one property with a `const` the
/// document repeats — and that is checked first, because several branches of
/// `Background` are objects and only one of them is the one in hand. Everything
/// else falls back to the JSON type, which is enough to tell a preset name from
/// the angles it expands to.
fn chosen<'a>(
    branches: &[&'a Value],
    value: &Value,
    root_schema: &'a Value,
) -> Option<Cow<'a, Value>> {
    // One branch is optionality, not a choice — `Option<Pose>` is a union of
    // one thing. Nothing to decide, and testing anyway would reject it: `Pose`
    // is itself a union, and a union is neither an object nor a string.
    if let [only] = branches {
        return Some(dereferenced(only, root_schema));
    }

    let resolved = || branches.iter().map(|branch| dereferenced(branch, root_schema));

    if let Some(fields) = value.as_object() {
        if let Some(found) = resolved().find(|branch| discriminates(branch, fields)) {
            return Some(found);
        }
    }

    resolved().find(|branch| accepts(branch, value, root_schema))
}

fn discriminates(branch: &Value, fields: &serde_json::Map<String, Value>) -> bool {
    branch
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|properties| {
            properties.iter().any(|(key, schema)| {
                schema.get("const").is_some_and(|constant| fields.get(key) == Some(constant))
            })
        })
}

fn accepts(branch: &Value, value: &Value, root_schema: &Value) -> bool {
    // A branch that is itself a union accepts whatever any of its own branches
    // does. `Shadow` is a preset or a spec, and either can sit inside another
    // union without the outer one having to know.
    if let Some(nested) = union_branches(branch) {
        return nested
            .iter()
            .any(|inner| accepts(dereferenced(inner, root_schema).as_ref(), value, root_schema));
    }

    match value {
        Value::Object(_) => {
            branch.get("properties").is_some() || branch.get("additionalProperties").is_some()
        }
        Value::Array(_) => declares(branch, "array"),
        Value::Number(_) => declares(branch, "number") || declares(branch, "integer"),
        Value::String(_) => declares(branch, "string"),
        Value::Bool(_) => declares(branch, "boolean"),
        Value::Null => false,
    }
}

/// Whether a schema node declares a type, spelled either way `schemars` writes
/// it — a bare string, or a list when the slot is optional.
fn declares(schema: &Value, wanted: &str) -> bool {
    match schema.get("type") {
        Some(Value::String(name)) => name == wanted,
        Some(Value::Array(names)) => names.iter().any(|name| name.as_str() == Some(wanted)),
        _ => false,
    }
}

/// The schema for one member of an object: a declared property, or the value
/// shape of a map.
fn member_schema<'a>(schema: &'a Value, key: &str) -> Option<&'a Value> {
    schema
        .get("properties")
        .and_then(|properties| properties.get(key))
        .or_else(|| schema.get("additionalProperties"))
}

/// Pre-render store rules: frame count and per-device dimensions (§5.5).
pub fn check_compliance(scene: &Scene, catalog: &DeviceCatalog) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();

    if scene.frames.len() > MAX_FRAMES {
        diagnostics.push(
            Diagnostic::warning(
                root().child("frames"),
                DiagnosticCode::FrameCountExceeded { count: scene.frames.len() },
                format!("{} frames is more than the {MAX_FRAMES} a store will show", scene.frames.len()),
            )
            .with_hint("trim the set, or accept that later frames will not be displayed"),
        );
    }

    for (index, id) in scene.output.devices.iter().enumerate() {
        let Some(spec) = catalog.get(id) else {
            continue; // already reported by check_invariants
        };
        if spec.store_sizes.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    root().child("output").child("devices").child(index.to_string()),
                    DiagnosticCode::MissingStoreSize,
                    format!("'{id}' declares no accepted store size, so its output cannot be checked"),
                )
                .with_hint("add storeSizes to the device definition"),
            );
        }
    }

    diagnostics
}

fn root() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

/// Every `"@name"` string in the document, with the path that holds it.
fn token_references(value: &Value, at: &JsonPointer) -> Vec<(JsonPointer, TokenName)> {
    match value {
        Value::String(raw) => raw
            .strip_prefix('@')
            .and_then(|name| TokenName::new(name).ok())
            .map(|name| vec![(at.clone(), name)])
            .unwrap_or_default(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .flat_map(|(index, item)| token_references(item, &at.child(index.to_string())))
            .collect(),
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(key, child)| token_references(child, &at.child(key)))
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{Bezel, DeviceSpec};
    use crate::diagnostics::Severity;
    use crate::values::{DeviceId, Rgba};

    fn catalog_with(id: &str) -> DeviceCatalog {
        let spec = DeviceSpec {
            id: DeviceId::new(id).unwrap(),
            label: format!("Test {id}"),
            screen: SizePx { w: 100, h: 200 },
            bezel: Bezel { width: 4.0, color: Rgba::OPAQUE_BLACK, corner_radius: 12.0 },
            thickness: 8.0,
            cutout: None,
            buttons: Vec::new(),
            store_sizes: vec![SizePx { w: 100, h: 200 }],
        };
        DeviceCatalog::default().with_overrides(&[spec]).output.expect("catalog builds")
    }

    fn scene_from(json: &str) -> Scene {
        serde_json::from_str(json).expect("fixture should parse")
    }

    fn codes(diagnostics: &[Diagnostic]) -> Vec<&DiagnosticCode> {
        diagnostics.iter().map(|d| &d.code).collect()
    }

    const ONE_FRAME_ONE_DEVICE: &str = r#"{
        "version": 1,
        "output": { "devices": ["test-device"] },
        "frames": [ {} ]
    }"#;

    #[test]
    fn a_coherent_document_produces_no_complaints() {
        let scene = scene_from(ONE_FRAME_ONE_DEVICE);

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert!(diagnostics.is_empty(), "unexpected: {diagnostics:?}");
    }

    #[test]
    fn an_unsupported_version_is_an_error() {
        let scene = scene_from(r#"{ "version": 99, "output": { "devices": ["test-device"] }, "frames": [ {} ] }"#);

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert_eq!(codes(&diagnostics), vec![&DiagnosticCode::UnsupportedVersion]);
    }

    #[test]
    fn a_scene_without_frames_is_an_error() {
        let scene = scene_from(r#"{ "version": 1, "output": { "devices": ["test-device"] }, "frames": [] }"#);

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert!(diagnostics.iter().any(|d| d.path.as_str() == "/frames"));
    }

    #[test]
    fn a_device_the_catalog_does_not_know_is_an_error() {
        let scene = scene_from(r#"{ "version": 1, "output": { "devices": ["nokia-3310"] }, "frames": [ {} ] }"#);

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert_eq!(codes(&diagnostics), vec![&DiagnosticCode::UnknownDevice]);
    }

    #[test]
    fn declaring_no_devices_at_all_is_an_error() {
        let scene = scene_from(r#"{ "version": 1, "frames": [ {} ] }"#);

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert_eq!(codes(&diagnostics), vec![&DiagnosticCode::UnknownDevice]);
    }

    #[test]
    fn an_undefined_token_is_reported_at_the_path_that_uses_it() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "color": "@nowhere" } } ] }"#,
        );

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].path.as_str(), "/frames/0/caption/color");
    }

    #[test]
    fn a_token_the_palette_defines_resolves() {
        let scene = scene_from(
            r##"{ "version": 1, "output": { "devices": ["test-device"] },
                  "theme": { "palette": { "accent": "#5B8CFF" } },
                  "frames": [ { "caption": { "color": "@accent" } } ] }"##,
        );

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert!(diagnostics.is_empty(), "unexpected: {diagnostics:?}");
    }

    #[test]
    fn a_font_token_resolves_against_the_font_table() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "theme": { "fonts": { "heading": { "family": "Inter", "weight": 700 } } },
                 "frames": [ { "caption": { "font": "@heading" } } ] }"#,
        );

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert!(diagnostics.is_empty(), "unexpected: {diagnostics:?}");
    }

    #[test]
    fn a_set_within_the_frame_limit_passes_compliance() {
        let scene = scene_from(ONE_FRAME_ONE_DEVICE);

        let diagnostics = check_compliance(&scene, &catalog_with("test-device"));

        assert!(diagnostics.is_empty(), "unexpected: {diagnostics:?}");
    }

    #[test]
    fn more_frames_than_a_store_shows_warns_without_failing() {
        let frames = vec!["{}"; MAX_FRAMES + 1].join(",");
        let scene = scene_from(&format!(
            r#"{{ "version": 1, "output": {{ "devices": ["test-device"] }}, "frames": [{frames}] }}"#
        ));

        let diagnostics = check_compliance(&scene, &catalog_with("test-device"));

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, crate::diagnostics::Severity::Warning);
    }

    /// Regression: this used to be reported as `DimensionMismatch` with the
    /// same value for `expected` and `got`, which reads as "nothing is wrong".
    #[test]
    fn a_device_without_a_store_size_is_reported_as_such() {
        let mut spec = catalog_with("test-device")
            .get(&DeviceId::new("test-device").unwrap())
            .expect("just built it")
            .clone();
        spec.store_sizes.clear();
        let catalog = DeviceCatalog::default().with_overrides(&[spec]).output.expect("builds");
        let scene = scene_from(ONE_FRAME_ONE_DEVICE);

        let diagnostics = check_compliance(&scene, &catalog);

        assert_eq!(codes(&diagnostics), vec![&DiagnosticCode::MissingStoreSize]);
    }

    // ------------------------------------------------------------- ranges --

    fn scene_with_device(device: &str) -> Scene {
        scene_from(&format!(
            r#"{{ "version": 1, "output": {{ "devices": ["test-device"] }},
                  "frames": [ {{ "device": {device} }} ] }}"#
        ))
    }

    fn range_complaints(scene: &Scene) -> Vec<Diagnostic> {
        scene
            .check_invariants(&catalog_with("test-device"))
            .into_iter()
            .filter(|found| matches!(found.code, DiagnosticCode::ValueOutOfRange { .. }))
            .collect()
    }

    /// §8.3 states the ranges. Each is annotated in the schema, and the walk
    /// reads them from there — so this is asserting the requirement, not the
    /// annotation.
    #[test]
    fn a_tilt_beyond_the_stated_range_is_reported() {
        let scene = scene_with_device(
            r#"{ "pose": { "rotateY": 60.0, "rotateX": 0.0, "rotateZ": 0.0, "focal": 2000.0 } }"#,
        );

        let complaints = range_complaints(&scene);

        assert_eq!(complaints.len(), 1, "unexpected: {complaints:?}");
        assert_eq!(complaints[0].path.as_str(), "/frames/0/device/pose/rotateY");
        assert_eq!(complaints[0].severity, Severity::Warning);
    }

    #[test]
    fn each_axis_carries_its_own_range() {
        let scene = scene_with_device(
            r#"{ "pose": { "rotateY": 40.0, "rotateX": 40.0, "rotateZ": 40.0, "focal": 2000.0 } }"#,
        );

        let complaints = range_complaints(&scene);

        // 40° is legal tilt and legal roll, and beyond the stated pitch.
        assert_eq!(complaints.len(), 1, "unexpected: {complaints:?}");
        assert_eq!(complaints[0].path.as_str(), "/frames/0/device/pose/rotateX");
    }

    #[test]
    fn a_scale_beyond_the_stated_range_is_reported() {
        let scene = scene_with_device(r#"{ "scale": 3.0 }"#);

        let complaints = range_complaints(&scene);

        assert_eq!(complaints.len(), 1, "unexpected: {complaints:?}");
        assert_eq!(complaints[0].path.as_str(), "/frames/0/device/scale");
    }

    #[test]
    fn a_value_inside_the_range_is_not_reported() {
        let scene = scene_with_device(r#"{ "scale": 1.0 }"#);

        assert!(range_complaints(&scene).is_empty());
    }

    #[test]
    fn a_bound_is_inclusive_at_both_ends() {
        let scene = scene_with_device(
            r#"{ "pose": { "rotateY": 45.0, "rotateX": -30.0, "rotateZ": 180.0, "focal": 500.0 } }"#,
        );

        assert!(range_complaints(&scene).is_empty());
    }

    /// A preset is a string; the angles are an object. The walk has to pick the
    /// right arm of the union before any bound applies to anything.
    #[test]
    fn a_pose_preset_is_not_measured_against_the_angle_ranges() {
        let scene = scene_with_device(r#"{ "pose": "iso-left" }"#);

        assert!(range_complaints(&scene).is_empty());
    }

    /// `defaults` is the same type as a frame, so it is bounded the same way.
    #[test]
    fn the_defaults_are_checked_as_well_as_the_frames() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "defaults": { "device": { "scale": 5.0 } }, "frames": [ {} ] }"#,
        );

        let complaints = range_complaints(&scene);

        assert_eq!(complaints.len(), 1, "unexpected: {complaints:?}");
        assert_eq!(complaints[0].path.as_str(), "/defaults/device/scale");
    }

    /// Constraint #13: a draft degrades rather than refuses. An out-of-range
    /// value still renders — it is reported so the author can see why the
    /// inspector's slider could not have produced it.
    #[test]
    fn an_out_of_range_value_does_not_make_the_document_invalid() {
        let scene = scene_with_device(r#"{ "scale": 3.0 }"#);

        let diagnostics = scene.check_invariants(&catalog_with("test-device"));

        assert!(diagnostics.iter().all(|found| found.severity == Severity::Warning));
    }

    /// The guard against a bound that compiles and never reaches the schema.
    ///
    /// `schemars` drops `range` on a newtype field silently, which is how the
    /// three pose angles were annotated and unbounded at the same time. Nothing
    /// about that is visible in the Rust source, so the assertion is made
    /// against the emitted schema.
    #[test]
    fn every_range_stated_by_the_spec_reaches_the_schema() {
        let schema = schema_document();
        let bounds = |pointer: &str| {
            let node = schema.pointer(pointer).unwrap_or_else(|| panic!("{pointer} is in the schema"));
            let node = dereferenced(node, schema);
            (node.get("minimum").and_then(Value::as_f64), node.get("maximum").and_then(Value::as_f64))
        };

        assert_eq!(bounds("/$defs/PoseAngles/properties/rotateY"), (Some(-45.0), Some(45.0)));
        assert_eq!(bounds("/$defs/PoseAngles/properties/rotateX"), (Some(-30.0), Some(30.0)));
        assert_eq!(bounds("/$defs/PoseAngles/properties/rotateZ"), (Some(-180.0), Some(180.0)));
        assert_eq!(bounds("/$defs/PoseAngles/properties/focal"), (Some(500.0), Some(4000.0)));
        assert_eq!(bounds("/$defs/DeviceElement/properties/scale"), (Some(0.2), Some(2.0)));
    }

    #[test]
    fn the_store_profile_flattens_onto_an_explicit_backdrop() {
        let profile = ComplianceProfile::for_size(SizePx { w: 1320, h: 2868 });

        assert_eq!(profile.flatten, FlattenPolicy::Onto(Rgb::WHITE));
        assert!(!profile.interlace);
    }
}
