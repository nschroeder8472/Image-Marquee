//! The device catalog — the single place device knowledge lives (§13.7).
//!
//! Embedded as JSON rather than Rust consts, and deserialized through the same
//! `serde` types as the scene, so a device-rule change or a user-supplied
//! device lands without a rebuild (constraint #7).
//!
//! **The bundled data is provisional.** §13.7 is an open question: Apple has
//! been consolidating toward requiring only the largest iPhone and iPad sizes
//! with automatic downscaling, and the spec says to confirm current rules
//! before hardcoding. The loader, the override path and the tests are final;
//! the numbers in `devices.json` are placeholders to be replaced with verified
//! values. Replacing them is a data edit, not a code change.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostics::{Diagnostic, DiagnosticCode, Outcome};
use crate::values::{DeviceId, JsonPointer, Rgba, Rect, SizePx};

/// Everything the renderer needs to draw a device and everything compliance
/// needs to check one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSpec {
    pub id: DeviceId,
    /// Human-facing name, e.g. `iPhone 16 Pro Max (6.9")`.
    pub label: String,
    /// The screenshot area, in pixels.
    pub screen: SizePx,
    pub bezel: Bezel,
    /// Body depth used by the §5.3 thickness extrusion.
    pub thickness: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cutout: Option<Cutout>,
    #[serde(default)]
    pub buttons: Vec<Button>,
    /// Exact dimensions the store accepts for this class. An export that does
    /// not match one of these is rejected, never silently resized (§5.5).
    pub store_sizes: Vec<SizePx>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Bezel {
    pub width: f32,
    pub color: Rgba,
    pub corner_radius: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Cutout {
    pub kind: CutoutKind,
    /// Position and size within the screen area.
    pub rect: Rect,
    pub corner_radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CutoutKind {
    Notch,
    Island,
    Hole,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Button {
    pub side: DeviceSide,
    /// Distance from the top-left corner of that side, in pixels.
    pub offset: f32,
    pub length: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceSide {
    Left,
    Right,
    Top,
    Bottom,
}

const BUNDLED_DEVICES: &str = include_str!("../devices.json");

/// A read-only registry of device classes, ordered by id so iteration is
/// deterministic.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceCatalog {
    devices: BTreeMap<DeviceId, DeviceSpec>,
}

impl DeviceCatalog {
    /// The catalog compiled into the binary.
    ///
    /// # Panics
    /// If `devices.json` is malformed. That file ships with the binary, so a
    /// failure here is a build defect rather than a runtime condition — failing
    /// loudly at startup beats every caller handling an impossible error.
    pub fn bundled() -> Self {
        let devices: Vec<DeviceSpec> =
            serde_json::from_str(BUNDLED_DEVICES).expect("bundled devices.json must be valid");
        Self::from_specs(devices)
    }

    /// Adds or replaces devices from `/data/devices/*.json`. A later spec with
    /// the same id wins, which is what makes a user override an override.
    pub fn with_overrides(mut self, extra: &[DeviceSpec]) -> Outcome<Self> {
        let mut diagnostics = Vec::new();

        for spec in extra {
            if self.devices.contains_key(&spec.id) {
                diagnostics.push(
                    Diagnostic::warning(
                        // The catalog is not part of the scene, so there is no
                        // document path to point at. `Diagnostic.path` is
                        // contractually a pointer into the scene (§9.2), and
                        // inventing `/{device-id}` would be a pointer to
                        // nothing.
                        document_root(),
                        DiagnosticCode::UnknownDevice,
                        format!("device '{}' replaces a bundled definition", spec.id),
                    )
                    .with_hint("rename the id if you meant to add a device rather than replace one"),
                );
            }
            self.devices.insert(spec.id.clone(), spec.clone());
        }

        Outcome::with(self, diagnostics)
    }

    pub fn get(&self, id: &DeviceId) -> Option<&DeviceSpec> {
        self.devices.get(id)
    }

    pub fn contains(&self, id: &DeviceId) -> bool {
        self.devices.contains_key(id)
    }

    /// Every known id, ordered — what `marquee devices` prints.
    pub fn ids(&self) -> impl Iterator<Item = &DeviceId> {
        self.devices.keys()
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    fn from_specs(specs: impl IntoIterator<Item = DeviceSpec>) -> Self {
        let devices = specs.into_iter().map(|spec| (spec.id.clone(), spec)).collect();
        Self { devices }
    }

}

fn document_root() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device_named(id: &str) -> DeviceSpec {
        DeviceSpec {
            id: DeviceId::new(id).unwrap(),
            label: format!("Test {id}"),
            screen: SizePx { w: 100, h: 200 },
            bezel: Bezel { width: 4.0, color: Rgba::OPAQUE_BLACK, corner_radius: 12.0 },
            thickness: 8.0,
            cutout: None,
            buttons: Vec::new(),
            store_sizes: vec![SizePx { w: 100, h: 200 }],
        }
    }

    #[test]
    fn the_bundled_catalog_parses_and_is_not_empty() {
        let catalog = DeviceCatalog::bundled();

        assert!(!catalog.is_empty(), "the binary must ship with at least one device");
    }

    #[test]
    fn every_bundled_device_declares_at_least_one_store_size() {
        let catalog = DeviceCatalog::bundled();

        let missing: Vec<_> = catalog
            .ids()
            .filter(|id| catalog.get(id).is_some_and(|spec| spec.store_sizes.is_empty()))
            .collect();
        assert!(missing.is_empty(), "devices without a store size cannot be checked: {missing:?}");
    }

    #[test]
    fn ids_are_returned_in_a_stable_order() {
        let catalog = DeviceCatalog::from_specs([device_named("zebra"), device_named("alpha")]);

        let ids: Vec<&str> = catalog.ids().map(|id| id.as_str()).collect();

        assert_eq!(ids, vec!["alpha", "zebra"]);
    }

    #[test]
    fn an_override_replaces_the_bundled_device_of_the_same_id() {
        let catalog = DeviceCatalog::from_specs([device_named("iphone")]);
        let mut replacement = device_named("iphone");
        replacement.thickness = 99.0;

        let outcome = catalog.with_overrides(&[replacement]);

        let updated = outcome.output.expect("overriding always yields a catalog");
        assert_eq!(updated.get(&DeviceId::new("iphone").unwrap()).unwrap().thickness, 99.0);
    }

    #[test]
    fn replacing_a_known_device_warns_without_failing() {
        let catalog = DeviceCatalog::from_specs([device_named("iphone")]);

        let outcome = catalog.with_overrides(&[device_named("iphone")]);

        assert!(!outcome.has_errors());
        assert_eq!(outcome.diagnostics.len(), 1);
    }

    /// Regression: the path used to be `/{device-id}`, which points at nothing.
    /// `Diagnostic.path` is contractually a pointer into the scene document,
    /// and a catalog-level complaint has no scene path.
    #[test]
    fn a_catalog_level_warning_is_reported_at_the_document_root() {
        let catalog = DeviceCatalog::from_specs([device_named("iphone")]);

        let outcome = catalog.with_overrides(&[device_named("iphone")]);

        assert_eq!(outcome.diagnostics[0].path.as_str(), JsonPointer::ROOT);
    }

    #[test]
    fn adding_an_unknown_device_is_silent() {
        let catalog = DeviceCatalog::from_specs([device_named("iphone")]);

        let outcome = catalog.with_overrides(&[device_named("pixel")]);

        assert!(outcome.diagnostics.is_empty());
    }

    #[test]
    fn an_unknown_id_resolves_to_nothing() {
        let catalog = DeviceCatalog::bundled();

        let found = catalog.get(&DeviceId::new("nokia-3310").unwrap());

        assert!(found.is_none());
    }
}
