//! The §7 example document, laid out end to end.
//!
//! The domain crate already pins the example against the *schema*. This pins it
//! against the *pipeline*: parse → resolve → layout → slice, on the bundled
//! catalog and a real font, with no test doubles between the stages. It is the
//! guard on "the spec's own flagship document renders", which no unit test can
//! make on its own.

use std::sync::Arc;

use marquee_render::layout::{self, LaidOutSheet};
use marquee_render::ports::AssetSource;
use marquee_render::{AssetCache, DrawOp, FontSet, LayerEffect, PathData};
use marquee_scene::{
    AssetRef, DeviceCatalog, DeviceId, DiagnosticCode, JsonPointer, LocaleId, Outcome, Resolver,
    Scene, StringTable,
};

/// The same file the domain crate's schema test reads — one copy, so the two
/// cannot drift apart.
const SPEC_EXAMPLE: &str = include_str!("../../../docs/examples/spec-section-7.json");
const SANS: &[u8] = include_bytes!("../fonts/NotoSans-Regular.ttf");

/// Stands in for a host that has no files: every screenshot the example names
/// is missing. That is the interesting case for a layout test — it exercises
/// the degrade path (constraint #13) and the §9.2 pointers at once.
struct NoAssets;

impl AssetSource for NoAssets {
    fn bytes(&self, _asset: &AssetRef) -> Outcome<Arc<[u8]>> {
        Outcome::failed(Vec::new())
    }
}

fn fonts() -> FontSet {
    let mut fonts = FontSet::default();
    fonts.add_face(Arc::from(SANS), 0).output.expect("the bundled face parses");
    fonts
}

fn laid_out() -> (LaidOutSheet, Vec<marquee_scene::Diagnostic>) {
    laid_out_with(|_| {})
}

/// The example with one field changed — for the handful of behaviours §7's own
/// document does not happen to ask for.
fn laid_out_with(
    amend: impl FnOnce(&mut serde_json::Value),
) -> (LaidOutSheet, Vec<marquee_scene::Diagnostic>) {
    let mut document: serde_json::Value =
        serde_json::from_str(SPEC_EXAMPLE).expect("the spec example parses");
    amend(&mut document);

    let scene: Scene = serde_json::from_value(document).expect("the amended example is a scene");
    let catalog = DeviceCatalog::bundled();
    let resolved = Resolver::new(&catalog)
        .resolve(
            &scene,
            &LocaleId::new("en-US").unwrap(),
            &DeviceId::new("iphone-6.9").unwrap(),
            &StringTable::default(),
        )
        .output
        .expect("the spec example resolves");

    let assets = AssetCache::new(NoAssets);
    let outcome = layout::sheet(&resolved, &fonts(), &assets);

    (outcome.output.expect("a missing screenshot degrades, it does not stop layout"), outcome.diagnostics)
}

fn pointer(path: &str) -> JsonPointer {
    JsonPointer::new(path).unwrap()
}

#[test]
fn the_spec_example_lays_out_three_frames_on_one_sheet() {
    let (sheet, _) = laid_out();

    assert_eq!(sheet.draw_list.sheet.count, 3);
    assert_eq!(sheet.draw_list.sheet.width(), 1320.0 * 3.0);
}

#[test]
fn every_frame_publishes_bounds_for_its_caption_and_device() {
    let (sheet, _) = laid_out();

    for index in 0..3 {
        let frame = format!("/frames/{index}");
        assert!(sheet.bounds.contains_key(&pointer(&format!("{frame}/caption"))), "{frame} caption");
        assert!(sheet.bounds.contains_key(&pointer(&format!("{frame}/device"))), "{frame} device");
    }
}

#[test]
fn each_frames_elements_stay_inside_that_frame() {
    let (sheet, _) = laid_out();
    let width = 1320.0;

    for index in 0..3 {
        let device = sheet.bounds[&pointer(&format!("/frames/{index}/device"))];
        let frame_left = width * index as f32;
        assert!(device.x >= frame_left - 1.0, "frame {index} device starts left of its frame");
        assert!(device.right() <= frame_left + width + 1.0, "frame {index} device overruns");
    }
}

#[test]
fn the_defaults_auto_caption_size_is_computed_for_every_frame() {
    let (sheet, _) = laid_out();

    for index in 0..3 {
        let key = pointer(&format!("/frames/{index}/caption/size"));
        assert!(sheet.computed.contains_key(&key), "frame {index} inherits size: auto from defaults");
    }
}

#[test]
fn a_missing_screenshot_is_reported_at_the_slot_that_named_it() {
    let (_, diagnostics) = laid_out();

    let reported: Vec<&str> = diagnostics
        .iter()
        .filter(|d| matches!(d.code, DiagnosticCode::MissingAsset))
        .map(|d| d.path.as_str())
        .collect();
    assert_eq!(
        reported,
        vec!["/frames/0/device/source", "/frames/1/device/source", "/frames/2/device/source"]
    );
}

