//! The things a frame contains: text blocks with their boxes, and the device
//! mockup.
//!
//! Every field is `Option` — a frame states only what differs from `defaults`,
//! and the cascade fills the rest (§7).

use serde::{Deserialize, Serialize};

use crate::values::{
    AssetRef, ColorRef, Degrees, Dimension, FontRef, Inset, NamedRegion, Point, Pose, Position,
    StringKey,
};

/// Where an element is pinned relative to its own bounds. Nine regions, the
/// same vocabulary `Position` already uses — a device anchored `top` and a
/// caption placed `top` mean the same thing, so they share a type.
pub type Anchor = NamedRegion;

// -------------------------------------------------------------------- text --

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TextBlock {
    /// Literal text. When `key` is also set the localized lookup wins, and
    /// resolution reports a `ConflictingFields` warning rather than discarding
    /// authored content silently.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Lookup into `strings/{locale}.json` (§11).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<StringKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<FontRef>,
    /// `Dimension::Auto` here is the §6.5 autoFit case — layout computes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Dimension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    /// Prefer visually balanced line breaks over greedy fill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<TextFill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Stroke>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Degrees>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    /// The container behind the text — how you get "text in a red box" (§8.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#box: Option<BoxSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// How glyph interiors are painted. `color` covers the common case; this is the
/// escape hatch for gradient and image-clipped type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum TextFill {
    Solid { color: ColorRef },
    Gradient { stops: Vec<crate::background::GradientStop>, angle: Degrees },
    ClippedImage { src: AssetRef },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Stroke {
    pub width: f32,
    pub color: ColorRef,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BoxSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<ColorRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill_opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<Dimension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub padding: Option<Inset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_width: Option<Dimension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_color: Option<ColorRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<BoxFit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BoxFit {
    /// Shrink to the text.
    Hug,
    /// Keep the authored size.
    Fixed,
    /// Span the frame's content width.
    FullWidth,
}

// ------------------------------------------------------------------ shadow --

/// A drop shadow: a preset name, or the values it expands to.
///
/// Same semantic/concrete pairing as `Pose` and `ColorRef`, so §8.2's
/// expansion-on-touch is a variant swap rather than a special case.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Shadow {
    Preset(ShadowPreset),
    Concrete(ShadowSpec),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ShadowPreset {
    None,
    Soft,
    Medium,
    Hard,
    /// The device-meets-surface shadow of §5.3, driven by `elevation`.
    Contact,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ShadowSpec {
    pub offset: Point,
    pub blur: f32,
    #[serde(default)]
    pub spread: f32,
    pub opacity: f32,
    pub color: ColorRef,
    /// Height above the surface, in the same units as `thickness`. Drives the
    /// contact shadow's falloff.
    #[serde(default)]
    pub elevation: f32,
}

// ------------------------------------------------------------------ device --

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeviceElement {
    /// The screenshot. The one field in the whole schema with no default (§7).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<AssetRef>,
    /// Trim applied to the source before it is placed — status bars, chrome.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_inset: Option<Inset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Pose>,
    /// §8.3's stated range, single-sourced here for the same reason as the
    /// pose angles: the inspector's slider reads it out of the schema.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.2, max = 2.0))]
    pub scale: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Anchor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thickness: Option<Dimension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bezel_color: Option<ColorRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bezel_width: Option<Dimension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<Dimension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glare: Option<Glare>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
    /// Photoreal escape hatch (§5.2): a bezel image instead of the procedural
    /// mockup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bezel_image: Option<BezelImage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Glare {
    pub opacity: f32,
    pub angle: Degrees,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BezelImage {
    pub src: AssetRef,
    /// Where the screen sits inside the bezel artwork.
    pub screen_inset: Inset,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::{PosePreset, TokenName};

    fn text_block(json: &str) -> TextBlock {
        serde_json::from_str(json).expect("fixture should parse")
    }

    #[test]
    fn a_caption_states_only_what_it_overrides() {
        let caption = text_block(r#"{ "text": "Every word, captured on device" }"#);

        assert_eq!(caption.text.as_deref(), Some("Every word, captured on device"));
        assert!(caption.font.is_none(), "unstated fields must stay open for the cascade");
    }

    #[test]
    fn caption_fields_use_camel_case_keys() {
        let caption = text_block(r#"{ "maxLines": 2, "lineHeight": 1.2, "letterSpacing": -0.5 }"#);

        assert_eq!(caption.max_lines, Some(2));
        assert_eq!(caption.line_height, Some(1.2));
        assert_eq!(caption.letter_spacing, Some(-0.5));
    }

    #[test]
    fn the_box_field_keeps_its_json_name_despite_being_a_rust_keyword() {
        let caption = text_block(r#"{ "box": { "fillOpacity": 0.8 } }"#);

        assert_eq!(caption.r#box.and_then(|b| b.fill_opacity), Some(0.8));
    }

    #[test]
    fn a_shadow_preset_parses_as_the_semantic_form() {
        let shadow: Shadow = serde_json::from_str("\"soft\"").unwrap();

        assert_eq!(shadow, Shadow::Preset(ShadowPreset::Soft));
    }

    #[test]
    fn a_shadow_object_parses_as_the_concrete_form() {
        let shadow: Shadow = serde_json::from_str(
            r##"{ "offset": { "x": 0, "y": 24 }, "blur": 48, "opacity": 0.35, "color": "#000000" }"##,
        )
        .unwrap();

        assert_eq!(
            shadow,
            Shadow::Concrete(ShadowSpec {
                offset: Point { x: 0.0, y: 24.0 },
                blur: 48.0,
                spread: 0.0,
                opacity: 0.35,
                color: ColorRef::Literal(crate::values::Rgba::OPAQUE_BLACK),
                elevation: 0.0,
            })
        );
    }

    #[test]
    fn a_device_element_parses_its_source_and_pose() {
        let device: DeviceElement =
            serde_json::from_str(r#"{ "source": "shots/en-US/01.png", "pose": "iso-left" }"#)
                .unwrap();

        assert_eq!(device.pose, Some(Pose::Preset(PosePreset::IsoLeft)));
        assert_eq!(device.source.map(|s| s.as_str().to_owned()), Some("shots/en-US/01.png".into()));
    }

    #[test]
    fn a_device_anchor_uses_the_named_region_vocabulary() {
        let device: DeviceElement = serde_json::from_str(r#"{ "anchor": "top" }"#).unwrap();

        assert_eq!(device.anchor, Some(NamedRegion::Top));
    }

    #[test]
    fn a_text_fill_gradient_carries_its_stops() {
        let fill: TextFill = serde_json::from_str(
            r#"{ "type": "gradient", "stops": [ { "color": "@accent", "at": 0 } ], "angle": 45 }"#,
        )
        .unwrap();

        let TextFill::Gradient { stops, .. } = fill else {
            panic!("expected a gradient fill");
        };
        assert_eq!(stops[0].color, ColorRef::Token(TokenName::new("accent").unwrap()));
    }
}
