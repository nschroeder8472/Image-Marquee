//! Resolution: the cascade, token lookup, and preset expansion.
//!
//! One `Scene` resolves to N `ResolvedScene`s — locale and device are inputs
//! here, not fields of the document, so `scene.json` stays single while an
//! export run covers every combination (§11).
//!
//! A `ResolvedScene` reuses the document's own types rather than a parallel set
//! of "concrete" ones. That is deliberate and follows the schema's central
//! decision: a semantic value and its concrete form share one type, so
//! expansion is a variant swap and the JSON slot never changes shape. The
//! guarantee this stage adds is about *variants*, not types — see
//! [`ResolvedScene`].

use std::collections::BTreeMap;

use serde_json::Value;

use crate::devices::{DeviceCatalog, DeviceSpec};
use crate::diagnostics::{Diagnostic, DiagnosticCode, Outcome};
use crate::scene::{FrameSpec, Scene, SheetSpec};
use crate::values::{
    Degrees, DeviceId, Dimension, JsonPointer, LocaleId, NamedRegion, Point, PoseAngles,
    PosePreset, Rgba, SizePx, StringKey, TokenName,
};

/// Localized strings for one locale, read from `strings/{locale}.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringTable(BTreeMap<StringKey, String>);

impl StringTable {
    pub fn get(&self, key: &StringKey) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<(StringKey, String)> for StringTable {
    fn from_iter<I: IntoIterator<Item = (StringKey, String)>>(entries: I) -> Self {
        Self(entries.into_iter().collect())
    }
}

/// A scene with the cascade applied and every semantic form expanded.
///
/// Guarantees, all asserted by the tests in this module:
///
/// * `defaults` has been folded into every frame; `frames[i]` is complete.
/// * Every `ColorRef` is `Literal`, every `FontRef` is `Literal` — no `@token`
///   survives.
/// * Every `Pose` is `Concrete`, every `Position` is `Xy` in pixels.
///
/// Not guaranteed: `Dimension::Auto` survives. It is the §6.5 autoFit case and
/// has no value without font metrics, which live a layer out.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedScene {
    pub device: DeviceSpec,
    pub locale: LocaleId,
    /// The frame's pixel size — the reference every percentage resolved against.
    pub frame_size: SizePx,
    pub sheet: SheetSpec,
    pub frames: Vec<FrameSpec>,
}

/// Where a concrete value came from. Drives the inspector's modified dot and
/// revert arrow (§8.2).
#[derive(Clone, Debug, PartialEq)]
pub enum Provenance {
    Literal,
    /// Named preset — a pose, a layout, or one of the nine regions. Owned
    /// rather than `&'static str`: the name is read back out of the document.
    Preset(String),
    Token(TokenName),
    Auto,
    Cascaded,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConcreteValue {
    Number(f64),
    Color(Rgba),
    Point(Point),
    Angles(PoseAngles),
    Text(String),
}

/// Pose presets, in the same units the schema uses.
///
/// `iso-left` is the spec's worked example (§8.2); the rest follow from it.
/// These are tuning data, not structure — changing a number here changes no
/// contract.
fn pose_angles(preset: PosePreset) -> PoseAngles {
    let angles = |y: f32, x: f32, z: f32, focal: f32| PoseAngles {
        rotate_y: Degrees(y),
        rotate_x: Degrees(x),
        rotate_z: Degrees(z),
        focal,
    };
    match preset {
        PosePreset::Flat => angles(0.0, 0.0, 0.0, 2000.0),
        PosePreset::TiltLeft => angles(-12.0, 0.0, 0.0, 2000.0),
        PosePreset::TiltRight => angles(12.0, 0.0, 0.0, 2000.0),
        PosePreset::IsoLeft => angles(-22.0, 6.0, 0.0, 2000.0),
        PosePreset::IsoRight => angles(22.0, 6.0, 0.0, 2000.0),
        PosePreset::HeroCrop => angles(0.0, 0.0, 0.0, 1200.0),
        PosePreset::LeanBack => angles(0.0, -14.0, 0.0, 1600.0),
        PosePreset::DuoStagger => angles(-18.0, 4.0, -3.0, 1800.0),
    }
}

pub struct Resolver<'a> {
    catalog: &'a DeviceCatalog,
}

impl<'a> Resolver<'a> {
    pub fn new(catalog: &'a DeviceCatalog) -> Self {
        Self { catalog }
    }

