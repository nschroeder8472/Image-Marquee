//! Backgrounds and overlays (§5.4), from a resolved spec to draw ops.
//!
//! Every emitter here takes the area it is filling. That is what makes the
//! sheet model cheap: the *same* code fills one frame and fills a five-frame
//! panorama span, because the only difference is the rectangle handed in.

use marquee_scene::{
    AssetRef, Background, ColorRef, Degrees, Dimension, GradientStop, ImageFit, JsonPointer,
    MeshBlob, Overlay, Point, Rect, Rgba, ScrimDirection, Seed,
};

use crate::assets::AssetMeta;
use crate::layout::geometry::point_in;
use crate::layout::ir::{Affine, BlendMode, ColorStop, DrawOp, ImageAdjust, LayerEffect, Paint, PathData};
use crate::layout::prng::Prng;
use crate::layout::{Pass, placeholder};
use crate::ports::AssetSource;

/// How far a mesh blob may wander from where it was placed, as a fraction of
/// the area. Small on purpose: `seed` is meant to vary the aurora, not to move
/// a blob somewhere the author did not put it.
const MESH_JITTER: f32 = 0.03;

/// Blur applied to mesh blobs, as a fraction of the area's short side. §5.4
/// calls for "heavily blurred", and this is what makes the look read as light
/// rather than as circles.
const MESH_BLUR: f32 = 0.12;

/// Separates the two seeded uses so nudging `seed` does not move blobs and
/// grain in lockstep.
const MESH_SALT: u64 = 0x6D65_7368;

pub(crate) fn emit<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    background: &Background,
    area: Rect,
    at: &JsonPointer,
) -> Vec<DrawOp> {
    match background {
        Background::Solid { color } => vec![fill(area, Paint::Solid(colour(color)))],
        Background::LinearGradient { stops, angle } => {
            let (from, to) = ramp_across(area, *angle);
            vec![fill(area, Paint::LinearGradient { stops: ramp(stops), from, to })]
        }
        Background::RadialGradient { stops, at: centre, r } => {
            let paint = Paint::RadialGradient {
                stops: ramp(stops),
                center: point_in(*centre, area),
                r: radius(*r, area),
            };
            vec![fill(area, paint)]
        }
        Background::ConicGradient { stops, at: centre, from } => {
            let paint = Paint::ConicGradient {
                stops: ramp(stops),
                center: point_in(*centre, area),
                from: *from,
            };
            vec![fill(area, paint)]
        }
        Background::Mesh { seed, base, blobs } => mesh(area, *seed, base, blobs),
        Background::Image { src, fit, pan, zoom, blur, brightness, saturation } => {
            let adjust = ImageAdjust { brightness: *brightness, saturation: *saturation };
            image(pass, src, area, *fit, point_in(*pan, area), *zoom, *blur, adjust, at)
        }
        Background::Pattern { kind, spacing, thickness, color, angle } => vec![DrawOp::Pattern {
            region: area,
            kind: *kind,
            spacing: length_of(*spacing, area).max(1.0),
            thickness: length_of(*thickness, area).max(1.0),
            color: colour(color),
            angle: *angle,
        }],
    }
}

/// Stacks overlays over a composed surface (§5.4).
///
/// `blur` is why this takes the surface rather than returning ops to append: a
/// backdrop blur has to act on what is already there, and `DrawOp::Layer` is
/// exactly "render this group offscreen, then transform it".
pub(crate) fn with_overlays(surface: Vec<DrawOp>, overlays: &[Overlay], area: Rect) -> Vec<DrawOp> {
    let mut ops = surface;
    for overlay in overlays {
        match overlay {
            Overlay::Blur { sigma } => {
                ops = vec![DrawOp::Layer { ops, effect: LayerEffect::Blur { sigma: *sigma } }];
            }
            Overlay::Noise { opacity, grain, seed } => ops.push(DrawOp::Noise {
                region: area,
                seed: *seed,
                grain: *grain,
                opacity: *opacity,
            }),
            Overlay::Vignette { intensity, radius, softness } => {
                ops.push(vignette(area, *intensity, *radius, *softness));
            }
            Overlay::Scrim { direction, strength } => ops.push(scrim(area, *direction, *strength)),
        }
    }
    ops
}

// -------------------------------------------------------------- primitives --

fn fill(area: Rect, paint: Paint) -> DrawOp {
    DrawOp::FillPath { path: PathData::Rect(area), paint, blend: BlendMode::Normal }
}

