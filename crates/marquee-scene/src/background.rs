//! Backgrounds and the overlays that stack on top of them.
//!
//! Overlays are a sibling of `background`, never a field inside it, at both the
//! sheet and frame level. A background is a fill; overlays sit over whatever
//! surface was composed, so nesting them would discard the stack every time the
//! author switched fill type.

use serde::{Deserialize, Serialize};

use crate::values::{AssetRef, ColorRef, Degrees, Dimension, Position, Seed};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Background {
    Solid {
        color: ColorRef,
    },
    LinearGradient {
        stops: Vec<GradientStop>,
        #[serde(default)]
        angle: Degrees,
    },
    RadialGradient {
        stops: Vec<GradientStop>,
        at: Position,
        r: Dimension,
    },
    ConicGradient {
        stops: Vec<GradientStop>,
        at: Position,
        #[serde(default)]
        from: Degrees,
    },
    Mesh {
        seed: Seed,
        base: ColorRef,
        blobs: Vec<MeshBlob>,
    },
    Image {
        src: AssetRef,
        #[serde(default)]
        fit: ImageFit,
        #[serde(default = "Position::center")]
        pan: Position,
        #[serde(default = "neutral")]
        zoom: f32,
        #[serde(default)]
        blur: f32,
        #[serde(default = "neutral")]
        brightness: f32,
        #[serde(default = "neutral")]
        saturation: f32,
    },
    Pattern {
        kind: PatternKind,
        spacing: Dimension,
        thickness: Dimension,
        color: ColorRef,
        #[serde(default)]
        angle: Degrees,
    },
}

/// The identity value for a multiplicative adjustment — zoom, brightness,
/// saturation, grain. Named for what it means rather than what it is.
fn neutral() -> f32 {
    1.0
}

/// One stop on a gradient ramp. `at` is a 0…1 offset along the ramp.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct GradientStop {
    pub color: ColorRef,
    pub at: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MeshBlob {
    pub color: ColorRef,
    pub at: Position,
    pub r: Dimension,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ImageFit {
    #[default]
    Cover,
    Contain,
    /// Spans the whole sheet rather than one frame — the panorama case (§5.1).
    Panorama,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PatternKind {
    Dots,
    Lines,
    Grid,
    Crosshatch,
}

/// A stackable effect drawn over a composed surface (§5.4).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Overlay {
    Noise {
        #[serde(default)]
        opacity: f32,
        #[serde(default = "neutral")]
        grain: f32,
        #[serde(default)]
        seed: Seed,
    },
    Vignette {
        intensity: f32,
        radius: f32,
        softness: f32,
    },
    Scrim {
        direction: ScrimDirection,
        strength: f32,
    },
    Blur {
        sigma: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ScrimDirection {
    Top,
    Bottom,
    Left,
    Right,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::{NamedRegion, TokenName};

    fn parse(json: &str) -> Background {
        serde_json::from_str(json).expect("fixture should parse")
    }

    #[test]
    fn a_mesh_background_parses_with_its_blobs() {
        let background = parse(
            r#"{
                "type": "mesh",
                "seed": 4711,
                "base": "@bg",
                "blobs": [ { "color": "@accent", "at": "10% 20%", "r": "55%" } ]
            }"#,
        );

        let Background::Mesh { seed, blobs, .. } = background else {
            panic!("expected a mesh background");
        };
        assert_eq!(seed, Seed(4711));
        assert_eq!(blobs.len(), 1);
    }

    #[test]
    fn an_image_background_defaults_its_adjustment_sliders_to_neutral() {
        let background = parse(r#"{ "type": "image", "src": "bg/hero.png" }"#);

        let Background::Image { zoom, brightness, saturation, blur, pan, .. } = background else {
            panic!("expected an image background");
        };
        assert_eq!((zoom, brightness, saturation, blur), (1.0, 1.0, 1.0, 0.0));
        assert_eq!(pan, Position::Named(NamedRegion::Center));
    }

    #[test]
    fn a_solid_background_resolves_its_color_token() {
        let background = parse(r#"{ "type": "solid", "color": "@bg" }"#);

        let Background::Solid { color } = background else {
            panic!("expected a solid background");
        };
        assert_eq!(color, ColorRef::Token(TokenName::new("bg").unwrap()));
    }

    #[test]
    fn a_noise_overlay_parses_with_only_the_field_the_author_wrote() {
        let overlay: Overlay =
            serde_json::from_str(r#"{ "type": "noise", "opacity": 0.05 }"#).unwrap();

        assert_eq!(overlay, Overlay::Noise { opacity: 0.05, grain: 1.0, seed: Seed(0) });
    }

    #[test]
    fn a_background_survives_a_serialization_round_trip() {
        let original = parse(r#"{ "type": "linear-gradient", "stops": [], "angle": 90.0 }"#);

        let round_tripped = parse(&serde_json::to_string(&original).unwrap());

        assert_eq!(round_tripped, original);
    }
}
