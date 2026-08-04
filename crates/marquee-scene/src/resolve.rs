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

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::background::Background;
use crate::devices::{DeviceCatalog, DeviceSpec};
use crate::diagnostics::{Diagnostic, DiagnosticCode, Outcome};
use crate::elements::TextFill;
use crate::scene::{FrameSpec, Layout, Scene, SheetSpec};
use crate::values::{
    Degrees, DeviceId, Dimension, JsonPointer, LocaleId, NamedRegion, Point, Pose, PoseAngles,
    PosePreset, Position, Rgba, SizePx, StringKey, TokenName,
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
///
/// Externally tagged, matching [`crate::SemanticOrigin`]: several variants are
/// bare strings, so an untagged enum would resolve every one of them to the
/// first variant.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Provenance {
    Literal,
    /// Named preset — a pose, a layout, or one of the nine regions. Owned
    /// rather than `&'static str`: the name is read back out of the document.
    Preset(String),
    Token(TokenName),
    Auto,
    Cascaded,
}

/// Serialized because §8.2's write-back and the inspector's expansion-on-touch
/// both read these across the WASM boundary.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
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

        let mut context = Expansion { scene, strings, diagnostics: Vec::new() };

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
            Ok(mut sheet) => {
                concretize_sheet(&mut sheet, spec.screen);
                localize_sheet(&mut sheet, locale);
                sheet
            }
            Err(diagnostic) => {
                context.diagnostics.push(diagnostic);
                return Outcome::failed(context.diagnostics);
            }
        };

        let mut frames = Vec::with_capacity(expanded_frames.len());
        for (at, value) in expanded_frames {
            match typed::<FrameSpec>(value, &at) {
                Ok(mut frame) => {
                    concretize_frame(&mut frame, spec.screen);
                    localize_frame(&mut frame, locale);
                    frames.push(frame);
                }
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

    /// Only `@token` references are rewritten in the untyped document.
    ///
    /// Presets and named regions deliberately are **not**. They carry no sigil,
    /// so an untyped walk cannot tell `"hero-crop"` the layout from
    /// `"hero-crop"` the pose, or `"top"` the anchor from `"top"` the position —
    /// and a caption reading "center" would be rewritten into a coordinate pair.
    /// Those forms are expanded after typing, where the slot is known
    /// ([`concretize_frame`]).
    fn expand_string(&mut self, raw: &str, at: &JsonPointer) -> Value {
        match raw.strip_prefix('@') {
            Some(name) => self.expand_token(name, raw, at),
            None => Value::String(raw.to_owned()),
        }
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

/// Rewrites every asset path in a frame for the run's locale (§11).
///
/// A typed pass, deliberately — not part of the untyped walk that expands
/// `@tokens`. `{locale}` carries a marker, so an untyped rewrite would be
/// *possible*; it would also rewrite a caption reading "Save {locale} files",
/// because only the typed slot knows a path from prose. That is the same
/// collision that keeps poses and named regions out of the untyped pass.
fn localize_frame(frame: &mut FrameSpec, locale: &LocaleId) {
    if let Some(background) = frame.background.as_mut() {
        localize_background(background, locale);
    }
    for text in [frame.caption.as_mut(), frame.subcaption.as_mut()].into_iter().flatten() {
        if let Some(TextFill::ClippedImage { src }) = text.fill.as_mut() {
            *src = src.for_locale(locale);
        }
    }
    if let Some(device) = frame.device.as_mut() {
        if let Some(source) = device.source.as_mut() {
            *source = source.for_locale(locale);
        }
        if let Some(bezel) = device.bezel_image.as_mut() {
            bezel.src = bezel.src.for_locale(locale);
        }
    }
}

fn localize_sheet(sheet: &mut SheetSpec, locale: &LocaleId) {
    if let Some(background) = sheet.background.as_mut() {
        localize_background(background, locale);
    }
}

fn localize_background(background: &mut Background, locale: &LocaleId) {
    if let Background::Image { src, .. } = background {
        *src = src.for_locale(locale);
    }
}

/// Expands the sigil-less semantic forms — poses, named regions, percentage
/// pairs — now that the document is typed and each slot's meaning is known.
///
/// Typed rather than a walk over the JSON, because these forms are ordinary
/// strings: `"hero-crop"` names a layout in one slot and a pose in another, and
/// a caption may legitimately read "center". A slot that this misses stays
/// semantic and is resolved by whoever reads it against a concrete area —
/// which is why the guarantee is documented on [`ResolvedScene`] and asserted
/// there, rather than assumed everywhere downstream.
fn concretize_frame(frame: &mut FrameSpec, size: SizePx) {
    if let Some(Layout::Custom(custom)) = frame.layout.as_mut() {
        for position in
            [&mut custom.caption_at, &mut custom.subcaption_at, &mut custom.device_at]
        {
            concretize_position(position, size);
        }
    }
    if let Some(background) = frame.background.as_mut() {
        concretize_background(background, size);
    }
    for text in [frame.caption.as_mut(), frame.subcaption.as_mut()].into_iter().flatten() {
        if let Some(position) = text.position.as_mut() {
            concretize_position(position, size);
        }
    }
    if let Some(device) = frame.device.as_mut() {
        if let Some(pose) = device.pose.as_mut() {
            concretize_pose(pose);
        }
        if let Some(position) = device.position.as_mut() {
            concretize_position(position, size);
        }
    }
}

fn concretize_sheet(sheet: &mut SheetSpec, size: SizePx) {
    if let Some(background) = sheet.background.as_mut() {
        concretize_background(background, size);
    }
}

fn concretize_background(background: &mut Background, size: SizePx) {
    match background {
        Background::RadialGradient { at, .. } | Background::ConicGradient { at, .. } => {
            concretize_position(at, size);
        }
        Background::Image { pan, .. } => concretize_position(pan, size),
        Background::Mesh { blobs, .. } => {
            for blob in blobs {
                concretize_position(&mut blob.at, size);
            }
        }
        Background::Solid { .. } | Background::LinearGradient { .. } | Background::Pattern { .. } => {}
    }
}

fn concretize_pose(pose: &mut Pose) {
    if let Pose::Preset(preset) = *pose {
        *pose = Pose::Concrete(pose_angles(preset));
    }
}

/// A position becomes `Xy` in pixels, measured against the frame.
///
/// `Dimension::Auto` inside a pair has no reference to resolve against and is
/// left for layout, which is the stage that knows how big the element is.
fn concretize_position(position: &mut Position, size: SizePx) {
    let axes = (size.w as f32, size.h as f32);
    let px = |dimension: Dimension, reference: f32| {
        dimension.to_px(reference).map_or(dimension, Dimension::Px)
    };

    *position = match *position {
        Position::Named(region) => {
            let (fx, fy) = region.unit_fractions();
            Position::Xy { x: Dimension::Px(fx * axes.0), y: Dimension::Px(fy * axes.1) }
        }
        Position::Parsed(pair) => {
            Position::Xy { x: px(pair.x, axes.0), y: px(pair.y, axes.1) }
        }
        Position::Xy { x, y } => Position::Xy { x: px(x, axes.0), y: px(y, axes.1) },
    };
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


fn root() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{Bezel, DeviceSpec};
    use crate::elements::TextBlock;
    use crate::values::{AssetRef, Pose, SizePx};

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

    /// §11: one document, every locale, each reading its own screenshots.
    fn resolved_for(json: &str, tag: &str) -> ResolvedScene {
        let catalog = catalog();
        Resolver::new(&catalog)
            .resolve(
                &scene_from(json),
                &LocaleId::new(tag).unwrap(),
                &device(),
                &StringTable::default(),
            )
            .output
            .expect("resolves")
    }

    fn device_source(resolved: &ResolvedScene, index: usize) -> String {
        resolved.frames[index]
            .device
            .as_ref()
            .and_then(|device| device.source.as_ref())
            .expect("frame declares a screenshot")
            .to_string()
    }

    const LOCALIZED_SHOT: &str = r#"{ "version": 1, "output": { "devices": ["test-device"] },
         "frames": [ { "device": { "source": "shots/{locale}/01.png" } } ] }"#;

    #[test]
    fn a_screenshot_path_resolves_into_the_locale_being_rendered() {
        let resolved = resolved_for(LOCALIZED_SHOT, "ja-JP");

        assert_eq!(device_source(&resolved, 0), "shots/ja-JP/01.png");
    }

    #[test]
    fn the_same_document_reads_a_different_directory_for_each_locale() {
        // The failure this replaces: a second locale silently re-using the
        // first one's screenshots.
        let english = resolved_for(LOCALIZED_SHOT, "en-US");
        let japanese = resolved_for(LOCALIZED_SHOT, "ja-JP");

        assert_ne!(device_source(&english, 0), device_source(&japanese, 0));
    }

    #[test]
    fn a_path_without_the_placeholder_is_left_exactly_as_written() {
        let plain = r#"{ "version": 1, "output": { "devices": ["test-device"] },
             "frames": [ { "device": { "source": "shots/01.png" } } ] }"#;

        let resolved = resolved_for(plain, "ja-JP");

        assert_eq!(device_source(&resolved, 0), "shots/01.png", "documents predating §11 still work");
    }

    #[test]
    fn every_occurrence_of_the_placeholder_is_replaced() {
        let twice = r#"{ "version": 1, "output": { "devices": ["test-device"] },
             "frames": [ { "device": { "source": "shots/{locale}/{locale}-01.png" } } ] }"#;

        let resolved = resolved_for(twice, "de-DE");

        assert_eq!(device_source(&resolved, 0), "shots/de-DE/de-DE-01.png");
    }

    #[test]
    fn a_caption_that_happens_to_contain_the_placeholder_is_left_alone() {
        // The reason this expansion is a typed pass: prose is not a path, and
        // an untyped walk cannot tell them apart.
        let prose = r#"{ "version": 1, "output": { "devices": ["test-device"] },
             "frames": [ { "caption": { "text": "Save {locale} files" } } ] }"#;

        let resolved = resolved_for(prose, "fr-FR");

        assert_eq!(caption_of(&resolved, 0).text.as_deref(), Some("Save {locale} files"));
    }

    #[test]
    fn every_kind_of_asset_path_is_localized_not_only_the_screenshot() {
        let everywhere = r#"{ "version": 1, "output": { "devices": ["test-device"] },
             "sheet": { "background": { "type": "image", "src": "art/{locale}/back.png" } },
             "frames": [ {
                "background": { "type": "image", "src": "art/{locale}/frame.png" },
                "caption": { "text": "hi", "fill": { "type": "clipped-image", "src": "art/{locale}/fill.png" } },
                "device": { "source": "shots/{locale}/01.png",
                            "bezelImage": { "src": "bezels/{locale}/phone.png",
                                            "screenInset": { "top": 1, "right": 1, "bottom": 1, "left": 1 } } }
             } ] }"#;

        let resolved = resolved_for(everywhere, "ko-KR");

        let left = unexpanded(&resolved);
        assert!(left.is_empty(), "these paths would read files that do not exist: {left:?}");
        assert_eq!(device_source(&resolved, 0), "shots/ko-KR/01.png");
    }

    /// Every string in a resolved scene that still carries the placeholder.
    ///
    /// Walks the serialized document rather than its `Debug` rendering: what
    /// reaches `AssetSource` is the serialized form, and a field whose `Debug`
    /// differs from it would make the dump agree while the render fails.
    fn unexpanded(resolved: &ResolvedScene) -> Vec<String> {
        fn walk(value: &Value, found: &mut Vec<String>) {
            match value {
                Value::String(text) if text.contains(AssetRef::LOCALE_PLACEHOLDER) => {
                    found.push(text.clone());
                }
                Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
                Value::Object(fields) => fields.values().for_each(|field| walk(field, found)),
                _ => {}
            }
        }

        // `ResolvedScene` is not `Serialize` — its sheet and frames are, and
        // between them they hold every asset slot the schema declares, which
        // the test below is what keeps true.
        let document = serde_json::json!({ "sheet": resolved.sheet, "frames": resolved.frames });
        let mut found = Vec::new();
        walk(&document, &mut found);
        found
    }

    /// The slots this list names are the ones `localize_frame` and
    /// `localize_sheet` between them must reach.
    ///
    /// Derived from the schema rather than from the fixture above, for the
    /// reason `check_ranges` reads the schema instead of naming fields: a
    /// fixture only proves what it happens to contain, so a fifth asset slot
    /// added later would ship unlocalized and silent. This fails instead, and
    /// names the slot.
    #[test]
    fn the_schema_declares_exactly_the_asset_slots_localization_covers() {
        fn walk(value: &Value, at: String, found: &mut Vec<String>) {
            match value {
                Value::Object(fields) => {
                    if fields.get("$ref").and_then(Value::as_str) == Some("#/$defs/AssetRef") {
                        found.push(at.clone());
                    }
                    for (key, child) in fields {
                        walk(child, format!("{at}/{key}"), found);
                    }
                }
                Value::Array(items) => {
                    for (index, item) in items.iter().enumerate() {
                        walk(item, format!("{at}/{index}"), found);
                    }
                }
                _ => {}
            }
        }

        let schema = serde_json::to_value(Scene::json_schema()).expect("the schema serializes");
        let mut slots = Vec::new();
        walk(&schema, String::new(), &mut slots);
        slots.sort();

        assert_eq!(
            slots,
            [
                "/$defs/Background/oneOf/5/properties/src",
                "/$defs/BezelImage/properties/src",
                "/$defs/DeviceElement/properties/source/anyOf/0",
                "/$defs/TextFill/oneOf/2/properties/src",
            ],
            "an asset slot appeared or moved — teach `localize_frame` about it, \
             add it to the fixture above, and then update this list"
        );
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

    /// Regression: expansion used to rewrite *any* string that parsed as a
    /// preset or a region, wherever it appeared. `"hero-crop"` is both a layout
    /// preset and a pose preset, so the spec's own §7 example stopped resolving.
    #[test]
    fn a_layout_preset_is_not_mistaken_for_the_pose_preset_of_the_same_name() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "layout": "hero-crop" } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        assert_eq!(
            resolved.frames[0].layout,
            Some(crate::scene::Layout::Preset(crate::scene::LayoutPreset::HeroCrop))
        );
    }

    /// Regression: `anchor` names one of the nine regions and must *stay* a
    /// region — it says which part of the element is pinned, not where.
    #[test]
    fn an_anchor_stays_a_named_region() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "device": { "anchor": "top" } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        let anchor = resolved.frames[0].device.as_ref().and_then(|device| device.anchor);
        assert_eq!(anchor, Some(NamedRegion::Top));
    }

    /// Regression: a caption may legitimately read "center", and rewriting it
    /// into a coordinate pair both destroyed authored text and failed the
    /// re-typing of the frame.
    #[test]
    fn a_caption_that_reads_like_a_region_is_left_alone() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "text": "center" } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        assert_eq!(caption_of(&resolved, 0).text.as_deref(), Some("center"));
    }

    #[test]
    fn a_percentage_inside_the_object_position_form_is_also_resolved() {
        let scene = scene_from(
            r#"{ "version": 1, "output": { "devices": ["test-device"] },
                 "frames": [ { "caption": { "position": { "x": "50%", "y": 120 } } } ] }"#,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        assert_eq!(
            caption_of(&resolved, 0).position,
            Some(crate::values::Position::Xy {
                x: Dimension::Px(500.0),
                y: Dimension::Px(120.0)
            })
        );
    }

    #[test]
    fn a_mesh_blob_position_is_resolved_like_any_other() {
        let scene = scene_from(
            r##"{ "version": 1, "output": { "devices": ["test-device"] },
                  "sheet": { "background": { "type": "mesh", "seed": 1, "base": "#000000",
                             "blobs": [ { "color": "#FFFFFF", "at": "10% 20%", "r": "40%" } ] } },
                  "frames": [ {} ] }"##,
        );

        let resolved = resolve(&scene, &StringTable::default()).output.expect("resolves");

        let Some(Background::Mesh { blobs, .. }) = resolved.sheet.background else {
            panic!("expected a mesh background");
        };
        assert_eq!(
            blobs[0].at,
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
