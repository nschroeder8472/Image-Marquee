//! The §7 example document, verbatim from `docs/spec.md`.
//!
//! If the schema drifts from the spec's own flagship example, this fails —
//! which is the cheapest possible guard on "the JSON contract is what §7 says
//! it is".

use marquee_scene::background::Background;
use marquee_scene::elements::{Shadow, ShadowPreset};
use marquee_scene::scene::{Layout, LayoutPreset, Scene};
use marquee_scene::values::{
    Dimension, NamedRegion, Pose, PosePreset, Rgba, SchemaVersion, TokenName,
};

const SPEC_EXAMPLE: &str = r##"{
  "version": 1,
  "meta": { "name": "EasyTranscribe launch", "locale": "en-US" },

  "output": {
    "devices": ["iphone-6.9", "ipad-13"],
    "format": "png",
    "naming": "fastlane"
  },

  "theme": {
    "palette": { "bg": "#0B1020", "accent": "#5B8CFF", "text": "#FFFFFF", "muted": "#9AA6C4" },
    "fonts": {
      "heading": { "family": "Inter", "weight": 700 },
      "body":    { "family": "Inter", "weight": 500 }
    },
    "fallbacks": ["Noto Sans", "Noto Color Emoji"]
  },

  "sheet": {
    "continuous": true,
    "background": {
      "type": "mesh",
      "seed": 4711,
      "base": "@bg",
      "blobs": [
        { "color": "@accent", "at": "10% 20%", "r": "55%" },
        { "color": "#8B5CF6", "at": "70% 80%", "r": "60%" }
      ],
      "overlays": [ { "type": "noise", "opacity": 0.05 } ]
    }
  },

  "defaults": {
    "layout": "caption-top",
    "caption": { "font": "@heading", "size": "auto", "maxLines": 2, "color": "@text" },
    "device": { "pose": "flat", "scale": 0.82, "shadow": "soft" }
  },

  "frames": [
    {
      "caption": { "text": "Every word, captured on device" },
      "subcaption": { "text": "Nothing leaves your iPhone", "color": "@muted" },
      "device": { "source": "shots/en-US/01-record.png", "pose": "iso-left" }
    },
    {
      "layout": "caption-bottom",
      "caption": { "text": "Speaker labels, automatically" },
      "device": { "source": "shots/en-US/02-diarize.png", "pose": "tilt-right" }
    },
    {
      "layout": "hero-crop",
      "caption": { "text": "Summaries you can trust" },
      "device": { "source": "shots/en-US/03-summary.png", "scale": 1.15, "anchor": "top" }
    }
  ]
}"##;

fn spec_example() -> Scene {
    serde_json::from_str(SPEC_EXAMPLE).expect("the spec's own example must parse")
}

#[test]
fn the_spec_example_parses_into_a_scene() {
    let scene = spec_example();

    assert_eq!(scene.version, SchemaVersion::CURRENT);
    assert_eq!(scene.frames.len(), 3);
}

#[test]
fn the_palette_carries_every_declared_token() {
    let scene = spec_example();

    let accent = scene.theme.palette.get(&TokenName::new("accent").unwrap());
    assert_eq!(scene.theme.palette.len(), 4);
    assert_eq!(accent, Some(&Rgba::parse_hex("#5B8CFF").unwrap()));
}

#[test]
fn the_fallback_chain_keeps_the_order_the_author_wrote() {
    let scene = spec_example();

    let order: Vec<&str> = scene.theme.fallbacks.iter().map(|f| f.as_str()).collect();
    assert_eq!(order, vec!["Noto Sans", "Noto Color Emoji"]);
}

#[test]
fn the_sheet_background_is_a_seeded_mesh() {
    let scene = spec_example();

    let Some(Background::Mesh { seed, blobs, .. }) = scene.sheet.background else {
        panic!("expected a mesh sheet background");
    };
    assert_eq!(seed.0, 4711);
    assert_eq!(blobs.len(), 2);
}

#[test]
fn a_mesh_blob_radius_parses_as_a_percentage() {
    let scene = spec_example();

    let Some(Background::Mesh { blobs, .. }) = scene.sheet.background else {
        panic!("expected a mesh sheet background");
    };
    assert_eq!(blobs[0].r, Dimension::Percent(55.0));
}

#[test]
fn defaults_carry_an_auto_caption_size_and_a_shadow_preset() {
    let scene = spec_example();

    let caption = scene.defaults.caption.expect("defaults declare a caption");
    let device = scene.defaults.device.expect("defaults declare a device");
    assert_eq!(caption.size, Some(Dimension::Auto));
    assert_eq!(device.shadow, Some(Shadow::Preset(ShadowPreset::Soft)));
}

#[test]
fn each_frame_overrides_only_what_differs() {
    let scene = spec_example();

    let first = &scene.frames[0];
    assert!(first.layout.is_none(), "frame 0 inherits the default layout");
    assert_eq!(
        scene.frames[1].layout,
        Some(Layout::Preset(LayoutPreset::CaptionBottom)),
        "frame 1 states its own layout"
    );
}

#[test]
fn a_frame_device_carries_its_pose_preset() {
    let scene = spec_example();

    let device = scene.frames[0].device.as_ref().expect("frame 0 declares a device");
    assert_eq!(device.pose, Some(Pose::Preset(PosePreset::IsoLeft)));
}

#[test]
fn a_frame_device_anchor_uses_the_named_region_vocabulary() {
    let scene = spec_example();

    let device = scene.frames[2].device.as_ref().expect("frame 2 declares a device");
    assert_eq!(device.anchor, Some(NamedRegion::Top));
}

#[test]
fn the_spec_example_survives_a_serialization_round_trip() {
    let original = spec_example();

    let round_tripped: Scene = serde_json::from_str(&serde_json::to_string(&original).unwrap())
        .expect("a serialized scene must parse back");

    assert_eq!(round_tripped, original);
}

/// The example nests `overlays` inside `background`; the schema places it as a
/// sibling of `background` at both sheet and frame level. The nested key is
/// therefore unknown — and unknown keys warn rather than fail (constraint #13),
/// so the document still parses and the mesh still renders.
#[test]
fn the_examples_nested_overlays_key_is_ignored_rather_than_fatal() {
    let scene = spec_example();

    assert!(scene.sheet.overlays.is_none());
    assert!(scene.sheet.background.is_some(), "the background survives the unknown key");
}
