//! The device mockup: a rounded slab, its screen, its cutout and its buttons
//! (§5.2).
//!
//! Procedural, not a licensed bezel PNG — that is what buys arbitrary sizes,
//! recolourable frames and no 400 MB asset library. The optional `bezelImage`
//! escape hatch is honoured for anyone who wants photoreal hardware instead.
//!
//! **Flat only.** §12 places the 3D pose, the thickness extrusion and the
//! contact-shadow projection in Phase 4. A document that asks for a pose here
//! renders flat and says so — `DrawOp::Mesh` exists in the IR precisely so that
//! phase changes this file and no contract.

use marquee_scene::{
    Bezel, Button, Cutout, CutoutKind, DeviceElement, DeviceSide, DeviceSpec, Diagnostic,
    DiagnosticCode, Dimension, JsonPointer, Point, Pose, Rect, Rgba,
};

use crate::assets::AssetMeta;
use crate::layout::geometry::{CENTRED, anchored, fitted, point_in};
use crate::layout::ir::{
    Affine, BlendMode, ColorStop, DrawOp, ImageAdjust, Paint, PathData, Quad,
};
use crate::layout::{Pass, placeholder, shadow};
use crate::ports::AssetSource;

/// A button's depth into the frame, as a fraction of the bezel width. Buttons
/// are barely visible head-on, and drawing them as wide as the bezel makes a
/// phone look like it has fins.
const BUTTON_DEPTH: f32 = 0.5;

/// The glare band's width, as a fraction of the screen's diagonal.
const GLARE_WIDTH: f32 = 0.35;

/// What the screen shows when the document names no screenshot yet.
const EMPTY_SCREEN: Rgba = Rgba { r: 0x1A, g: 0x1A, b: 0x1E, a: 255 };

pub(crate) fn emit<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    element: &DeviceElement,
    spec: &DeviceSpec,
    slot: Rect,
    at: &JsonPointer,
) -> Vec<DrawOp> {
    report_unsupported_pose(pass, element, at);

    let placement = place(element, spec, slot);
    let mut ops = Vec::new();

    if let Some(shadow_spec) = shadow::concrete(element.shadow.as_ref()) {
        let silhouette = vec![DrawOp::FillPath {
            path: placement.body_path(),
            paint: Paint::Solid(shadow::colour(&shadow_spec)),
            blend: BlendMode::Normal,
        }];
        ops.extend(shadow::cast(&shadow_spec, silhouette));
    }

    match element.bezel_image.as_ref() {
        Some(bezel) => ops.extend(photoreal(pass, element, bezel, &placement, at)),
        None => ops.extend(procedural(pass, element, spec, &placement, at)),
    }

    pass.bounds.insert(at.clone(), placement.body);
    ops
}

/// Where and how big the device is, once fitting, scale and anchoring have been
/// applied. `factor` carries the fit so that radii, bezels and cutouts scale
/// with the slab rather than staying at catalog pixel sizes.
struct Placement {
    body: Rect,
    screen: Rect,
    factor: f32,
    corner_radius: f32,
    screen_radius: f32,
}

impl Placement {
    fn body_path(&self) -> PathData {
        PathData::RoundedRect { rect: self.body, radius: self.corner_radius }
    }

    fn screen_path(&self) -> PathData {
        PathData::RoundedRect { rect: self.screen, radius: self.screen_radius }
    }
}

fn place(element: &DeviceElement, spec: &DeviceSpec, slot: Rect) -> Placement {
    // Bezel and radius overrides are measured in the device's own space — the
    // catalog's screen width — not in the slot. They are then scaled by the fit
    // along with everything else. Resolving a percentage against the slot would
    // put it through the fit twice, so `"bezelWidth": "2%"` would shrink as the
    // device shrank while a plain `22` would not.
    let device_space = spec.screen.w as f32;
    let bezel_width = length(element.bezel_width, spec.bezel.width, device_space);
    let natural = (
        spec.screen.w as f32 + bezel_width * 2.0,
        spec.screen.h as f32 + bezel_width * 2.0,
    );

    let size = fitted(natural, slot, element.scale.unwrap_or(1.0));
    let factor = size.0 / natural.0;
    let at = element.position.map_or_else(|| slot.center(), |position| point_in(position, slot));
    let body = anchored(at, size, element.anchor.unwrap_or(CENTRED));

    let inset = bezel_width * factor;
    let corner_radius =
        length(element.corner_radius, spec.bezel.corner_radius, device_space) * factor;

    Placement {
        body,
        screen: body.inflated(-inset),
        factor,
        corner_radius,
        // The screen's corners follow the body's, minus the bezel — a constant
        // radius would leave a crescent of bezel at each corner.
        screen_radius: (corner_radius - inset).max(0.0),
    }
}

