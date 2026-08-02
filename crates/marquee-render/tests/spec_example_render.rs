//! The §7 example document, all the way to a submittable PNG.
//!
//! `spec_example_layout.rs` stops at the op list; this one carries the same
//! document through `raster::render` and `encode::png`. It is the guard on the
//! two claims no unit test can make on its own: that the spec's flagship
//! document produces a file App Store Connect would accept (§5.5, constraint
//! #14), and that the same document produces the same bytes twice (constraint
//! #3).

use std::sync::{Arc, OnceLock};

use marquee_render::ports::AssetSource;
use marquee_render::{AssetCache, FontSet, encode, layout, raster};
use marquee_scene::{
    AssetRef, ComplianceProfile, DeviceCatalog, DeviceId, LocaleId, Outcome, Resolver, Scene,
    SizePx, StringTable,
};

const SPEC_EXAMPLE: &str = include_str!("../../../docs/examples/spec-section-7.json");
const SANS: &[u8] = include_bytes!("../fonts/NotoSans-Regular.ttf");

/// The device the example targets, at the size App Store Connect requires.
const FRAME: SizePx = SizePx { w: 1320, h: 2868 };

/// A host with no screenshots — the same stand-in the layout test uses, so
/// both tests exercise the degrade path constraint #13 requires.
struct NoAssets;

impl AssetSource for NoAssets {
    fn bytes(&self, _asset: &AssetRef) -> Outcome<Arc<[u8]>> {
        Outcome::failed(Vec::new())
    }
}

/// Rendering a 1320 × 2868 frame is the expensive part of this file, and every
/// test in it wants the same three frames. Rendered once for the whole binary:
/// whichever test arrives first pays, the rest read.
///
/// The three go in parallel. Sharing them serializes work the test harness used
/// to overlap, so doing less of it is only a win if what remains still runs at
/// once — which is also §5.1's own claim about frames, exercised for free.
fn png_of(index: usize) -> &'static [u8] {
    static FRAMES: OnceLock<Vec<Vec<u8>>> = OnceLock::new();

    &FRAMES.get_or_init(|| {
        std::thread::scope(|scope| {
            let workers: Vec<_> =
                (0..3).map(|index| scope.spawn(move || render_frame(index))).collect();
            workers.into_iter().map(|worker| worker.join().expect("a frame renders")).collect()
        })
    })[index]
}

fn render_frame(index: usize) -> Vec<u8> {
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

    let mut fonts = FontSet::default();
    fonts.add_face(Arc::from(SANS), 0).output.expect("the bundled face parses");
    let assets = AssetCache::new(NoAssets);

    let sheet = layout::sheet(&resolved, &fonts, &assets).output.expect("lays out");
    let frame = sheet.draw_list.frame_view(index);
    let pixmap = raster::render(&frame, 1.0, &fonts, &assets).output.expect("rasterizes");

    encode::png(&pixmap, &ComplianceProfile::for_size(FRAME)).output.expect("encodes")
}

fn decoded(bytes: &[u8]) -> (png::OutputInfo, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().expect("a readable PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("bounded")];
    let info = reader.next_frame(&mut pixels).expect("one frame");
    pixels.truncate(info.buffer_size());
    (info, pixels)
}

#[test]
fn the_spec_example_renders_a_frame_at_the_store_required_size() {
    let (info, _) = decoded(png_of(0));

    assert_eq!((info.width, info.height), (FRAME.w, FRAME.h));
}

#[test]
fn the_rendered_frame_carries_no_alpha_channel() {
    let (info, _) = decoded(png_of(1));

    assert_eq!(info.color_type, png::ColorType::Rgb, "transparency is rejected on submission");
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
}

#[test]
fn the_rendered_frame_is_not_blank() {
    let (_, pixels) = decoded(png_of(0));

    let first = &pixels[0..3];
    assert!(
        pixels.chunks_exact(3).any(|pixel| pixel != first),
        "a frame of one flat colour means the document did not reach the rasterizer"
    );
}

#[test]
fn every_frame_of_the_set_renders() {
    for index in 0..3 {
        let (info, _) = decoded(png_of(index));

        assert_eq!((info.width, info.height), (FRAME.w, FRAME.h), "frame {index}");
    }
}

/// A second, independent trip through the pipeline — not a second read of the
/// first one's output, which would assert nothing.
#[test]
fn rendering_the_same_document_twice_produces_the_same_file() {
    assert_eq!(render_frame(2), png_of(2), "constraint #3, end to end");
}