    /// The renderer's entry point: a whole document, for one locale and one
    /// device.
    pub fn resolve(
        &self,
        scene: &Scene,
        locale: &LocaleId,
        device: &DeviceId,
        strings: &StringTable,
    ) -> Outcome<ResolvedScene> {
        let Some(spec) = self.catalog.get(device) else {
            return Outcome::failed(vec![
                Diagnostic::error(
                    root().child("output").child("devices"),
                    DiagnosticCode::UnknownDevice,
                    format!("'{device}' is not a device this build knows"),
                )
                .with_hint("run `marquee devices` for the catalog"),
            ]);
        };

        let mut context = Expansion {
            scene,
            strings,
            frame_size: spec.screen,
            diagnostics: Vec::new(),
        };

        // Serialized once, not once per frame — it is the same document every
        // iteration.
        let defaults = value_of(&scene.defaults);

        let sheet_path = root().child("sheet");
        let sheet = context.expand_tree(&value_of(&scene.sheet), &sheet_path);
        let expanded_frames: Vec<(JsonPointer, Value)> = scene
            .frames
            .iter()
            .enumerate()
            .map(|(index, frame)| {
                let at = root().child("frames").child(index.to_string());
                let cascaded = cascade(&defaults, &value_of(frame));
                let expanded = context.expand_tree(&cascaded, &at);
                (at, expanded)
            })
            .collect();

        let sheet = match typed::<SheetSpec>(sheet, &sheet_path) {
            Ok(sheet) => sheet,
            Err(diagnostic) => {
                context.diagnostics.push(diagnostic);
                return Outcome::failed(context.diagnostics);
            }
        };

        let mut frames = Vec::with_capacity(expanded_frames.len());
        for (at, value) in expanded_frames {
            match typed::<FrameSpec>(value, &at) {
                Ok(frame) => frames.push(frame),
                Err(diagnostic) => {
                    context.diagnostics.push(diagnostic);
                    return Outcome::failed(context.diagnostics);
                }
            }
        }

        Outcome::with(
            ResolvedScene {
                device: spec.clone(),
                locale: locale.clone(),
                frame_size: spec.screen,
                sheet,
                frames,
            },
            context.diagnostics,
        )
    }

    /// The inspector's entry point: one path, expanded on first human touch.
    pub fn expand_at(
        &self,
        scene: &Scene,
        path: &JsonPointer,
    ) -> Outcome<(ConcreteValue, Provenance)> {
        let document = value_of(scene);
        let Some(value) = document.pointer(path.as_str()) else {
            return Outcome::failed(vec![Diagnostic::error(
                path.clone(),
                DiagnosticCode::InvalidValue,
                "no such path in the document",
            )]);
        };

        match value {
            Value::Number(number) => number
                .as_f64()
                .map(|n| Outcome::ok((ConcreteValue::Number(n), Provenance::Literal)))
                .unwrap_or_else(|| {
                    Outcome::failed(vec![Diagnostic::error(
                        path.clone(),
                        DiagnosticCode::InvalidValue,
                        "number is out of range",
                    )])
                }),
            Value::String(raw) => self.expand_string(scene, raw, path),
            Value::Object(_) => Outcome::ok((expand_object(value), Provenance::Literal)),
            _ => Outcome::failed(vec![Diagnostic::error(
                path.clone(),
                DiagnosticCode::InvalidValue,
                "this path holds no expandable value",
            )]),
        }
    }

    fn expand_string(
        &self,
        scene: &Scene,
        raw: &str,
        path: &JsonPointer,
    ) -> Outcome<(ConcreteValue, Provenance)> {
        if let Some(name) = raw.strip_prefix('@') {
            let Ok(token) = TokenName::new(name) else {
                return Outcome::failed(vec![Diagnostic::error(
                    path.clone(),
                    DiagnosticCode::UnresolvedToken,
                    "empty token reference",
                )]);
            };
            return match scene.theme.palette.get(&token) {
                Some(color) => {
                    Outcome::ok((ConcreteValue::Color(*color), Provenance::Token(token)))
                }
                None => Outcome::failed(vec![Diagnostic::error(
                    path.clone(),
                    DiagnosticCode::UnresolvedToken,
                    format!("'@{token}' is not defined in theme.palette"),
                )]),
            };
        }

        if raw == "auto" {
            return Outcome::failed(vec![
                Diagnostic::error(
                    path.clone(),
                    DiagnosticCode::InvalidValue,
                    "'auto' has no value until layout has measured the text",
                )
                .with_hint("read the computed value from the last layout instead"),
            ]);
        }

        if let Some(preset) = parse_enum::<PosePreset>(raw) {
            return Outcome::ok((
                ConcreteValue::Angles(pose_angles(preset)),
                Provenance::Preset(raw.to_owned()),
            ));
        }

        if let Some(region) = parse_enum::<NamedRegion>(raw) {
            let (x, y) = region.unit_fractions();
            return Outcome::ok((
                ConcreteValue::Point(Point { x, y }),
                Provenance::Preset(raw.to_owned()),
            ));
        }

        match Rgba::parse_hex(raw) {
            Ok(color) => Outcome::ok((ConcreteValue::Color(color), Provenance::Literal)),
            Err(_) => Outcome::ok((ConcreteValue::Text(raw.to_owned()), Provenance::Literal)),
        }
    }

}