fn length(stated: Option<Dimension>, fallback: f32, reference: f32) -> f32 {
    stated.and_then(|dimension| dimension.to_px(reference)).unwrap_or(fallback)
}

// ------------------------------------------------------------- procedural --

fn procedural<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    element: &DeviceElement,
    spec: &DeviceSpec,
    placement: &Placement,
    at: &JsonPointer,
) -> Vec<DrawOp> {
    let bezel_colour = element
        .bezel_color
        .as_ref()
        .and_then(|color| match color {
            marquee_scene::ColorRef::Literal(rgba) => Some(*rgba),
            marquee_scene::ColorRef::Token(_) => None,
        })
        .unwrap_or(spec.bezel.color);

    let mut ops = buttons(&spec.buttons, placement, &spec.bezel, bezel_colour);
    ops.push(DrawOp::FillPath {
        path: placement.body_path(),
        paint: Paint::Solid(bezel_colour),
        blend: BlendMode::Normal,
    });

    ops.push(DrawOp::PushClip { path: placement.screen_path(), antialias: true });
    ops.push(screen_fill(pass, element, placement.screen, at));
    ops.push(DrawOp::PopClip);

    if let Some(cutout) = spec.cutout.as_ref() {
        ops.push(cutout_op(cutout, placement, bezel_colour));
    }
    if let Some(glare) = element.glare.filter(|glare| glare.opacity > 0.0) {
        ops.push(glare_op(placement.screen, glare.opacity, glare.angle.0));
    }

    ops
}

/// The §5.2 escape hatch: bezel artwork with the screen quad stated explicitly.
fn photoreal<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    element: &DeviceElement,
    bezel: &marquee_scene::BezelImage,
    placement: &Placement,
    at: &JsonPointer,
) -> Vec<DrawOp> {
    let screen = placement.body.deflated(scaled(bezel.screen_inset, placement.factor));

    let mut ops = vec![
        DrawOp::PushClip { path: PathData::Rect(screen), antialias: true },
        screen_fill(pass, element, screen, at),
        DrawOp::PopClip,
    ];

    match pass.asset(&bezel.src, &at.child("bezelImage").child("src")) {
        // Drawn over the screenshot: the artwork's own transparent screen
        // region is what the screenshot shows through.
        Some(meta) => ops.push(DrawOp::FillPath {
            path: PathData::Rect(placement.body),
            paint: Paint::Image {
                asset: meta.id,
                transform: cover(meta, placement.body),
                adjust: ImageAdjust::default(),
            },
            blend: BlendMode::Normal,
        }),
        None => ops.push(placeholder(placement.body)),
    }

    ops
}

fn scaled(inset: marquee_scene::Inset, factor: f32) -> marquee_scene::Inset {
    marquee_scene::Inset {
        top: inset.top * factor,
        right: inset.right * factor,
        bottom: inset.bottom * factor,
        left: inset.left * factor,
    }
}

/// The screenshot, cropped by `sourceInset` and covering the screen.
fn screen_fill<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    element: &DeviceElement,
    screen: Rect,
    at: &JsonPointer,
) -> DrawOp {
    let Some(src) = element.source.as_ref() else {
        // The one field with no default (§7). Absent is not an error on its
        // own — an editor draws an empty phone until a shot is dropped in.
        return DrawOp::FillPath {
            path: PathData::Rect(screen),
            paint: Paint::Solid(EMPTY_SCREEN),
            blend: BlendMode::Normal,
        };
    };
    let Some(meta) = pass.asset(src, &at.child("source")) else {
        return placeholder(screen);
    };

    DrawOp::FillPath {
        path: PathData::Rect(screen),
        paint: Paint::Image {
            asset: meta.id,
            transform: cropped_cover(meta, screen, element.source_inset.unwrap_or_default()),
            adjust: ImageAdjust::default(),
        },
        blend: BlendMode::Normal,
    }
}

