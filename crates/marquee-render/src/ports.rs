//! What the renderer needs from whoever is hosting it, and the rules every
//! host applies to what it supplies.
//!
//! The ports are declared by the application layer and implemented by the
//! drivers: the native CLI reads the filesystem, the WASM driver serves bytes
//! the browser uploaded. Nothing here knows which.
//!
//! [`font_request`] and [`provision`] sit beside them because they are the half
//! of provisioning that must *not* differ by driver — which families a document
//! asks for, and what to do with the faces once a host has found them. The
//! finding is each driver's own; the rules are shared, because two copies of
//! them is two ways for the targets to disagree about a glyph.
//!
//! Two rules the blueprint fixed and that these signatures encode:
//!
//! * Hosts hand over **encoded** bytes, never decoded bitmaps. A host-side
//!   decode would let the browser's decoder and `image`'s decoder disagree, and
//!   byte-identical output across targets (constraint #3) would be gone.
//! * Font *provisioning* — fetching subsets, `marquee fonts add` — is not on
//!   this port. It stays in the drivers, so however §13.3 is answered it changes
//!   one implementation and no contract.

use std::sync::Arc;

use marquee_scene::{
    AssetRef, DeviceId, Diagnostic, DiagnosticCode, FamilyName, JsonPointer, LocaleId, Outcome,
    Scene,
};

use crate::fonts::{FontFaceInfo, FontSet};

/// Encoded file bytes for an asset, addressed as the document addresses it.
pub trait AssetSource {
    fn bytes(&self, asset: &AssetRef) -> Outcome<Arc<[u8]>>;
}

pub trait FontProvider {
    fn load(&self, request: &FontRequest) -> Outcome<FontSet>;

    /// Backs `marquee fonts list`. Returns what this host can supply, which is
    /// bundled faces plus `/data/fonts` — never the system's (constraint #4).
    fn available(&self) -> Vec<FontFaceInfo>;
}

/// The families a scene asks for, in the order the fallback walk must honour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontRequest {
    /// Every family named anywhere in the document.
    pub families: Vec<FamilyName>,
    /// `theme.fallbacks`, honoured as given. Never re-sorted, never
    /// `fontdb`-iterated (§6.3).
    pub fallbacks: Vec<FamilyName>,
    /// The face colour clusters fall back to. Optional because a Latin-only
    /// project need not carry ~10 MB of emoji.
    pub emoji: Option<FamilyName>,
}

/// How the emoji face is recognized among `theme.fallbacks`.
///
/// §7's schema has no field for it and §12 forbids reshaping the schema now, so
/// the family name is what identifies it — which is also how §6.3's own example
/// reads (`"fallbacks": ["Noto Sans", "Noto Color Emoji"]`).
const EMOJI_MARKER: &str = "emoji";

/// What the document asks the host to provision (§6.3).
///
/// Lives beside the port rather than in a driver: both the native CLI and the
/// WASM driver must ask for the same faces, and a document walk copied into two
/// drivers is two things to keep covering the schema.
///
/// Families are collected by walking the serialized document rather than the
/// typed tree — a `FontRef` can appear in a theme token, a caption, a badge or
/// whatever §7 grows next, and a typed walk stops covering the schema the first
/// time someone adds a field and forgets this function.
pub fn font_request(scene: &Scene) -> FontRequest {
    let mut families: Vec<FamilyName> = Vec::new();
    if let Ok(document) = serde_json::to_value(scene) {
        collect_families(&document, &mut families);
    }
    families.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    families.dedup();

    let emoji = scene
        .theme
        .fallbacks
        .iter()
        .find(|family| family.as_str().to_ascii_lowercase().contains(EMOJI_MARKER))
        .cloned();

    FontRequest { families, fallbacks: scene.theme.fallbacks.clone(), emoji }
}

/// Every `"family"` string anywhere in the document.
fn collect_families(value: &serde_json::Value, into: &mut Vec<FamilyName>) {
    match value {
        serde_json::Value::Object(fields) => {
            for (key, child) in fields {
                if key == "family"
                    && let Some(name) = child.as_str()
                    && let Ok(family) = FamilyName::new(name)
                {
                    into.push(family);
                }
                collect_families(child, into);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_families(item, into);
            }
        }
        _ => {}
    }
}

