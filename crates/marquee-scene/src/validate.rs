//! Document invariants and store-compliance rules.
//!
//! Two checks with different jobs. `check_invariants` asks whether the document
//! is internally coherent — right version, devices that exist, tokens that
//! resolve. `check_compliance` asks whether what it describes could be accepted
//! by the store (§5.5). Both return diagnostics rather than failing: the editor
//! shows them, the CLI turns errors into an exit code.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::devices::DeviceCatalog;
use crate::diagnostics::{Diagnostic, DiagnosticCode};
use crate::scene::Scene;
use crate::values::{JsonPointer, Rgb, SchemaVersion, SizePx, TokenName};

/// Beyond this, a set is unwieldy and most stores stop showing them (§5.5).
const MAX_FRAMES: usize = 10;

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
        self.check_tokens_resolve(&mut diagnostics);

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
    fn check_tokens_resolve(&self, into: &mut Vec<Diagnostic>) {
        let Ok(document) = serde_json::to_value(self) else {
            return;
        };
        let defined = |name: &TokenName| {
            self.theme.palette.contains_key(name) || self.theme.fonts.contains_key(name)
        };

        for (path, name) in token_references(&document, &root()) {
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

    #[test]
    fn the_store_profile_flattens_onto_an_explicit_backdrop() {
        let profile = ComplianceProfile::for_size(SizePx { w: 1320, h: 2868 });

        assert_eq!(profile.flatten, FlattenPolicy::Onto(Rgb::WHITE));
        assert!(!profile.interlace);
    }
}