fn cover(meta: AssetMeta, into: Rect) -> Affine {
    cropped_cover(meta, into, marquee_scene::Inset::default())
}

/// Maps the asset's pixels onto `into`, after trimming `crop` from the source.
///
/// The trim is applied in source pixels — a status bar is 60 px of screenshot
/// whatever size the device draws at.
fn cropped_cover(meta: AssetMeta, into: Rect, crop: marquee_scene::Inset) -> Affine {
    let kept = (
        (meta.size.w as f32 - crop.left - crop.right).max(1.0),
        (meta.size.h as f32 - crop.top - crop.bottom).max(1.0),
    );
    let scale = (into.w / kept.0).max(into.h / kept.1);

    Affine {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: scale,
        e: into.x + (into.w - kept.0 * scale) / 2.0 - crop.left * scale,
        f: into.y + (into.h - kept.1 * scale) / 2.0 - crop.top * scale,
    }
}

fn cutout_op(cutout: &Cutout, placement: &Placement, colour: Rgba) -> DrawOp {
    let rect = Rect::new(
        placement.screen.x + cutout.rect.x * placement.factor,
        placement.screen.y + cutout.rect.y * placement.factor,
        cutout.rect.w * placement.factor,
        cutout.rect.h * placement.factor,
    );
    let path = match cutout.kind {
        CutoutKind::Hole => {
            PathData::Ellipse { center: rect.center(), rx: rect.w / 2.0, ry: rect.h / 2.0 }
        }
        CutoutKind::Notch | CutoutKind::Island => {
            PathData::RoundedRect { rect, radius: cutout.corner_radius * placement.factor }
        }
    };

    DrawOp::FillPath { path, paint: Paint::Solid(colour), blend: BlendMode::Normal }
}

/// Slivers along the body's edge. Seen head-on a side button is a thin line, so
/// that is what this draws — enough to read as hardware, not enough to pretend
/// the slab has depth it has not been given until Phase 4.
fn buttons(buttons: &[Button], placement: &Placement, bezel: &Bezel, colour: Rgba) -> Vec<DrawOp> {
    let depth = bezel.width * placement.factor * BUTTON_DEPTH;
    let body = placement.body;

    buttons
        .iter()
        .map(|button| {
            let offset = button.offset * placement.factor;
            let length = button.length * placement.factor;
            let rect = match button.side {
                DeviceSide::Left => Rect::new(body.x - depth, body.y + offset, depth, length),
                DeviceSide::Right => Rect::new(body.right(), body.y + offset, depth, length),
                DeviceSide::Top => Rect::new(body.x + offset, body.y - depth, length, depth),
                DeviceSide::Bottom => Rect::new(body.x + offset, body.bottom(), length, depth),
            };
            DrawOp::FillPath {
                path: PathData::RoundedRect { rect, radius: depth / 2.0 },
                paint: Paint::Solid(colour),
                blend: BlendMode::Normal,
            }
        })
        .collect()
}

/// A soft diagonal highlight across the glass.
fn glare_op(screen: Rect, opacity: f32, degrees: f32) -> DrawOp {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let diagonal = screen.w.hypot(screen.h);
    let half_band = diagonal * GLARE_WIDTH / 2.0;
    let centre = screen.center();
    // Along the band, and across it.
    let along = Point { x: cos * diagonal, y: sin * diagonal };
    let across = Point { x: -sin * half_band, y: cos * half_band };
    let corner = |towards: f32, side: f32| Point {
        x: centre.x + along.x * towards + across.x * side,
        y: centre.y + along.y * towards + across.y * side,
    };

    let white = Rgba { r: 255, g: 255, b: 255, a: (255.0 * opacity.clamp(0.0, 1.0)) as u8 };
    DrawOp::FillPath {
        path: PathData::Quad(Quad([
            corner(-0.5, -1.0),
            corner(0.5, -1.0),
            corner(0.5, 1.0),
            corner(-0.5, 1.0),
        ])),
        paint: Paint::LinearGradient {
            stops: vec![
                ColorStop { color: Rgba { a: 0, ..white }, at: 0.0 },
                ColorStop { color: white, at: 0.5 },
                ColorStop { color: Rgba { a: 0, ..white }, at: 1.0 },
            ],
            from: corner(0.0, -1.0),
            to: corner(0.0, 1.0),
        },
        // Light adds; it does not paint over.
        blend: BlendMode::Screen,
    }
}

