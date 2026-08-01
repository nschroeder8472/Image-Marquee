//! The scene document root.
//!
//! `Scene` is the aggregate. Everything except `frames[].device.source` is
//! defaultable, so a minimal valid document is a dozen lines (§7) — and
//! `deny_unknown_fields` is deliberately absent everywhere, because models
//! hallucinate plausible properties and a draft must degrade rather than
//! refuse (constraint #13).

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::background::{Background, Overlay};
use crate::elements::{DeviceElement, TextBlock};
use crate::values::{
    DeviceId, FamilyName, FontSpec, Inset, JsonPointer, LocaleId, NamedRegion, Position, Rgba,
    SchemaVersion, TokenName,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Scene {
    /// Required, never defaulted. An unversioned document silently adopting
    /// whatever the current build assumes is the one migration failure that
    /// cannot be recovered from.
    pub version: SchemaVersion,
    #[serde(default)]
    pub meta: Meta,
    #[serde(default)]
    pub output: Output,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub sheet: SheetSpec,
    /// Cascades into every frame. Same type as a frame, so `defaults` can
    /// express anything a frame can.
    #[serde(default)]
    pub defaults: FrameSpec,
    pub frames: Vec<FrameSpec>,
}

impl Scene {
    /// The schema published at `/api/schema`, consumed by the JSON drawer's
    /// autocomplete and by the inspector's manifest generator.
    pub fn json_schema() -> schemars::Schema {
        schemars::schema_for!(Scene)
    }
}

/// Descriptive and editor metadata — everything *about* the document rather
/// than content.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Meta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locale: Option<LocaleId>,
    /// Properties the author pinned. Survive template swaps, apply-to-all and
    /// AI regeneration (§8.5).
    #[serde(default)]
    pub locks: BTreeSet<JsonPointer>,
    /// What a concrete value replaced when a human first touched it. Drives
    /// §8.2's modified dot and revert arrow — expansion is lossy, so the origin
    /// is recorded rather than recomputed.
    #[serde(default)]
    pub origins: BTreeMap<JsonPointer, SemanticOrigin>,
}