/// Applies a document's request to a set that already holds the host's faces.
///
/// The face *list* is the driver's business — the CLI reads `fonts/`, the WASM
/// driver serves what the browser uploaded — but everything after it is §6.3's
/// rules, and those must not differ by target. Two copies of "honour the
/// fallback order, find the emoji face, warn about a family nobody supplied"
/// is two things to keep in step with constraint #2's byte-identical promise.
pub fn provision(fonts: &mut FontSet, request: &FontRequest) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();

    fonts.set_fallbacks(request.fallbacks.clone());
    if let Some(emoji) = &request.emoji
        && !fonts.set_emoji(emoji)
    {
        diagnostics.push(missing_face(format!(
            "'{emoji}' is named as the emoji face but was not supplied"
        )));
    }

    // Hoisted: `available()` clones every face's info, and asking it once per
    // requested family made that quadratic for no reason.
    let installed = fonts.available();
    for family in &request.families {
        if installed.iter().all(|face| !face.family.as_str().eq_ignore_ascii_case(family.as_str())) {
            diagnostics.push(missing_face(format!(
                "the document asks for '{family}', which was not supplied"
            )));
        }
    }

    diagnostics
}

/// A face the document names and the host does not have.
///
/// A warning, not an error: the fallback chain still draws the text, and
/// constraint #13 says a document that asks for something missing still
/// renders. The path is empty because a `FontRequest` addresses no slot — the
/// caller that knows the document stamps it.
fn missing_face(message: String) -> Diagnostic {
    Diagnostic::warning(
        JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is valid"),
        DiagnosticCode::GlyphCoverage { codepoints: Vec::new() },
        message,
    )
    .with_hint("supply the face — `marquee fonts add`, or drop the file in the project's fonts/")
}

/// Where a rendered frame goes.
///
/// Separate from `SceneStore` because the two have different implementors: the
/// WASM driver loads and saves documents but hands finished PNGs to the browser
/// rather than writing them anywhere.
pub trait OutputSink {
    fn write(&self, target: &OutputTarget, bytes: &[u8]) -> Outcome<()>;
}

/// Identifies one exported image. The sink owns the naming scheme, because
/// fastlane's directory layout is a filesystem convention rather than a
/// rendering one.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputTarget {
    pub locale: LocaleId,
    pub device: DeviceId,
    pub index: usize,
    pub slug: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use marquee_scene::parse_scene;

    const MINIMAL: &[u8] = br#"{
        "version": 1,
        "output": { "devices": ["iphone-6.9"] },
        "theme": { "fonts": { "heading": { "family": "Inter", "weight": 700 } },
                   "fallbacks": ["Noto Sans", "Noto Color Emoji"] },
        "frames": [ { "caption": { "text": "Hello" } } ]
    }"#;

    fn scene_of(bytes: &[u8]) -> Scene {
        parse_scene(bytes).output.expect("the fixture parses").0
    }

    #[test]
    fn the_font_request_collects_families_from_anywhere_in_the_document() {
        let request = font_request(&scene_of(MINIMAL));

        assert!(request.families.iter().any(|family| family.as_str() == "Inter"));
    }

    #[test]
    fn the_font_request_keeps_the_fallback_order_the_theme_gave() {
        let request = font_request(&scene_of(MINIMAL));

        assert_eq!(request.fallbacks.len(), 2);
        assert_eq!(request.fallbacks[0].as_str(), "Noto Sans");
    }

    #[test]
    fn the_emoji_face_is_recognized_by_its_family_name() {
        let request = font_request(&scene_of(MINIMAL));

        assert_eq!(request.emoji.expect("named in fallbacks").as_str(), "Noto Color Emoji");
    }

    #[test]
    fn a_theme_with_no_emoji_fallback_asks_for_none() {
        let plain = scene_of(
            br#"{ "version": 1, "output": { "devices": ["iphone-6.9"] },
                  "theme": { "fallbacks": ["Noto Sans"] }, "frames": [ {} ] }"#,
        );

        assert!(font_request(&plain).emoji.is_none(), "a Latin project carries no emoji face");
    }
}
