//! The application layer: `ResolvedScene` in, `DrawList` out, zero pixels.
//!
//! Layout runs **once over the whole sheet** (§5.1). Slicing into frames is a
//! separate, purely geometric step on the op list — see `DrawList::frame_view`.
//! That order is what makes a gradient or a panorama continuous across frames
//! without continuity being a feature anyone implemented.

use std::collections::BTreeMap;

use marquee_scene::{
    AssetRef, ConcreteValue, CoordSpace, Diagnostic, DiagnosticCode, FrameSpec, JsonPointer,
    Outcome, Quad, Rect, ResolvedScene, Rgba, TextBlock,
};

use crate::assets::{AssetCache, AssetMeta};
use crate::fonts::FontSet;
use crate::layout::geometry::FrameLayout;
use crate::layout::ir::{BlendMode, DrawList, DrawOp, Paint, PathData, SheetGeometry};
use crate::ports::AssetSource;

pub mod background;
pub mod device;
pub mod geometry;
pub mod ir;
pub mod project;
pub mod shadow;
pub mod text;

/// Drawn where an asset should have been. Loud on purpose: a missing screenshot
/// must be obvious in the preview, and it is reported as an error besides
/// (constraint #13 — the frame still renders).
const MISSING_ASSET: Rgba = Rgba { r: 0xC0, g: 0x1F, b: 0x8A, a: 255 };

/// What layout produces: ops to draw, values it computed, and where everything
/// ended up.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidOutSheet {
    pub draw_list: DrawList,
    /// JSON Pointer → the value layout worked out, chiefly `autoFit` sizes.
    /// Feeds §8.2's write-back. Coverage misses are *not* here — they travel as
    /// diagnostics, so there is one reporting channel per purpose, not two.
    pub computed: BTreeMap<JsonPointer, ConcreteValue>,
    /// Sheet-space bounds of every selectable element, keyed by the pointer
    /// addressing it. The editor's main thread has no bitmap and no layout, so
    /// hit-testing, handles and cross-frame snapping all read this (§8.6).
    pub bounds: BTreeMap<JsonPointer, Rect>,
    /// The true corners of the elements that are *turned*, keyed as `bounds` is.
    ///
    /// Sparse on purpose: an entry exists only where the element is rotated or
    /// posed, so an upright document publishes nothing and a repaint carries no
    /// extra bytes. Since Phase 4 the rectangle above has described something
    /// that is no longer a rectangle, and the host can neither lay the sheet out
    /// nor read pixels to find out — so the shape has to travel.
    ///
    /// Two invariants hold, and `outlines_stay_inside_the_bounds_they_belong_to`
    /// is what holds them: every key here also exists in `bounds`, and each
    /// quad's own box lies inside the rect published there. Equality does not
    /// hold — a posed device's rect unions its visible side faces, while its
    /// quad is the front face alone.
    pub outlines: BTreeMap<JsonPointer, Quad>,
}

/// Lays out one resolved scene: one locale, one device, every frame.
pub fn sheet<S: AssetSource>(
    scene: &ResolvedScene,
    fonts: &FontSet,
    assets: &AssetCache<S>,
) -> Outcome<LaidOutSheet> {
    if scene.frames.is_empty() {
        return Outcome::failed(vec![
            Diagnostic::error(
                root().child("frames"),
                DiagnosticCode::InvalidValue,
                "a scene needs at least one frame to lay out",
            )
            .with_hint("add a frame, or render a different scene"),
        ]);
    }

    let geometry = SheetGeometry { frame: scene.frame_size, count: scene.frames.len() };
    let mut pass = Pass::new(fonts, assets, geometry);

    let mut ops = shared_art(&mut pass, scene);
    for (index, frame) in scene.frames.iter().enumerate() {
        // The whole list so far, not a fresh one: a glass caption frosts what is
        // *behind* it, and for most documents that is the sheet's own background,
        // emitted once above rather than per frame.
        let art = frame_art(&mut pass, scene, frame, index, &ops);
        ops.extend(art);
    }

    let laid_out = LaidOutSheet {
        draw_list: DrawList { sheet: geometry, ops },
        computed: pass.computed,
        bounds: pass.bounds,
        outlines: pass.outlines,
    };
    Outcome::with(laid_out, pass.diagnostics)
}

