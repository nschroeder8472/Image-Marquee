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
use marquee_render::{AssetCache, FontSet};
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
    let scene: Scene = serde_json::from_str(SPEC_EXAMPLE).expect("the spec example parses");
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

#[test]
fn laying_out_the_same_document_twice_produces_the_same_ops() {
    let (once, _) = laid_out();
    let (again, _) = laid_out();

    assert_eq!(once, again, "constraint #3 starts here — same document, same geometry");
}