/// Externally tagged rather than untagged: all four forms are strings, so an
/// untagged enum would resolve every one of them to the first variant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SemanticOrigin {
    Preset(String),
    Token(TokenName),
    Named(NamedRegion),
    Auto,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Output {
    /// Empty is parseable but not renderable — `check_invariants` reports it
    /// rather than failing the parse.
    #[serde(default)]
    pub devices: Vec<DeviceId>,
    #[serde(default)]
    pub format: OutputFormat,
    #[serde(default)]
    pub naming: NamingScheme,
    /// One export run produces every locale × device combination (§11).
    #[serde(default)]
    pub locales: Vec<LocaleId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OutputFormat {
    #[default]
    Png,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NamingScheme {
    #[default]
    Fastlane,
    Sequential,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Theme {
    /// `BTreeMap`, never `HashMap` — iteration order feeds serialization, and
    /// `HashMap`'s is randomized per process (constraint #3).
    #[serde(default)]
    pub palette: BTreeMap<TokenName, Rgba>,
    #[serde(default)]
    pub fonts: BTreeMap<TokenName, FontSpec>,
    /// Explicitly ordered and honoured as given. Never `fontdb` iteration order
    /// (§6.3).
    #[serde(default)]
    pub fallbacks: Vec<FamilyName>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SheetSpec {
    /// Whether sheet-space art spans frame boundaries — the panorama switch.
    #[serde(default = "default_continuous")]
    pub continuous: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Background>,
    /// Sibling of `background`, matching `FrameSpec`. Overlays sit over a
    /// composed surface, so they survive a change of fill type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlays: Option<Vec<Overlay>>,
}

fn default_continuous() -> bool {
    true
}

impl Default for SheetSpec {
    fn default() -> Self {
        Self { continuous: default_continuous(), background: None, overlays: None }
    }
}

/// One type for both `defaults` and each `frames[i]`. The cascade is
/// FrameSpec-over-FrameSpec, so there is no capability gap between the two and
/// no second type to keep in sync as the schema grows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    /// Excluded from shared sheet-space art; carries its own background (§5.1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standalone: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Background>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlays: Option<Vec<Overlay>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<TextBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subcaption: Option<TextBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceElement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space: Option<CoordSpace>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Layout {
    Preset(LayoutPreset),
    Custom(CustomLayout),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPreset {
    CaptionTop,
    CaptionBottom,
    HeroCrop,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CustomLayout {
    pub caption_at: Position,
    pub subcaption_at: Position,
    pub device_at: Position,
    #[serde(default)]
    pub margins: Inset,
}

/// Which coordinate space a frame's art is placed in (§5.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CoordSpace {
    #[default]
    Frame,
    Sheet,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::{PosePreset, Pose};

    /// The §7 example, trimmed to what the assertions need.
    const MINIMAL_SCENE: &str = r#"{
        "version": 1,
        "frames": [ { "device": { "source": "shots/en-US/01.png" } } ]
    }"#;

    fn parse(json: &str) -> Scene {
        serde_json::from_str(json).expect("fixture should parse")
    }

    #[test]
    fn a_minimal_scene_needs_only_a_version_and_frames() {
        let scene = parse(MINIMAL_SCENE);

        assert_eq!(scene.version, SchemaVersion::CURRENT);
        assert_eq!(scene.frames.len(), 1);
    }

    #[test]
    fn an_unversioned_document_is_rejected_rather_than_assumed() {
        let result: Result<Scene, _> = serde_json::from_str(r#"{ "frames": [] }"#);

        assert!(result.is_err());
    }

    #[test]
    fn unknown_keys_do_not_fail_the_parse() {
        let scene = parse(
            r#"{ "version": 1, "frames": [], "hallucinatedProperty": { "nested": true } }"#,
        );

        assert!(scene.frames.is_empty());
    }

    #[test]
    fn a_sheet_is_continuous_unless_told_otherwise() {
        let scene = parse(MINIMAL_SCENE);

        assert!(scene.sheet.continuous);
    }

    #[test]
    fn theme_tokens_are_keyed_by_bare_name() {
        let scene = parse(
            r##"{ "version": 1, "frames": [],
                  "theme": { "palette": { "bg": "#0B1020", "accent": "#5B8CFF" } } }"##,
        );

        let bg = scene.theme.palette.get(&TokenName::new("bg").unwrap());
        assert_eq!(bg, Some(&Rgba::parse_hex("#0B1020").unwrap()));
    }

    #[test]
    fn a_layout_preset_parses_as_the_semantic_form() {
        let scene = parse(r#"{ "version": 1, "frames": [ { "layout": "caption-bottom" } ] }"#);

        assert_eq!(scene.frames[0].layout, Some(Layout::Preset(LayoutPreset::CaptionBottom)));
    }

    #[test]
    fn defaults_and_frames_accept_the_same_fields() {
        let scene = parse(
            r#"{ "version": 1,
                 "defaults": { "device": { "pose": "flat", "scale": 0.82 } },
                 "frames": [ { "device": { "pose": "iso-left" } } ] }"#,
        );

        let default_pose = scene.defaults.device.as_ref().and_then(|d| d.pose);
        let frame_pose = scene.frames[0].device.as_ref().and_then(|d| d.pose);
        assert_eq!(default_pose, Some(Pose::Preset(PosePreset::Flat)));
        assert_eq!(frame_pose, Some(Pose::Preset(PosePreset::IsoLeft)));
    }

    #[test]
    fn locks_and_origins_default_to_empty_for_documents_that_predate_them() {
        let scene = parse(MINIMAL_SCENE);

        assert!(scene.meta.locks.is_empty());
        assert!(scene.meta.origins.is_empty());
    }

    #[test]
    fn a_semantic_origin_distinguishes_forms_that_are_all_strings() {
        let origins: BTreeMap<JsonPointer, SemanticOrigin> = serde_json::from_str(
            r#"{ "/frames/0/device/pose": { "preset": "iso-left" },
                 "/frames/0/caption/color": { "token": "accent" },
                 "/frames/0/caption/size": "auto" }"#,
        )
        .unwrap();

        let pose = origins.get(&JsonPointer::new("/frames/0/device/pose").unwrap());
        let size = origins.get(&JsonPointer::new("/frames/0/caption/size").unwrap());
        assert_eq!(pose, Some(&SemanticOrigin::Preset("iso-left".into())));
        assert_eq!(size, Some(&SemanticOrigin::Auto));
    }

    #[test]
    fn a_scene_survives_a_serialization_round_trip() {
        let original = parse(MINIMAL_SCENE);

        let round_tripped = parse(&serde_json::to_string(&original).unwrap());

        assert_eq!(round_tripped, original);
    }

    #[test]
    fn the_published_schema_describes_the_scene_root() {
        let schema = Scene::json_schema();

        let rendered = serde_json::to_string(&schema).unwrap();
        assert!(rendered.contains("frames"), "schema must describe the frames array");
    }
}