/// The sheet's own background and overlays, emitted once per span of frames
/// that share them.
///
/// Spans are what make `standalone` need no special case downstream: art that
/// covers frames 0–2 simply does not reach frame 3, so slicing stays geometric.
fn shared_art<S: AssetSource>(pass: &mut Pass<'_, S>, scene: &ResolvedScene) -> Vec<DrawOp> {
    let at = root().child("sheet");
    let overlays = scene.sheet.overlays.clone().unwrap_or_default();
    if scene.sheet.background.is_none() && overlays.is_empty() {
        return Vec::new();
    }

    let mut ops = Vec::new();
    for (from, count) in shared_spans(scene) {
        let area = pass.geometry.span_rect(from, count);
        let surface = match scene.sheet.background.as_ref() {
            Some(background) => background::emit(pass, background, area, &at.child("background")),
            None => Vec::new(),
        };
        ops.extend(background::with_overlays(surface, &overlays, area));
    }

    ops
}

/// Runs of adjacent frames that share the sheet's art.
///
/// A `standalone` frame breaks the run — that is what opting out means (§5.1).
/// `continuous: false` breaks every run, so each frame gets its own copy of the
/// background rather than a slice of one wide one.
fn shared_spans(scene: &ResolvedScene) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();

    for (index, frame) in scene.frames.iter().enumerate() {
        if frame.standalone.unwrap_or(false) {
            continue;
        }
        match spans.last_mut() {
            Some((from, count)) if scene.sheet.continuous && *from + *count == index => *count += 1,
            _ => spans.push((index, 1)),
        }
    }

    spans
}

fn frame_art<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    scene: &ResolvedScene,
    frame: &FrameSpec,
    index: usize,
    already_drawn: &[DrawOp],
) -> Vec<DrawOp> {
    let at = root().child("frames").child(index.to_string());
    let rect = pass.geometry.frame_rect(index);
    // The frame's own rect, published like its elements'. The editor draws its
    // overlay over a per-frame canvas and hit-tests against sheet-space bounds,
    // so without this it has no way to relate the two — and working the frame's
    // origin out in TypeScript would be laying the sheet out twice, which is
    // the drift the whole boundary exists to prevent (constraint #4).
    pass.bounds.insert(at.clone(), rect);
    // A frame in sheet space paints its background across the whole sheet; its
    // caption and device still belong to the frame that declared them.
    let background_area = match frame.space.unwrap_or_default() {
        CoordSpace::Frame => rect,
        CoordSpace::Sheet => pass.geometry.bounds(),
    };

    let surface = match frame.background.as_ref() {
        Some(background) => background::emit(pass, background, background_area, &at.child("background")),
        None => Vec::new(),
    };
    let overlays = frame.overlays.clone().unwrap_or_default();
    let mut ops = background::with_overlays(surface, &overlays, background_area);

    let layout = FrameLayout::of(frame.layout.as_ref(), rect);
    if let Some(element) = frame.device.as_ref() {
        ops.extend(device::emit(pass, element, &scene.device, layout.device, &at.child("device")));
    }
    if let Some(caption) = frame.caption.as_ref() {
        with_glass(pass, &mut ops, already_drawn, caption, layout.caption, &at.child("caption"));
    }
    if let Some(subcaption) = frame.subcaption.as_ref() {
        let at = at.child("subcaption");
        with_glass(pass, &mut ops, already_drawn, subcaption, layout.subcaption, &at);
    }

    ops
}