/// A colour that is still a `@token` here was already reported by resolution as
/// unresolved; repeating the complaint per use would bury the one that matters.
/// Black keeps the frame rendering (constraint #13).
fn colour(color: &ColorRef) -> Rgba {
    match color {
        ColorRef::Literal(rgba) => *rgba,
        ColorRef::Token(_) => Rgba::OPAQUE_BLACK,
    }
}

fn ramp(stops: &[GradientStop]) -> Vec<ColorStop> {
    stops.iter().map(|stop| ColorStop { color: colour(&stop.color), at: stop.at }).collect()
}

/// The start and end of a linear ramp that spans `area` at `angle`.
///
/// 0° points right and angles increase clockwise, matching the sheet's
/// downward y — the same convention the schema's `angle` fields document.
fn ramp_across(area: Rect, angle: Degrees) -> (Point, Point) {
    let radians = angle.0.to_radians();
    let (dx, dy) = (radians.cos(), radians.sin());
    // Half the area's extent along the ramp direction, so the ramp reaches the
    // far edge whatever the angle.
    let half = (dx.abs() * area.w + dy.abs() * area.h) / 2.0;
    let centre = area.center();

    (
        Point { x: centre.x - dx * half, y: centre.y - dy * half },
        Point { x: centre.x + dx * half, y: centre.y + dy * half },
    )
}

/// Percentage radii are measured against half the diagonal, so `"50%"` reaches
/// the corners rather than stopping at the nearest edge.
fn radius(r: Dimension, area: Rect) -> f32 {
    let diagonal = area.w.hypot(area.h);
    r.to_px(diagonal / 2.0).unwrap_or(diagonal / 2.0)
}

/// A length in a slot with no obvious axis — pattern spacing, stroke widths.
/// Measured against the short side, which is what keeps a pattern square.
fn length_of(dimension: Dimension, area: Rect) -> f32 {
    dimension.to_px(area.w.min(area.h)).unwrap_or(0.0)
}

fn transparent(color: Rgba) -> Rgba {
    Rgba { a: 0, ..color }
}

fn scaled_alpha(color: Rgba, factor: f32) -> Rgba {
    Rgba { a: (f32::from(color.a) * factor.clamp(0.0, 1.0)) as u8, ..color }
}

// ------------------------------------------------------------------- kinds --

fn mesh(area: Rect, seed: Seed, base: &ColorRef, blobs: &[MeshBlob]) -> Vec<DrawOp> {
    let mut prng = Prng::seeded(seed, MESH_SALT);
    let jitter = |prng: &mut Prng, span: f32| prng.signed() * span * MESH_JITTER;

    let lights = blobs
        .iter()
        .map(|blob| {
            let centre = point_in(blob.at, area);
            let at = Point {
                x: centre.x + jitter(&mut prng, area.w),
                y: centre.y + jitter(&mut prng, area.h),
            };
            let r = radius(blob.r, area);
            let colour = colour(&blob.color);
            DrawOp::FillPath {
                path: PathData::Ellipse { center: at, rx: r, ry: r },
                paint: Paint::RadialGradient {
                    stops: vec![
                        ColorStop { color: colour, at: 0.0 },
                        ColorStop { color: transparent(colour), at: 1.0 },
                    ],
                    center: at,
                    r,
                },
                blend: BlendMode::Normal,
            }
        })
        .collect();

    vec![
        fill(area, Paint::Solid(colour(base))),
        DrawOp::Layer {
            ops: lights,
            effect: LayerEffect::Blur { sigma: area.w.min(area.h) * MESH_BLUR },
        },
    ]
}

#[expect(clippy::too_many_arguments, reason = "one call site: the Image variant's own fields")]
fn image<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    src: &AssetRef,
    area: Rect,
    fit: ImageFit,
    pan: Point,
    zoom: f32,
    blur: f32,
    adjust: ImageAdjust,
    at: &JsonPointer,
) -> Vec<DrawOp> {
    let Some(meta) = pass.asset(src, &at.child("src")) else {
        return vec![placeholder(area)];
    };

    let painted =
        fill(area, Paint::Image { asset: meta.id, transform: place(meta, area, fit, pan, zoom), adjust });

    if blur > 0.0 {
        vec![DrawOp::Layer { ops: vec![painted], effect: LayerEffect::Blur { sigma: blur } }]
    } else {
        vec![painted]
    }
}

