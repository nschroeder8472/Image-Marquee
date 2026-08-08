//! The scene document: schema, value objects, device catalog, patching and
//! resolution.
//!
//! This is the domain layer. It imports `serde`, `serde_json`, `schemars` and
//! nothing else — no rasterizer, no filesystem, no platform code. Everything
//! here must compile for `wasm32-unknown-unknown` as cheaply as for native.

pub mod background;
pub mod devices;
pub mod diagnostics;
pub mod elements;
pub mod palette;
pub mod parse;
pub mod patch;
pub mod resolve;
pub mod scene;
pub mod store;
pub mod templates;
pub mod validate;
pub mod values;

pub use background::{Background, GradientStop, ImageFit, MeshBlob, Overlay, PatternKind, ScrimDirection};
pub use devices::{Bezel, Button, Cutout, CutoutKind, DeviceCatalog, DeviceSide, DeviceSpec};
pub use palette::{
    ColorSample, MIN_ACCENT_CONTRAST, MIN_CONTRAST, Slot, SlotSource, Suggestion, contrast_ratio,
    suggest,
};
pub use parse::{RawScene, collect_unknown_keys, parse_scene, parse_value};
pub use patch::{LockSet, MergePatch, PatchResult, apply_patch};
pub use resolve::{ConcreteValue, Provenance, ResolvedScene, Resolver, StringTable};
pub use store::SceneStore;
pub use templates::{Applied, Template, TemplateCatalog};
pub use validate::{BitDepth, ComplianceProfile, FlattenPolicy, MAX_FRAMES, check_compliance};
pub use diagnostics::{Diagnostic, DiagnosticCode, Outcome, Severity};
pub use elements::{
    Anchor, BezelImage, BoxFit, BoxSpec, DeviceElement, Glare, Glass, GlassPreset, GlassSpec,
    Reflection, ReflectionPreset, ReflectionSpec, Shadow, ShadowPreset, ShadowSpec, Stroke,
    TextAlign, TextBlock, TextFill,
};
pub use scene::{
    CoordSpace, CustomLayout, FrameSpec, Layout, LayoutPreset, Meta, NamingScheme, Output,
    OutputFormat, Scene, SemanticOrigin, SheetSpec, Theme,
};
pub use values::{
    AssetRef, ColorRef, Degrees, DeviceId, Dimension, FamilyName, FontRef, FontSpec, Inset,
    JsonPointer, LocaleId, NamedRegion, ParseError, Point, Pose, PoseAngles, PosePreset, Position,
    PositionPair, Quad, Rect, Rgb, Rgba, SchemaVersion, ScenePath, Seed, SizePx, StringKey,
    TemplateId, TokenName,
};