/// Emits a text block, frosting whatever is already beneath it first.
///
/// The backdrop is not the block's to draw: what goes under a glass panel is
/// everything drawn before it, which only this level can see. Two sources,
/// because the sheet's own background is emitted once for a span of frames
/// rather than inside any one of them — `earlier` is that, `ops` is this
/// frame's own art so far.
///
/// The block is laid out first, since that is what publishes its box rectangle,
/// and the frosted copy is then spliced in *underneath* the result.
fn with_glass<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    ops: &mut Vec<DrawOp>,
    earlier: &[DrawOp],
    block: &TextBlock,
    slot: Rect,
    at: &JsonPointer,
) {
    let (block_ops, glass) = text::emit(pass, block, slot, at);

    if let Some((panel, spec)) = glass {
        let mut beneath = earlier.to_vec();
        beneath.extend_from_slice(ops);
        let frosted = background::glass(&beneath, panel, &spec);
        ops.extend(frosted);
    }
    ops.extend(block_ops);
}

/// State threaded through one layout pass.
///
/// Carrying the diagnostics rather than returning them at each step is what
/// keeps a warning from leaking away at an early return — the same reason the
/// pipeline uses `Outcome` instead of `Result`.
pub(crate) struct Pass<'a, S: AssetSource> {
    pub fonts: &'a FontSet,
    pub assets: &'a AssetCache<S>,
    pub geometry: SheetGeometry,
    pub diagnostics: Vec<Diagnostic>,
    pub computed: BTreeMap<JsonPointer, ConcreteValue>,
    pub bounds: BTreeMap<JsonPointer, Rect>,
    pub outlines: BTreeMap<JsonPointer, Quad>,
}

impl<'a, S: AssetSource> Pass<'a, S> {
    fn new(fonts: &'a FontSet, assets: &'a AssetCache<S>, geometry: SheetGeometry) -> Self {
        Self {
            fonts,
            assets,
            geometry,
            diagnostics: Vec::new(),
            computed: BTreeMap::new(),
            bounds: BTreeMap::new(),
            outlines: BTreeMap::new(),
        }
    }

    pub(crate) fn report(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    /// Asset metadata, with the complaint stamped with the slot that asked.
    ///
    /// The cache sees an `AssetRef` and not the document, so this is the only
    /// place that can satisfy §9.2's promise that a diagnostic names a path.
    pub(crate) fn asset(&mut self, asset: &AssetRef, at: &JsonPointer) -> Option<AssetMeta> {
        let outcome = self.assets.meta(asset).attributed_to(at);
        self.diagnostics.extend(outcome.diagnostics);
        outcome.output
    }
}

pub(crate) fn placeholder(area: Rect) -> DrawOp {
    DrawOp::FillPath {
        path: PathData::Rect(area),
        paint: Paint::Solid(MISSING_ASSET),
        blend: BlendMode::Normal,
    }
}

fn root() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::assets::AssetCache;
    use crate::layout::ir::LayerEffect;
    use crate::test_fonts;
    use marquee_scene::{
        Bezel, DeviceCatalog, DeviceId, DeviceSpec, LocaleId, Resolver, Scene, SizePx, StringTable,
    };
    use std::sync::{Arc, OnceLock};

    pub(crate) const AREA: Rect = Rect { x: 0.0, y: 0.0, w: 800.0, h: 1600.0 };
    pub(crate) const FRAME: SizePx = SizePx { w: 800, h: 1600 };

    /// Serves one image for every request, or nothing at all.
    pub(crate) struct TestSource(Option<Arc<[u8]>>);

    impl AssetSource for TestSource {
        fn bytes(&self, _asset: &AssetRef) -> Outcome<Arc<[u8]>> {
            match &self.0 {
                Some(bytes) => Outcome::ok(Arc::clone(bytes)),
                None => Outcome::failed(Vec::new()),
            }
        }
    }

    pub(crate) fn no_assets() -> AssetCache<TestSource> {
        AssetCache::new(TestSource(None))
    }