/// Classifies an already-concrete object: pose angles, a point, or something
/// this stage has no richer name for.
fn expand_object(value: &Value) -> ConcreteValue {
    if let Ok(angles) = serde_json::from_value::<PoseAngles>(value.clone()) {
        return ConcreteValue::Angles(angles);
    }
    if let Ok(point) = serde_json::from_value::<Point>(value.clone()) {
        return ConcreteValue::Point(point);
    }
    ConcreteValue::Text(value.to_string())
}

/// Carries the per-resolution state through the recursive expansion.
struct Expansion<'a> {
    scene: &'a Scene,
    strings: &'a StringTable,
    frame_size: SizePx,
    diagnostics: Vec<Diagnostic>,
}

impl Expansion<'_> {
    /// Rewrites every semantic form in a subtree into its concrete equivalent,
    /// recording a diagnostic wherever one cannot be resolved.
    ///
    /// Named for the whole subtree to keep it distinct from
    /// [`Resolver::expand_at`], which expands a single path for the inspector.
    fn expand_tree(&mut self, value: &Value, at: &JsonPointer) -> Value {
        match value {
            Value::String(raw) => self.expand_string(raw, at),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| self.expand_tree(item, &at.child(index.to_string())))
                    .collect(),
            ),
            Value::Object(fields) => {
                let expanded = fields
                    .iter()
                    .map(|(key, child)| (key.clone(), self.expand_tree(child, &at.child(key))))
                    .collect();
                self.resolve_localized_text(Value::Object(expanded), at)
            }
            other => other.clone(),
        }
    }

    fn expand_string(&mut self, raw: &str, at: &JsonPointer) -> Value {
        if let Some(name) = raw.strip_prefix('@') {
            return self.expand_token(name, raw, at);
        }
        if let Some(preset) = parse_enum::<PosePreset>(raw) {
            return value_of(&pose_angles(preset));
        }
        if let Some(region) = parse_enum::<NamedRegion>(raw) {
            return self.region_to_pixels(region);
        }
        if let Some(pair) = parse_position_pair(raw) {
            return self.pair_to_pixels(pair);
        }
        Value::String(raw.to_owned())
    }

    /// A token resolves against whichever table defines it. `check_invariants`
    /// has already reported anything undefined, so an unresolved token here is
    /// reported once more at the exact slot and then left as-is.
    fn expand_token(&mut self, name: &str, raw: &str, at: &JsonPointer) -> Value {
        let Ok(token) = TokenName::new(name) else {
            return Value::String(raw.to_owned());
        };

        if let Some(color) = self.scene.theme.palette.get(&token) {
            return value_of(color);
        }
        if let Some(font) = self.scene.theme.fonts.get(&token) {
            return value_of(font);
        }

        self.diagnostics.push(
            Diagnostic::error(
                at.clone(),
                DiagnosticCode::UnresolvedToken,
                format!("'@{token}' is not defined in theme.palette or theme.fonts"),
            )
            .with_hint(format!("add '{token}' to theme.palette")),
        );
        Value::String(raw.to_owned())
    }

    fn region_to_pixels(&self, region: NamedRegion) -> Value {
        let (fx, fy) = region.unit_fractions();
        value_of(&serde_json::json!({
            "x": fx * self.frame_size.w as f32,
            "y": fy * self.frame_size.h as f32,
        }))
    }

    fn pair_to_pixels(&self, (x, y): (Dimension, Dimension)) -> Value {
        let resolve = |dimension: Dimension, reference: u32| {
            dimension.to_px(reference as f32).map(Value::from)
        };
        match (resolve(x, self.frame_size.w), resolve(y, self.frame_size.h)) {
            (Some(x), Some(y)) => serde_json::json!({ "x": x, "y": y }),
            // `auto` inside a position pair has no reference to resolve
            // against; layout owns it.
            _ => serde_json::json!({ "x": value_of(&x), "y": value_of(&y) }),
        }
    }

    /// Replaces a `key` lookup with the localized string it names (§11).
    fn resolve_localized_text(&mut self, value: Value, at: &JsonPointer) -> Value {
        let Some(key) = value
            .get("key")
            .and_then(Value::as_str)
            .and_then(|raw| StringKey::new(raw).ok())
        else {
            return value;
        };

        let mut value = value;
        match self.strings.get(&key) {
            Some(text) => {
                let authored = value.get("text").and_then(Value::as_str).map(str::to_owned);
                if let Some(fields) = value.as_object_mut() {
                    fields.insert("text".into(), Value::String(text.to_owned()));
                }
                if let Some(authored) = authored {
                    self.diagnostics.push(
                        Diagnostic::warning(
                            at.child("text"),
                            DiagnosticCode::ConflictingFields {
                                ignored: "text".into(),
                                in_favour_of: "key".into(),
                            },
                            format!("'{authored}' was replaced by the localized string for '{key}'"),
                        )
                        .with_hint("remove one of them — 'text' for a literal, 'key' for a lookup"),
                    );
                }
            }
            None => self.diagnostics.push(
                Diagnostic::error(
                    at.child("key"),
                    DiagnosticCode::MissingStringKey,
                    format!("'{key}' has no entry for this locale"),
                )
                .with_hint("add it to strings/{locale}.json"),
            ),
        }
        value
    }
}