fn report_unsupported_pose<S: AssetSource>(
    pass: &mut Pass<'_, S>,
    element: &DeviceElement,
    at: &JsonPointer,
) {
    let tilted = match element.pose {
        Some(Pose::Concrete(angles)) => {
            angles.rotate_x.0 != 0.0 || angles.rotate_y.0 != 0.0 || angles.rotate_z.0 != 0.0
        }
        // Resolution has already expanded every preset, so a preset surviving
        // here is a document that was never resolved — not this file's problem.
        Some(Pose::Preset(_)) | None => false,
    };

    if tilted {
        pass.report(
            Diagnostic::warning(
                at.child("pose"),
                DiagnosticCode::UnsupportedFeature { feature: "3D pose".into() },
                "this build draws devices flat; the pose is recorded but not applied",
            )
            .with_hint("3D pose arrives in Phase 4 (§12)"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::tests::{a_device, a_pass, no_assets, with_asset};

    const SLOT: Rect = Rect { x: 0.0, y: 0.0, w: 1000.0, h: 1600.0 };

    fn element(json: &str) -> DeviceElement {
        serde_json::from_str(json).expect("fixture should parse")
    }

    fn at() -> JsonPointer {
        JsonPointer::new("/frames/0/device").unwrap()
    }

    fn fills(ops: &[DrawOp]) -> Vec<&DrawOp> {
        ops.iter().filter(|op| matches!(op, DrawOp::FillPath { .. })).collect()
    }

    #[test]
    fn a_device_is_drawn_inside_its_slot() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        emit(&mut pass, &element("{}"), &a_device(), SLOT, &at());

        let body = pass.bounds[&at()];
        assert!(body.w <= SLOT.w && body.h <= SLOT.h);
    }

    #[test]
    fn the_slab_keeps_the_catalog_aspect_ratio() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let spec = a_device();

        emit(&mut pass, &element("{}"), &spec, SLOT, &at());

        let body = pass.bounds[&at()];
        let natural = (spec.screen.w as f32 + spec.bezel.width * 2.0)
            / (spec.screen.h as f32 + spec.bezel.width * 2.0);
        assert!((body.w / body.h - natural).abs() < 0.001);
    }

    #[test]
    fn scale_shrinks_the_device_without_moving_its_centre() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        emit(&mut pass, &element(r#"{"scale":0.5}"#), &a_device(), SLOT, &at());

        let body = pass.bounds[&at()];
        assert!((body.center().x - SLOT.center().x).abs() < 0.001);
        assert!(body.h < SLOT.h / 2.0 + 1.0);
    }

    #[test]
    fn an_anchored_device_hangs_from_the_point_it_names() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let json = r#"{"scale":0.5,"position":{"x":500,"y":200},"anchor":"top"}"#;

        emit(&mut pass, &element(json), &a_device(), SLOT, &at());

        let body = pass.bounds[&at()];
        assert!((body.y - 200.0).abs() < 0.001);
        assert!((body.center().x - 500.0).abs() < 0.001);
    }

    /// Regression: percentage overrides used to resolve against the slot and
    /// then be multiplied by the fit factor, so `"10%"` and its equivalent in
    /// pixels placed the bezel differently.
    #[test]
    fn a_percentage_bezel_matches_the_same_bezel_written_in_pixels() {
        let spec = a_device();
        let tenth = spec.screen.w as f32 / 10.0;
        let assets = no_assets();

        let placed = |json: &str| {
            let mut pass = a_pass(&assets);
            let ops = emit(&mut pass, &element(json), &a_device(), SLOT, &at());
            let DrawOp::FillPath { path: PathData::RoundedRect { rect, .. }, .. } = ops[0] else {
                panic!("expected the body fill");
            };
            (pass.bounds[&at()], rect)
        };

        assert_eq!(placed(r#"{"bezelWidth":"10%"}"#), placed(&format!(r#"{{"bezelWidth":{tenth}}}"#)));
    }

    #[test]
    fn the_screen_is_clipped_so_the_screenshot_cannot_escape_the_bezel() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element("{}"), &a_device(), SLOT, &at());

        let clip = ops.iter().position(|op| matches!(op, DrawOp::PushClip { .. }));
        let pop = ops.iter().position(|op| matches!(op, DrawOp::PopClip));
        assert!(clip.is_some() && pop > clip);
    }

    #[test]
    fn a_device_without_a_screenshot_draws_an_empty_screen_rather_than_failing() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element("{}"), &a_device(), SLOT, &at());

        assert!(!pass.diagnostics.iter().any(|d| d.severity == marquee_scene::Severity::Error));
        assert!(fills(&ops).iter().any(|op| matches!(
            op,
            DrawOp::FillPath { paint: Paint::Solid(colour), .. } if *colour == EMPTY_SCREEN
        )));
    }

    #[test]
    fn a_named_but_missing_screenshot_is_an_error_with_the_slot_that_named_it() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        emit(&mut pass, &element(r#"{"source":"shots/01.png"}"#), &a_device(), SLOT, &at());

        let reported = pass.diagnostics.iter().find(|d| d.path == at().child("source"));
        assert!(reported.is_some(), "§9.2 needs the pointer that named the asset");
    }

    #[test]
    fn a_screenshot_is_painted_into_the_screen() {
        let assets = with_asset(600, 1300);
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element(r#"{"source":"shots/01.png"}"#), &a_device(), SLOT, &at());

        assert!(ops.iter().any(|op| matches!(
            op,
            DrawOp::FillPath { paint: Paint::Image { .. }, .. }
        )));
    }

    #[test]
    fn a_cutout_is_drawn_over_the_screen_in_bezel_colour() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let mut spec = a_device();
        spec.cutout = Some(Cutout {
            kind: CutoutKind::Island,
            rect: Rect::new(100.0, 20.0, 200.0, 60.0),
            corner_radius: 30.0,
        });

        let ops = emit(&mut pass, &element("{}"), &spec, SLOT, &at());

        let cutout = ops.iter().rev().find(|op| matches!(op, DrawOp::FillPath { .. }));
        assert!(matches!(
            cutout,
            Some(DrawOp::FillPath { path: PathData::RoundedRect { .. }, paint: Paint::Solid(c), .. })
                if *c == spec.bezel.color
        ));
    }

    #[test]
    fn buttons_sit_outside_the_body_edge() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let mut spec = a_device();
        spec.buttons = vec![Button { side: DeviceSide::Left, offset: 100.0, length: 200.0 }];

        let ops = emit(&mut pass, &element("{}"), &spec, SLOT, &at());

        let body = pass.bounds[&at()];
        let DrawOp::FillPath { path: PathData::RoundedRect { rect, .. }, .. } = ops[0] else {
            panic!("buttons are drawn under the body");
        };
        assert!(rect.right() <= body.x + 0.001);
    }

    #[test]
    fn a_device_shadow_is_cast_before_the_body() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element(r#"{"shadow":"soft"}"#), &a_device(), SLOT, &at());

        assert!(matches!(ops[0], DrawOp::Layer { .. }));
    }

    #[test]
    fn a_tilted_pose_renders_flat_and_says_so() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let tilted = r#"{"pose":{"rotateY":-22,"rotateX":6,"rotateZ":0,"focal":2000}}"#;

        emit(&mut pass, &element(tilted), &a_device(), SLOT, &at());

        assert!(
            pass.diagnostics
                .iter()
                .any(|d| matches!(&d.code, DiagnosticCode::UnsupportedFeature { feature } if feature == "3D pose")),
            "output that differs from the document must be reported, not silent"
        );
    }

    #[test]
    fn a_flat_pose_reports_nothing() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let flat = r#"{"pose":{"rotateY":0,"rotateX":0,"rotateZ":0,"focal":2000}}"#;

        emit(&mut pass, &element(flat), &a_device(), SLOT, &at());

        assert!(pass.diagnostics.is_empty());
    }

    #[test]
    fn a_bezel_image_replaces_the_procedural_slab() {
        let assets = with_asset(400, 800);
        let mut pass = a_pass(&assets);
        let json = r#"{"bezelImage":{"src":"bezel.png","screenInset":{"top":40,"right":20,"bottom":40,"left":20}}}"#;

        let ops = emit(&mut pass, &element(json), &a_device(), SLOT, &at());

        assert!(matches!(ops.last(), Some(DrawOp::FillPath { paint: Paint::Image { .. }, .. })));
    }
}
