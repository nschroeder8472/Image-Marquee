//! The golden image: constraint #3's actual enforcement mechanism.
//!
//! Every other determinism test in this crate asserts that two runs in one
//! process agree, which cannot catch the failure that matters — a dependency
//! bump, a platform difference, or a rewritten primitive quietly changing what
//! the renderer produces. Only a file checked into the repository can.
//!
//! The scene is built here rather than loaded, and is deliberately small: it
//! exercises one instance of each primitive `raster/` executes, at a size whose
//! PNG costs a few kilobytes. A layout change must not move this image — if it
//! does, the test is measuring the wrong layer.
//!
//! To re-bless after an *intended* change: `MARQUEE_BLESS=1 cargo test -p
//! marquee-render --test golden`. Then look at the diff before committing it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use marquee_render::ports::AssetSource;
use marquee_render::{
    AssetCache, BlendMode, ColorStop, DrawOp, FontSet, FrameDrawList, GlyphColor, GlyphRun,
    LayerEffect, Paint, PathData, Quad, encode, raster,
};
use marquee_scene::{
    AssetRef, ComplianceProfile, Degrees, Outcome, PatternKind, Point, Rect, Rgba, Seed, SizePx,
};

const SANS: &[u8] = include_bytes!("../fonts/NotoSans-Regular.ttf");

/// The frame grew from 160×160 to 160×200 when §5.3's warp arrived: it is a
/// primitive of its own — a scratch surface, aliased cells and a mask — and it
/// needed a band nobody else draws in, so that a regression in it stays a
/// localized diff.
const SIZE: SizePx = SizePx { w: 160, h: 200 };

/// Where the warp is exercised, clear of every other primitive.
const WARP_BAND: Rect = Rect { x: 0.0, y: 160.0, w: 160.0, h: 40.0 };

struct NoAssets;

impl AssetSource for NoAssets {
    fn bytes(&self, _asset: &AssetRef) -> Outcome<Arc<[u8]>> {
        Outcome::failed(Vec::new())
    }
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba { r, g, b, a }
}

fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

/// Even vertical stripes filling `band` — the source art for the warp.
///
/// Every other stripe is **translucent**, and that is load-bearing. The warp's
/// cells overlap so no seam of background shows between them, which is only
/// safe because they *replace* on a surface of their own; drawn source-over
/// they would composite those bands twice. Opaque art hides the difference
/// entirely — replace and source-over agree on it — so a regression in the
/// blend would re-bless clean against a golden made of solid colour.
fn stripes(band: Rect) -> Vec<DrawOp> {
    const COUNT: usize = 8;
    let width = band.w / COUNT as f32;

    (0..COUNT)
        .map(|column| DrawOp::FillPath {
            path: PathData::Rect(Rect::new(
                band.x + column as f32 * width,
                band.y,
                width,
                band.h,
            )),
            paint: Paint::Solid(if column % 2 == 0 {
                rgba(235, 235, 245, 255)
            } else {
                rgba(60, 70, 120, 130)
            }),
            blend: BlendMode::Normal,
        })
        .collect()
}