    pub(crate) fn with_asset(width: u32, height: u32) -> AssetCache<TestSource> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("the fixture encodes");
        AssetCache::new(TestSource(Some(bytes.into())))
    }

    /// One shared face: parsing 550 KB per test would dominate the suite.
    pub(crate) fn a_font_set() -> &'static FontSet {
        static FONTS: OnceLock<FontSet> = OnceLock::new();
        FONTS.get_or_init(|| {
            let mut fonts = FontSet::default();
            fonts.add_face(test_fonts::sans(), 0).output.expect("the test face parses");
            fonts
        })
    }

    pub(crate) fn a_pass(assets: &AssetCache<TestSource>) -> Pass<'_, TestSource> {
        Pass::new(a_font_set(), assets, SheetGeometry { frame: FRAME, count: 1 })
    }

    pub(crate) fn a_device() -> DeviceSpec {
        DeviceSpec {
            id: DeviceId::new("test-device").unwrap(),
            label: "Test".into(),
            screen: FRAME,
            bezel: Bezel {
                width: 24.0,
                color: Rgba { r: 20, g: 20, b: 24, a: 255 },
                corner_radius: 96.0,
            },
            thickness: 20.0,
            cutout: None,
            buttons: Vec::new(),
            store_sizes: vec![FRAME],
        }
    }

    pub(crate) fn parse<T: for<'de> serde::Deserialize<'de>>(json: &str) -> T {
        serde_json::from_str(json).expect("fixture should parse")
    }

    fn catalog() -> DeviceCatalog {
        DeviceCatalog::default().with_overrides(&[a_device()]).output.expect("catalog builds")
    }

    /// Resolves a document the way the pipeline does, so these tests exercise
    /// the same input `layout::sheet` gets in production.
    fn resolved(json: &str) -> ResolvedScene {
        let scene: Scene = parse(json);
        let catalog = catalog();
        Resolver::new(&catalog)
            .resolve(
                &scene,
                &LocaleId::new("en-US").unwrap(),
                &DeviceId::new("test-device").unwrap(),
                &StringTable::default(),
            )
            .output
            .expect("the fixture resolves")
    }

    fn laid_out(json: &str) -> LaidOutSheet {
        let assets = no_assets();
        sheet(&resolved(json), a_font_set(), &assets).output.expect("the fixture lays out")
    }

    const TWO_FRAMES: &str = r##"{
        "version": 1,
        "sheet": { "continuous": true, "background": { "type": "solid", "color": "#101820" } },
        "frames": [
            { "caption": { "text": "One", "size": 48 } },
            { "caption": { "text": "Two", "size": 48 } }
        ]
    }"##;

    const GLASS_CAPTION: &str = r##"{
        "version": 1,
        "sheet": { "background": { "type": "solid", "color": "#101820" } },
        "frames": [
            { "caption": { "text": "One", "size": 48, "box": { "fill": "#FFFFFF", "fillOpacity": 0.1, "glass": "frosted" } } }
        ]
    }"##;

    /// Everything turned at once: a posed device, a rolled one, and a caption
    /// with a rotated box — so the invariant is asserted against every producer
    /// rather than against whichever one a narrower fixture happened to use.
    const TURNED: &str = r##"{
        "version": 1,
        "sheet": { "background": { "type": "solid", "color": "#101820" } },
        "frames": [
            {
                "caption": { "text": "One", "size": 48, "rotation": 20, "box": { "fill": "#FFFFFF" } },
                "device": { "pose": { "rotateY": -25, "rotateX": 8, "rotateZ": 0, "focal": 2000 } }
            },
            {
                "caption": { "text": "Two", "size": 48 },
                "device": { "pose": { "rotateY": 0, "rotateX": 0, "rotateZ": 12, "focal": 2000 } }
            }
        ]
    }"##;

    /// The rule holding the two parallel maps together, since nothing in the
    /// types can. Equality is deliberately *not* asserted: a posed device's rect
    /// unions its visible side faces, while its quad is the front face alone.
    #[test]
    fn outlines_stay_inside_the_bounds_they_belong_to() {
        let laid_out = laid_out(TURNED);

        assert!(!laid_out.outlines.is_empty(), "the fixture turns things, or it proves nothing");
        for (path, corners) in &laid_out.outlines {
            let rect = laid_out.bounds.get(path).unwrap_or_else(|| {
                panic!("{path} has corners but no bounds — every consumer falls back to the rect")
            });
            let box_of = corners.bounds();
            assert!(
                box_of.x >= rect.x - 0.01
                    && box_of.y >= rect.y - 0.01
                    && box_of.right() <= rect.right() + 0.01
                    && box_of.bottom() <= rect.bottom() + 0.01,
                "{path}: corners spanning {box_of:?} escape the published {rect:?}"
            );
        }
    }

    #[test]
    fn an_upright_sheet_publishes_no_outlines_at_all() {
        assert!(
            laid_out(TWO_FRAMES).outlines.is_empty(),
            "sparse: a document with nothing turned adds nothing to every repaint"
        );
    }

    #[test]
    fn a_glass_caption_frosts_the_background_beneath_it() {
        let laid_out = laid_out(GLASS_CAPTION);

        let clip = laid_out
            .draw_list
            .ops
            .iter()
            .position(|op| matches!(op, DrawOp::PushClip { .. }))
            .expect("a glass panel clips its backdrop");
        assert!(
            matches!(
                &laid_out.draw_list.ops[clip + 1],
                DrawOp::Layer { effect: LayerEffect::Blur { .. }, ops } if !ops.is_empty()
            ),
            "the ops beneath the panel must be re-emitted inside it"
        );
    }

    #[test]
    fn the_frosted_copy_holds_the_background_that_was_already_drawn() {
        // The join is the point: `background::glass` cannot see the frame, and
        // `text::emit` cannot see what came before it. Only this level can, so
        // only a test at this level proves the right ops were copied.
        let laid_out = laid_out(GLASS_CAPTION);

        let copied = laid_out
            .draw_list
            .ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Layer { effect: LayerEffect::Blur { .. }, ops } => Some(ops),
                _ => None,
            })
            .expect("a frosted backdrop");
        assert!(
            copied.iter().any(|op| matches!(
                op,
                DrawOp::FillPath { paint: Paint::Solid(Rgba { r: 0x10, g: 0x18, b: 0x20, .. }), .. }
            )),
            "the sheet's own background is what is behind the caption: {copied:?}"
        );
    }

    #[test]
    fn a_glass_panel_is_drawn_under_the_text_it_sits_behind() {
        let laid_out = laid_out(GLASS_CAPTION);

        let ops = &laid_out.draw_list.ops;
        let frosted = ops
            .iter()
            .position(|op| matches!(op, DrawOp::Layer { effect: LayerEffect::Blur { .. }, .. }))
            .expect("a frosted backdrop");
        let glyphs =
            ops.iter().position(|op| matches!(op, DrawOp::Glyphs(_))).expect("a caption");
        assert!(frosted < glyphs, "frosting drawn over the words would hide them");
    }

    #[test]
    fn a_caption_without_glass_copies_nothing() {
        let laid_out = laid_out(TWO_FRAMES);

        assert!(
            !laid_out.draw_list.ops.iter().any(|op| matches!(op, DrawOp::PushClip { .. })),
            "an ordinary caption must not pay for a backdrop it did not ask for"
        );
    }

    #[test]
    fn the_sheet_is_as_wide_as_its_frames() {
        let laid_out = laid_out(TWO_FRAMES);

        assert_eq!(laid_out.draw_list.sheet.count, 2);
        assert_eq!(laid_out.draw_list.sheet.width(), 1600.0);
    }

    #[test]
    fn shared_background_is_emitted_once_across_both_frames() {
        let laid_out = laid_out(TWO_FRAMES);

        let DrawOp::FillPath { path: PathData::Rect(rect), .. } = laid_out.draw_list.ops[0] else {
            panic!("expected the sheet background first");
        };
        assert_eq!(rect.w, 1600.0, "one fill, not one per frame — that is the sheet model");
    }

    #[test]
    fn a_standalone_frame_breaks_the_shared_span() {
        let json = r##"{
            "version": 1,
            "sheet": { "background": { "type": "solid", "color": "#101820" } },
            "frames": [ {}, { "standalone": true }, {} ]
        }"##;

        let laid_out = laid_out(json);

        let widths: Vec<f32> = laid_out
            .draw_list
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::FillPath { path: PathData::Rect(rect), .. } => Some(rect.w),
                _ => None,
            })
            .collect();
        assert_eq!(widths, vec![800.0, 800.0], "frames 0 and 2 are not adjacent");
    }

    #[test]
    fn a_non_continuous_sheet_repeats_its_background_per_frame() {
        let json = r##"{
            "version": 1,
            "sheet": { "continuous": false, "background": { "type": "solid", "color": "#101820" } },
            "frames": [ {}, {} ]
        }"##;

        let laid_out = laid_out(json);

        assert_eq!(laid_out.draw_list.ops.len(), 2);
    }

    #[test]
    fn each_frames_caption_is_placed_inside_its_own_frame() {
        let laid_out = laid_out(TWO_FRAMES);

        let first = laid_out.bounds[&root().child("frames").child("0").child("caption")];
        let second = laid_out.bounds[&root().child("frames").child("1").child("caption")];
        assert!(first.right() <= 800.0);
        assert!(second.x >= 800.0);
    }

    #[test]
    fn defaults_cascade_into_every_frame_before_layout_sees_them() {
        let json = r##"{
            "version": 1,
            "defaults": { "caption": { "text": "Shared", "size": 48 } },
            "frames": [ {}, {} ]
        }"##;

        let laid_out = laid_out(json);

        assert!(laid_out.bounds.contains_key(&root().child("frames").child("1").child("caption")));
    }

    #[test]
    fn a_scene_with_no_frames_lays_out_nothing_and_says_why() {
        let scene = resolved(r#"{ "version": 1, "frames": [] }"#);
        let assets = no_assets();

        let outcome = sheet(&scene, a_font_set(), &assets);

        assert!(outcome.output.is_none() && outcome.has_errors());
    }

    #[test]
    fn layout_is_reproducible_for_the_same_document() {
        let once = laid_out(TWO_FRAMES);
        let again = laid_out(TWO_FRAMES);

        assert_eq!(once, again, "constraint #3 begins here, before any pixel exists");
    }

    #[test]
    fn slicing_the_result_gives_each_frame_its_own_ops() {
        let laid_out = laid_out(TWO_FRAMES);

        let view = laid_out.draw_list.frame_view(1);

        assert_eq!(view.size, FRAME);
        assert!(view.ops.iter().all(|op| op
            .bounds()
            .is_none_or(|bounds| bounds.right() <= FRAME.w as f32 + 1.0)));
    }

    #[test]
    fn a_frame_in_sheet_space_paints_its_background_across_the_whole_sheet() {
        let json = r##"{
            "version": 1,
            "frames": [
                { "space": "sheet", "background": { "type": "solid", "color": "#101820" } },
                {}
            ]
        }"##;

        let laid_out = laid_out(json);

        let DrawOp::FillPath { path: PathData::Rect(rect), .. } = laid_out.draw_list.ops[0] else {
            panic!("expected a background fill");
        };
        assert_eq!(rect.w, 1600.0);
    }

    #[test]
    fn computed_values_are_keyed_by_the_slot_they_belong_to() {
        let json = r#"{
            "version": 1,
            "frames": [ { "caption": { "text": "Auto sized", "size": "auto" } } ]
        }"#;

        let laid_out = laid_out(json);

        let key = root().child("frames").child("0").child("caption").child("size");
        assert!(laid_out.computed.contains_key(&key), "§8.2's write-back reads these");
    }
}