/// Folds `defaults` into one frame. RFC 7386 semantics, reusing the merge the
/// patch path already uses — a frame states only what differs, which is exactly
/// a merge patch over the defaults.
fn cascade(defaults: &Value, frame: &Value) -> Value {
    let mut merged = defaults.clone();
    crate::patch::merge_for_cascade(&mut merged, frame);
    merged
}

/// Types an expanded subtree, turning a serde failure into a diagnostic that
/// says which path failed and why.
///
/// Reachable in normal use: a `@token` that names a font where a colour belongs
/// expands to an object the slot cannot hold. `check_invariants` accepts it —
/// it only asks whether the token is defined — so resolution is where the kind
/// mismatch surfaces.
fn typed<T: for<'de> serde::Deserialize<'de>>(
    value: Value,
    at: &JsonPointer,
) -> Result<T, Diagnostic> {
    serde_json::from_value(value).map_err(|error| {
        Diagnostic::error(
            at.clone(),
            DiagnosticCode::InvalidValue,
            format!("resolved value does not fit the schema: {error}"),
        )
        .with_hint("check that each @token names the kind of value its slot expects")
    })
}

fn value_of<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn parse_enum<T: for<'de> serde::Deserialize<'de>>(raw: &str) -> Option<T> {
    serde_json::from_value(Value::String(raw.to_owned())).ok()
}

fn parse_position_pair(raw: &str) -> Option<(Dimension, Dimension)> {
    let (x, y) = raw.split_once(char::is_whitespace)?;
    let parse = |part: &str| -> Option<Dimension> {
        let part = part.trim();
        serde_json::from_value(Value::String(part.to_owned()))
            .ok()
            .or_else(|| part.parse::<f32>().ok().map(Dimension::Px))
    };
    Some((parse(x)?, parse(y)?))
}