/// Maps the asset's own pixels onto the area.
///
/// `panorama` behaves as `cover` here by construction: the area it is handed is
/// the whole sheet span rather than one frame, which is the entire trick behind
/// §5.1's panorama backgrounds.
fn place(meta: AssetMeta, area: Rect, fit: ImageFit, pan: Point, zoom: f32) -> Affine {
    let (w, h) = (meta.size.w as f32, meta.size.h as f32);
    let cover = (area.w / w).max(area.h / h);
    let contain = (area.w / w).min(area.h / h);
    let scale = match fit {
        ImageFit::Cover | ImageFit::Panorama => cover,
        ImageFit::Contain => contain,
    } * zoom;

    // `pan` names the point of the area the image is centred on.
    let origin = Point { x: pan.x - w * scale / 2.0, y: pan.y - h * scale / 2.0 };

    Affine { a: scale, b: 0.0, c: 0.0, d: scale, e: origin.x, f: origin.y }
}

fn vignette(area: Rect, intensity: f32, radius_fraction: f32, softness: f32) -> DrawOp {
    let dark = scaled_alpha(Rgba::OPAQUE_BLACK, intensity);
    let clear = transparent(dark);
    let outer = area.w.hypot(area.h) / 2.0 * radius_fraction.max(f32::EPSILON);

    DrawOp::FillPath {
        path: PathData::Rect(area),
        paint: Paint::RadialGradient {
            stops: vec![
                ColorStop { color: clear, at: 0.0 },
                ColorStop { color: clear, at: (1.0 - softness).clamp(0.0, 1.0) },
                ColorStop { color: dark, at: 1.0 },
            ],
            center: area.center(),
            r: outer,
        },
        // Darkening rather than covering: a vignette over a photo should deepen
        // it, not lay grey on top of it.
        blend: BlendMode::Multiply,
    }
}