#[test]
fn the_hero_crop_frame_runs_its_device_past_the_content_box() {
    let (sheet, _) = laid_out();

    let hero = sheet.bounds[&pointer("/frames/2/device")];
    let caption_top = sheet.bounds[&pointer("/frames/0/caption")];
    assert!(hero.h > caption_top.h, "hero-crop is the preset that fills the frame");
}

#[test]
fn slicing_gives_each_frame_a_shorter_op_list_than_the_sheet() {
    let (sheet, _) = laid_out();

    let view = sheet.draw_list.frame_view(1);

    assert_eq!(view.size, marquee_scene::SizePx { w: 1320, h: 2868 });
    assert!(!view.ops.is_empty());
    assert!(view.ops.len() < sheet.draw_list.ops.len());
}

#[test]
fn the_shared_mesh_background_reaches_every_frame() {
    let (sheet, _) = laid_out();

    for index in 0..3 {
        assert!(!sheet.draw_list.frame_view(index).ops.is_empty(), "frame {index} draws nothing");
    }
}

/// Frames 0 and 1 of §7's example ask for `iso-left` and `tilt-right`; frame 2
/// inherits `flat` from `defaults`. Until Phase 4 all three drew flat, and two
/// of them said so in a diagnostic.
#[test]
fn the_examples_posed_frames_are_turned_and_its_flat_one_is_not() {
    let (sheet, diagnostics) = laid_out();

    let warped = |index: usize| {
        sheet
            .draw_list
            .frame_view(index)
            .ops
            .iter()
            .any(|op| matches!(op, DrawOp::Layer { effect: LayerEffect::Warp(_), .. }))
    };

    assert!(warped(0), "`iso-left` turns the device");
    assert!(warped(1), "`tilt-right` turns the device");
    assert!(!warped(2), "the frame inheriting `flat` needs no projection");
    assert!(
        !diagnostics.iter().any(|diagnostic| matches!(
            &diagnostic.code,
            DiagnosticCode::UnsupportedFeature { feature } if feature == "3D pose"
        )),
        "nothing about the pose is left unimplemented"
    );
}

/// The pose is a pass over the flat composition, so a turned device draws
/// exactly what the same device draws flat — asserted by switching the pose off
/// and comparing the group against the ops that replace it.
#[test]
fn a_turned_frame_carries_the_same_art_the_same_device_draws_flat() {
    let (sheet, _) = laid_out();
    let (flattened, _) = laid_out_with(|scene| {
        scene["frames"][0]["device"]["pose"] = serde_json::json!("flat");
    });

    let turned = sheet.draw_list.frame_view(0).ops;
    let Some(DrawOp::Layer { ops: inside, .. }) =
        turned.iter().find(|op| matches!(op, DrawOp::Layer { effect: LayerEffect::Warp(_), .. }))
    else {
        panic!("frame 0 is posed `iso-left`");
    };

    // The device's own ops, in the frame that no longer poses it: everything
    // between its shadow and the caption, which is what the warp wraps.
    let flat = flattened.draw_list.frame_view(0).ops;
    for op in inside.iter() {
        assert!(
            flat.contains(op),
            "the turned slab draws something the flat one does not: {op:?}"
        );
    }
    assert!(
        inside.iter().any(|op| matches!(op, DrawOp::PushClip { .. })),
        "including the screen's clip"
    );
}

/// §7's example gives every device a `soft` shadow, so the contact path — the
/// one whose design was revised late — is never exercised by it. This asks the
/// example for one.
#[test]
fn a_contact_shadow_on_a_posed_frame_is_cast_from_a_projected_patch() {
    let (sheet, _) = laid_out_with(|scene| {
        scene["frames"][0]["device"]["shadow"] = serde_json::json!("contact");
    });

    let ops = sheet.draw_list.frame_view(0).ops;
    let shadow = ops
        .iter()
        .find(|op| matches!(op, DrawOp::Layer { effect: LayerEffect::Opacity(_), .. }))
        .expect("a cast shadow is an opacity layer");

    let mut current = shadow;
    let path = loop {
        match current {
            DrawOp::Layer { ops, .. } => current = ops.first().expect("a shadow is never empty"),
            DrawOp::FillPath { path, .. } => break path,
            other => panic!("a shadow is layers around one fill, not {other:?}"),
        }
    };

    assert!(
        matches!(path, PathData::Quad(_)),
        "a posed device's shadow follows the pose, not its untilted outline: {path:?}"
    );
}

#[test]
fn laying_out_the_same_document_twice_produces_the_same_ops() {
    let (once, _) = laid_out();
    let (again, _) = laid_out();

    assert_eq!(once, again, "constraint #3 starts here — same document, same geometry");
}