/// One of everything the op walk can draw, arranged not to overlap so a
/// regression in any single primitive is visible as a localized diff.
fn scene(fonts: &FontSet) -> FrameDrawList {
    let font = fonts.first().expect("the fixture loads one face");
    let shaped = fonts.shape(&marquee_render::TextRun {
        text: "Ag".into(),
        font,
        size_px: 28.0,
        letter_spacing: 0.0,
    });

    let ops = vec![
        // A sheet-spanning gradient, as a background would arrive.
        DrawOp::FillPath {
            path: PathData::Rect(Rect::new(0.0, 0.0, 160.0, 200.0)),
            paint: Paint::LinearGradient {
                stops: vec![
                    ColorStop { color: rgba(20, 30, 60, 255), at: 0.0 },
                    ColorStop { color: rgba(90, 40, 110, 255), at: 1.0 },
                ],
                from: point(0.0, 0.0),
                to: point(160.0, 200.0),
            },
            blend: BlendMode::Normal,
        },
        DrawOp::Pattern {
            region: Rect::new(0.0, 0.0, 160.0, 60.0),
            kind: PatternKind::Dots,
            spacing: 12.0,
            thickness: 3.0,
            color: rgba(255, 255, 255, 60),
            angle: Degrees(20.0),
        },
        // A shadow: offset, blurred, faded — the nesting every device carries.
        DrawOp::Layer {
            ops: vec![DrawOp::Layer {
                ops: vec![DrawOp::Layer {
                    ops: vec![DrawOp::FillPath {
                        path: PathData::RoundedRect {
                            rect: Rect::new(20.0, 70.0, 50.0, 70.0),
                            radius: 10.0,
                        },
                        paint: Paint::Solid(Rgba::OPAQUE_BLACK),
                        blend: BlendMode::Normal,
                    }],
                    effect: LayerEffect::Offset(point(3.0, 5.0)),
                }],
                effect: LayerEffect::Blur { sigma: 4.0 },
            }],
            effect: LayerEffect::Opacity(0.55),
        },
        // The slab that casts it, clipped so the clip stack is exercised too.
        DrawOp::PushClip {
            path: PathData::RoundedRect { rect: Rect::new(20.0, 70.0, 50.0, 70.0), radius: 10.0 },
            antialias: true,
        },
        DrawOp::FillPath {
            path: PathData::Rect(Rect::new(0.0, 0.0, 160.0, 160.0)),
            paint: Paint::ConicGradient {
                stops: vec![
                    ColorStop { color: rgba(240, 240, 250, 255), at: 0.0 },
                    ColorStop { color: rgba(120, 140, 200, 255), at: 0.5 },
                    ColorStop { color: rgba(240, 240, 250, 255), at: 1.0 },
                ],
                center: point(45.0, 105.0),
                from: Degrees(30.0),
            },
            blend: BlendMode::Normal,
        },
        DrawOp::PopClip,
        // A radial highlight that lightens what is under it.
        DrawOp::FillPath {
            path: PathData::Ellipse { center: point(115.0, 100.0), rx: 32.0, ry: 24.0 },
            paint: Paint::RadialGradient {
                stops: vec![
                    ColorStop { color: rgba(255, 255, 255, 200), at: 0.0 },
                    ColorStop { color: rgba(255, 255, 255, 0), at: 1.0 },
                ],
                center: point(115.0, 100.0),
                r: 32.0,
            },
            blend: BlendMode::Screen,
        },
        DrawOp::Glyphs(GlyphRun {
            font,
            size_px: 28.0,
            origin: point(88.0, 148.0),
            bounds: Rect::new(88.0, 120.0, 60.0, 28.0),
            glyphs: shaped.glyphs,
            color: GlyphColor::Monochrome(Paint::Solid(rgba(255, 255, 255, 255))),
            stroke: None,
        }),
        // §5.3's warp: a group turned onto a quad no affine can produce. The
        // stripes make the perspective legible — even steps across the source
        // arrive uneven, which is the whole difference between this and a
        // `Transform`.
        DrawOp::Layer {
            ops: stripes(WARP_BAND),
            effect: LayerEffect::Warp(Quad([
                point(10.0, 164.0),
                point(150.0, 168.0),
                point(132.0, 196.0),
                point(28.0, 192.0),
            ])),
        },
        DrawOp::Noise {
            region: Rect::new(0.0, 0.0, 160.0, 200.0),
            seed: Seed(4711),
            grain: 2.0,
            opacity: 0.35,
        },
    ];

    FrameDrawList { size: SIZE, ops }
}

fn rendered() -> Vec<u8> {
    let mut fonts = FontSet::default();
    fonts.add_face(Arc::from(SANS), 0).output.expect("the bundled face parses");
    let assets = AssetCache::new(NoAssets);

    let pixmap = raster::render(&scene(&fonts), 1.0, &fonts, &assets).output.expect("rasterizes");
    encode::png(&pixmap, &ComplianceProfile::for_size(SIZE)).output.expect("encodes")
}

fn golden_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/primitives.png")
}

#[test]
fn the_reference_frame_renders_byte_for_byte_as_it_is_recorded() {
    let produced = rendered();
    let path = golden_path();

    if std::env::var_os("MARQUEE_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().expect("the golden lives in a directory"))
            .expect("the golden directory is writable");
        std::fs::write(&path, &produced).expect("the golden is writable");
        return;
    }

    let recorded = std::fs::read(&path).unwrap_or_else(|error| {
        panic!("{}: {error} — re-bless with MARQUEE_BLESS=1", path.display())
    });

    if produced != recorded {
        let actual = path.with_file_name("primitives.actual.png");
        std::fs::write(&actual, &produced).expect("the failure output is writable");
        panic!(
            "the renderer no longer produces the recorded image ({} bytes against {}).\n\
             Wrote what it produced to {} — compare them.\n\
             If the change was intended, re-bless with MARQUEE_BLESS=1 and review the diff.",
            produced.len(),
            recorded.len(),
            actual.display()
        );
    }
}

/// The golden is only meaningful if it is the *whole* pipeline's output, so a
/// second run in a second process must agree with the first as well.
#[test]
fn two_renders_of_the_reference_frame_agree() {
    assert_eq!(rendered(), rendered(), "constraint #3, within one build");
}