fn scrim(area: Rect, direction: ScrimDirection, strength: f32) -> DrawOp {
    let dark = scaled_alpha(Rgba::OPAQUE_BLACK, strength);
    let clear = transparent(dark);
    let corner = |x: f32, y: f32| Point { x, y };
    let (from, to) = match direction {
        ScrimDirection::Top => (corner(area.x, area.y), corner(area.x, area.bottom())),
        ScrimDirection::Bottom => (corner(area.x, area.bottom()), corner(area.x, area.y)),
        ScrimDirection::Left => (corner(area.x, area.y), corner(area.right(), area.y)),
        ScrimDirection::Right => (corner(area.right(), area.y), corner(area.x, area.y)),
    };

    DrawOp::FillPath {
        path: PathData::Rect(area),
        paint: Paint::LinearGradient {
            stops: vec![
                ColorStop { color: dark, at: 0.0 },
                ColorStop { color: clear, at: 1.0 },
            ],
            from,
            to,
        },
        blend: BlendMode::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::tests::{AREA, a_pass, no_assets, parse};

    #[test]
    fn a_solid_background_is_one_fill_of_the_whole_area() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &parse(r##"{"type":"solid","color":"#101820"}"##), AREA, &root());

        assert_eq!(
            ops,
            vec![DrawOp::FillPath {
                path: PathData::Rect(AREA),
                paint: Paint::Solid(Rgba { r: 0x10, g: 0x18, b: 0x20, a: 255 }),
                blend: BlendMode::Normal,
            }]
        );
    }

    #[test]
    fn a_horizontal_gradient_spans_the_area_left_to_right() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let background = parse(r#"{"type":"linear-gradient","stops":[],"angle":0}"#);

        let ops = emit(&mut pass, &background, AREA, &root());

        let DrawOp::FillPath { paint: Paint::LinearGradient { from, to, .. }, .. } = &ops[0] else {
            panic!("expected a gradient fill");
        };
        assert_eq!((from.x, to.x), (AREA.x, AREA.right()));
        assert_eq!(from.y, to.y, "a 0° ramp must not drift vertically");
    }

    #[test]
    fn a_ninety_degree_gradient_runs_top_to_bottom() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let background = parse(r#"{"type":"linear-gradient","stops":[],"angle":90}"#);

        let ops = emit(&mut pass, &background, AREA, &root());

        let DrawOp::FillPath { paint: Paint::LinearGradient { from, to, .. }, .. } = &ops[0] else {
            panic!("expected a gradient fill");
        };
        assert!(to.y > from.y, "positive angles turn toward the sheet's downward y");
    }

    #[test]
    fn a_mesh_background_lays_its_blobs_in_one_blurred_layer_over_the_base() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let background = parse(
            r##"{"type":"mesh","seed":7,"base":"#000000",
                "blobs":[{"color":"#FF0000","at":"20% 30%","r":"40%"},
                         {"color":"#00FF00","at":"70% 60%","r":"30%"}]}"##,
        );

        let ops = emit(&mut pass, &background, AREA, &root());

        let [_, DrawOp::Layer { ops: blobs, effect: LayerEffect::Blur { .. } }] = &ops[..] else {
            panic!("expected a base fill and a blurred blob layer");
        };
        assert_eq!(blobs.len(), 2);
    }

    #[test]
    fn a_mesh_background_is_reproducible_from_its_seed() {
        let background = parse(
            r##"{"type":"mesh","seed":7,"base":"#000000",
                "blobs":[{"color":"#FF0000","at":"20% 30%","r":"40%"}]}"##,
        );
        let assets = no_assets();

        let once = emit(&mut a_pass(&assets), &background, AREA, &root());
        let again = emit(&mut a_pass(&assets), &background, AREA, &root());

        assert_eq!(once, again, "same document, same pixels — on every run");
    }

    #[test]
    fn two_seeds_place_the_same_blob_differently() {
        let with_seed = |seed: u32| {
            parse(&format!(
                r##"{{"type":"mesh","seed":{seed},"base":"#000000",
                    "blobs":[{{"color":"#FF0000","at":"20% 30%","r":"40%"}}]}}"##
            ))
        };
        let assets = no_assets();

        let one = emit(&mut a_pass(&assets), &with_seed(1), AREA, &root());
        let other = emit(&mut a_pass(&assets), &with_seed(2), AREA, &root());

        assert_ne!(one, other);
    }

    #[test]
    fn a_pattern_is_one_op_rather_than_one_op_per_dot() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let background = parse(
            r##"{"type":"pattern","kind":"dots","spacing":24,"thickness":3,"color":"#FFFFFF"}"##,
        );

        let ops = emit(&mut pass, &background, AREA, &root());

        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], DrawOp::Pattern { .. }));
    }

    #[test]
    fn a_missing_background_image_draws_a_placeholder_and_reports() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let background = parse(r#"{"type":"image","src":"bg/absent.png"}"#);

        let ops = emit(&mut pass, &background, AREA, &root());

        assert_eq!(ops.len(), 1, "the frame still renders — constraint #13");
        assert!(pass.diagnostics.iter().any(|d| d.path.as_str() == "/src"));
    }

    #[test]
    fn a_blur_overlay_wraps_what_was_already_composed() {
        let surface = vec![fill(AREA, Paint::Solid(Rgba::OPAQUE_BLACK))];
        let overlays = vec![parse_overlay(r#"{"type":"blur","sigma":12}"#)];

        let ops = with_overlays(surface.clone(), &overlays, AREA);

        assert_eq!(
            ops,
            vec![DrawOp::Layer { ops: surface, effect: LayerEffect::Blur { sigma: 12.0 } }],
            "a backdrop blur acts on the backdrop, not on what comes after it"
        );
    }

    #[test]
    fn overlays_stack_in_the_order_they_were_written() {
        let overlays = vec![
            parse_overlay(r#"{"type":"noise","opacity":0.05}"#),
            parse_overlay(r#"{"type":"scrim","direction":"bottom","strength":0.4}"#),
        ];

        let ops = with_overlays(Vec::new(), &overlays, AREA);

        assert!(matches!(ops[0], DrawOp::Noise { .. }));
        assert!(matches!(ops[1], DrawOp::FillPath { .. }));
    }

    #[test]
    fn a_vignette_darkens_rather_than_covers() {
        let overlays = vec![parse_overlay(
            r#"{"type":"vignette","intensity":0.6,"radius":0.9,"softness":0.5}"#,
        )];

        let ops = with_overlays(Vec::new(), &overlays, AREA);

        let DrawOp::FillPath { blend, .. } = &ops[0] else { panic!("expected a fill") };
        assert_eq!(*blend, BlendMode::Multiply);
    }

    #[test]
    fn a_top_scrim_is_opaque_at_the_top_and_clear_at_the_bottom() {
        let overlays =
            vec![parse_overlay(r#"{"type":"scrim","direction":"top","strength":0.5}"#)];

        let ops = with_overlays(Vec::new(), &overlays, AREA);

        let DrawOp::FillPath { paint: Paint::LinearGradient { stops, from, to }, .. } = &ops[0]
        else {
            panic!("expected a gradient fill");
        };
        assert!(stops[0].color.a > 0 && stops[1].color.a == 0);
        assert!(from.y < to.y);
    }

    fn parse_overlay(json: &str) -> Overlay {
        serde_json::from_str(json).expect("fixture should parse")
    }

    fn root() -> JsonPointer {
        JsonPointer::new(JsonPointer::ROOT).unwrap()
    }
}