fn root() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{Bezel, DeviceSpec};
    use crate::elements::TextBlock;
    use crate::values::{Pose, SizePx};

    const FRAME: SizePx = SizePx { w: 1000, h: 2000 };

    fn catalog() -> DeviceCatalog {
        let spec = DeviceSpec {
            id: DeviceId::new("test-device").unwrap(),
            label: "Test".into(),
            screen: FRAME,
            bezel: Bezel { width: 4.0, color: Rgba::OPAQUE_BLACK, corner_radius: 12.0 },
            thickness: 8.0,
            cutout: None,
            buttons: Vec::new(),
            store_sizes: vec![FRAME],
        };
        DeviceCatalog::default().with_overrides(&[spec]).output.expect("catalog builds")
    }

    fn device() -> DeviceId {
        DeviceId::new("test-device").unwrap()
    }

    fn locale() -> LocaleId {
        LocaleId::new("en-US").unwrap()
    }

    fn scene_from(json: &str) -> Scene {
        serde_json::from_str(json).expect("fixture should parse")
    }

    fn resolve(scene: &Scene, strings: &StringTable) -> Outcome<ResolvedScene> {
        let catalog = catalog();
        Resolver::new(&catalog).resolve(scene, &locale(), &device(), strings)
    }

    fn caption_of(resolved: &ResolvedScene, index: usize) -> TextBlock {
        resolved.frames[index].caption.clone().expect("frame declares a caption")
    }

    #[test]
    fn defaults_cascade_into_a_frame_that_does_not_override_them() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "defaults": { "caption": { "maxLines": 2 } },
                 "frames": [ { "caption": { "text": "hello" } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        let caption = caption_of(&resolved, 0);
        assert_eq!(caption.max_lines, Some(2), "the default must reach the frame");
        assert_eq!(caption.text.as_deref(), Some("hello"));
    }

    #[test]
    fn a_frame_overrides_the_default_it_restates() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "defaults": { "caption": { "maxLines": 2 } },
                 "frames": [ { "caption": { "maxLines": 4 } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        assert_eq!(caption_of(&resolved, 0).max_lines, Some(4));
    }

    #[test]
    fn a_palette_token_expands_to_its_literal_colour() {
        let scene = scene_from(
            r##"{ "version": 1, "output": { "devices": ["test-device"] },
                  "theme": { "palette": { "accent": "#5B8CFF" } },
                  "frames": [ { "caption": { "color": "@accent" } } ] }"##,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        let color = caption_of(&resolved, 0).color.expect("caption declares a colour");
        assert_eq!(color, crate::values::ColorRef::Literal(Rgba::parse_hex("#5B8CFF").unwrap()));
    }

    #[test]
    fn an_undefined_token_is_reported_at_the_slot_that_uses_it() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "color": "@nowhere" } } ] }"#,
        );

        let outcome = resolve(&scene, &StringTable::default());

        assert!(outcome.has_errors());
        assert_eq!(outcome.diagnostics[0].path.as_str(), "/frames/0/caption/color");
    }

    #[test]
    fn a_pose_preset_expands_to_concrete_angles() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "device": { "pose": "iso-left" } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        let pose = resolved.frames[0].device.as_ref().and_then(|d| d.pose);
        assert_eq!(pose, Some(Pose::Concrete(pose_angles(PosePreset::IsoLeft))));
    }

    #[test]
    fn a_named_region_expands_to_pixels_against_the_device_screen() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "position": "center" } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        let position = caption_of(&resolved, 0).position.expect("caption declares a position");
        assert_eq!(
            position,
            crate::values::Position::Xy { x: Dimension::Px(500.0), y: Dimension::Px(1000.0) }
        );
    }

    #[test]
    fn a_percentage_pair_expands_against_each_axis_separately() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "position": "10% 20%" } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        let position = caption_of(&resolved, 0).position.expect("caption declares a position");
        assert_eq!(
            position,
            crate::values::Position::Xy { x: Dimension::Px(100.0), y: Dimension::Px(400.0) }
        );
    }

    #[test]
    fn an_auto_size_survives_resolution_for_layout_to_compute() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "size": "auto" } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        assert_eq!(caption_of(&resolved, 0).size, Some(Dimension::Auto));
    }

    #[test]
    fn a_localized_key_is_replaced_with_the_string_it_names() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "key": "frame1.caption" } } ] }"#,
        );
        let strings: StringTable = [(
            StringKey::new("frame1.caption").unwrap(),
            "Every word, captured on device".to_owned(),
        )]
        .into_iter()
        .collect();

        let resolved = resolve(&scene, &strings).output.expect("resolves");

        assert_eq!(
            caption_of(&resolved, 0).text.as_deref(),
            Some("Every word, captured on device")
        );
    }

    #[test]
    fn a_missing_string_key_is_reported_against_the_locale() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "key": "frame1.caption" } } ] }"#,
        );

        let outcome = resolve(&scene, &StringTable::default());

        assert_eq!(outcome.diagnostics[0].code, DiagnosticCode::MissingStringKey);
    }

    /// Regression: both typed-conversion failures used to discard the serde
    /// error and return a failed `Outcome` whose diagnostics could be empty —
    /// a failure with no explanation.
    #[test]
    fn a_token_naming_the_wrong_kind_of_value_fails_with_an_explanation() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "theme": { "fonts": { "heading": { "family": "Inter", "weight": 700 } } },
                 "frames": [ { "caption": { "color": "@heading" } } ] }"#,
        );

        let outcome = resolve(&scene, &StringTable::default());

        assert!(outcome.output.is_none());
        let explained = outcome
            .diagnostics
            .iter()
            .find(|d| d.code == DiagnosticCode::InvalidValue)
            .expect("the failure must say what went wrong");
        assert_eq!(explained.path.as_str(), "/frames/0");
        assert!(explained.fix_hint.is_some());
    }

    #[test]
    fn setting_both_text_and_key_reports_which_one_was_ignored() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "text": "authored", "key": "frame1.caption" } } ] }"#,
        );
        let strings: StringTable =
            [(StringKey::new("frame1.caption").unwrap(), "localized".to_owned())]
                .into_iter()
                .collect();

        let outcome = resolve(&scene, &strings);

        let resolved = outcome.output.expect("resolves — the lookup simply wins");
        assert_eq!(caption_of(&resolved, 0).text.as_deref(), Some("localized"));
        assert_eq!(
            outcome.diagnostics[0].code,
            DiagnosticCode::ConflictingFields {
                ignored: "text".into(),
                in_favour_of: "key".into()
            }
        );
    }

    #[test]
    fn a_key_without_a_competing_literal_resolves_quietly() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "key": "frame1.caption" } } ] }"#,
        );
        let strings: StringTable =
            [(StringKey::new("frame1.caption").unwrap(), "localized".to_owned())]
                .into_iter()
                .collect();

        let outcome = resolve(&scene, &strings);

        assert!(outcome.diagnostics.is_empty(), "unexpected: {:?}", outcome.diagnostics);
    }

    #[test]
    fn resolving_for_an_unknown_device_produces_nothing() {
        let scene = scene_from(r#"{ "version": 1, "frames": [ {} ] }"#);
        let catalog = catalog();

        let outcome = Resolver::new(&catalog).resolve(
            &scene,
            &locale(),
            &DeviceId::new("nokia-3310").unwrap(),
            &StringTable::default(),
        );

        assert!(outcome.output.is_none());
    }

    #[test]
    fn expanding_a_pose_preset_reports_the_preset_it_came_from() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "device": { "pose": "iso-left" } } ] }"#,
        );
        let catalog = catalog();

        let outcome = Resolver::new(&catalog)
            .expand_at(&scene, &JsonPointer::new("/frames/0/device/pose").unwrap());

        let (value, provenance) = outcome.output.expect("the path expands");
        assert_eq!(value, ConcreteValue::Angles(pose_angles(PosePreset::IsoLeft)));
        assert_eq!(provenance, Provenance::Preset("iso-left".into()));
    }

    #[test]
    fn expanding_a_palette_token_reports_the_token_it_came_from() {
        let scene = scene_from(
            r##"{ "version": 1, "output": { "devices": ["test-device"] },
                  "theme": { "palette": { "accent": "#5B8CFF" } },
                  "frames": [ { "caption": { "color": "@accent" } } ] }"##,
        );
        let catalog = catalog();

        let outcome = Resolver::new(&catalog)
            .expand_at(&scene, &JsonPointer::new("/frames/0/caption/color").unwrap());

        let (value, provenance) = outcome.output.expect("the path expands");
        assert_eq!(value, ConcreteValue::Color(Rgba::parse_hex("#5B8CFF").unwrap()));
        assert_eq!(provenance, Provenance::Token(TokenName::new("accent").unwrap()));
    }

    #[test]
    fn expanding_an_auto_size_fails_because_only_layout_can_measure_it() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "size": "auto" } } ] }"#,
        );
        let catalog = catalog();

        let outcome = Resolver::new(&catalog)
            .expand_at(&scene, &JsonPointer::new("/frames/0/caption/size").unwrap());

        assert!(outcome.output.is_none());
        assert!(outcome.diagnostics[0].fix_hint.is_some());
    }

    #[test]
    fn expanding_a_path_that_does_not_exist_is_an_error() {
        let scene = scene_from(r#"{ "version": 1, "frames": [] }"#);
        let catalog = catalog();

        let outcome = Resolver::new(&catalog)
            .expand_at(&scene, &JsonPointer::new("/frames/9/caption").unwrap());

        assert!(outcome.output.is_none());
    }
}
