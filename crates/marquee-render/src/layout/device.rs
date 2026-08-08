//! The device mockup: a rounded slab, its screen, its cutout and its buttons
//! (§5.2).
//!
//! Procedural, not a licensed bezel PNG — that is what buys arbitrary sizes,
//! recolourable frames and no 400 MB asset library. The optional `bezelImage`
//! escape hatch is honoured for anyone who wants photoreal hardware instead.
//!
//! The slab is composed flat and then *turned*: §5.3's pose is a pass over the
//! ops this file already emits, never a second way of building them. A pose of
//! zero produces the same `Vec<DrawOp>` it always did, which is what makes "no
//! regression on flat devices" an equality rather than a picture to squint at.

use marquee_scene::{
    Bezel, Button, Cutout, CutoutKind, DeviceElement, DeviceSide, DeviceSpec, Dimension,
    JsonPointer, Point, Pose, PoseAngles, Rect, Rgba, ShadowSpec,
};

use crate::assets::AssetMeta;
use crate::layout::geometry::{CENTRED, anchored, fitted, point_in};
use crate::layout::ir::{
    Affine, BlendMode, ColorStop, DrawOp, ImageAdjust, LayerEffect, Paint, PathData, Quad,
};
use crate::layout::project::Projection;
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
    let placement = place(element, spec, slot);
    let pose = concrete_pose(element);
    let projection = pose.and_then(|angles| Projection::new(angles, placement.natural, placement.body));
    let thickness = length(element.thickness, spec.thickness, spec.screen.w as f32);

    let flat = match element.bezel_image.as_ref() {
        Some(bezel) => photoreal(pass, element, bezel, &placement, at),
        None => procedural(pass, element, spec, &placement, at),
    };

    let body = match projection.as_ref() {
        Some(projection) => posed(flat, projection, thickness, bezel_colour(element, spec)),
        None => rolled(flat, pose, placement.body),
    };

    let mut ops = Vec::new();
    // Under everything: the shadow lies *on* the surface, the reflection is
    // *in* it, so the reflection goes down first.
    if let Some(reflection_spec) = shadow::concrete_reflection(element.reflection.as_ref()) {
        // Measured in the device's own space and then scaled by the fit, the
        // same rule `bezelWidth` and `cornerRadius` follow — resolving it
        // against the slot would put a percentage through the fit twice.
        let gap = length(reflection_spec.gap, 0.0, spec.screen.w as f32) * placement.factor;
        ops.extend(shadow::reflection(&body, placement.body, &reflection_spec, gap));
    }
    if let Some(shadow_spec) = shadow::concrete(element.shadow.as_ref()) {
        ops.extend(cast_shadow(&shadow_spec, &placement, projection.as_ref()));
    }
    ops.extend(body);

    pass.bounds.insert(at.clone(), outline(&placement, projection.as_ref(), pose, thickness));
    if let Some(corners) = shape(&placement, projection.as_ref(), pose) {
        pass.outlines.insert(at.clone(), corners);
    }
    ops
}

/// The pose as angles, or `None` when there is nothing out of the ordinary to
/// do. Resolution has already expanded every preset, so a preset surviving
/// here is a document that was never resolved — not this file's problem.
fn concrete_pose(element: &DeviceElement) -> Option<PoseAngles> {
    match element.pose.as_ref()? {
        Pose::Concrete(angles) => Some(*angles),
        Pose::Preset(_) => None,
    }
}

/// Where and how big the device is, once fitting, scale and anchoring have been
/// applied. `factor` carries the fit so that radii, bezels and cutouts scale
/// with the slab rather than staying at catalog pixel sizes.
struct Placement {
    body: Rect,
    screen: Rect,
    /// The body's size in the catalog's own pixels, before the fit. The pose is
    /// computed in this space so that one set of angles reads the same at every
    /// device class and every `scale`.
    natural: (f32, f32),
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
        natural,
        factor,
        corner_radius,
        // The screen's corners follow the body's, minus the bezel — a constant
        // radius would leave a crescent of bezel at each corner.
        screen_radius: (corner_radius - inset).max(0.0),
    }
}

/// The frame's colour, which the extruded edges are shaded from. A token has no
/// meaning this far down — resolution has already replaced the ones it knows.
fn bezel_colour(element: &DeviceElement, spec: &DeviceSpec) -> Rgba {
    element
        .bezel_color
        .as_ref()
        .and_then(|color| match color {
            marquee_scene::ColorRef::Literal(rgba) => Some(*rgba),
            marquee_scene::ColorRef::Token(_) => None,
        })
        .unwrap_or(spec.bezel.color)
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
    let bezel_colour = bezel_colour(element, spec);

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

// ------------------------------------------------------------------ depth --

/// The flat composition, turned: its extruded edges behind it, and the art
/// itself mapped onto the projected face.
///
/// What the warp maps is the rectangle the art *covers*, not the body — buttons
/// sit outside the body, and stretching them back into it would be a different
/// device.
fn posed(
    flat: Vec<DrawOp>,
    projection: &Projection,
    thickness: f32,
    bezel: Rgba,
) -> Vec<DrawOp> {
    let Some(ink) = flat.iter().filter_map(DrawOp::bounds).reduce(Rect::union) else {
        return flat;
    };

    let mut ops = extrusion(projection, thickness, bezel);
    ops.push(DrawOp::Layer { ops: flat, effect: LayerEffect::Warp(projection.quad_of(ink)) });
    ops
}

/// A pose that is only a roll needs no projection — rotation in the plane is
/// affine, and `text.rs` already turns captions this way.
fn rolled(flat: Vec<DrawOp>, pose: Option<PoseAngles>, body: Rect) -> Vec<DrawOp> {
    match roll(pose) {
        Some(degrees) => vec![DrawOp::Layer {
            ops: flat,
            effect: LayerEffect::Transform(Affine::rotate_about(degrees, body.center())),
        }],
        None => flat,
    }
}

fn roll(pose: Option<PoseAngles>) -> Option<f32> {
    pose.map(|angles| angles.rotate_z.0).filter(|degrees| *degrees != 0.0)
}

/// §5.3 step 4: the side faces the turn has brought into view, painted from far
/// to near so the slab occludes its own far edge.
fn extrusion(projection: &Projection, thickness: f32, bezel: Rgba) -> Vec<DrawOp> {
    projection
        .side_faces(thickness)
        .into_iter()
        .map(|face| DrawOp::FillPath {
            path: PathData::Quad(face.quad),
            paint: Paint::Solid(shade(bezel, face.side)),
            blend: BlendMode::Normal,
        })
        .collect()
}

/// How much of its colour each edge keeps.
///
/// Not a lighting model: the schema names no light direction, and inventing one
/// here would be a schema decision made in the wrong place. These are the
/// conventional cues — the top edge catches light, the bottom sits in shadow,
/// the sides fall between.
fn shade(base: Rgba, side: DeviceSide) -> Rgba {
    let keep = match side {
        DeviceSide::Top => 0.85,
        DeviceSide::Left | DeviceSide::Right => 0.70,
        DeviceSide::Bottom => 0.55,
    };
    let dim = |channel: u8| (channel as f32 * keep).round() as u8;

    Rgba { r: dim(base.r), g: dim(base.g), b: dim(base.b), a: base.a }
}

/// §5.3 step 5 when the device is posed, and the ordinary silhouette otherwise.
///
/// A flat device has no ground plane to project onto — `elevation` describes a
/// height above a surface the picture does not show — so it keeps casting the
/// shadow of its own outline.
fn cast_shadow(
    spec: &ShadowSpec,
    placement: &Placement,
    projection: Option<&Projection>,
) -> Vec<DrawOp> {
    let silhouette = |path| {
        vec![DrawOp::FillPath {
            path,
            paint: Paint::Solid(shadow::colour(spec)),
            blend: BlendMode::Normal,
        }]
    };

    match projection {
        // Lifted off a surface: the shadow is of the patch the slab stands on.
        Some(projection) if spec.elevation > 0.0 => {
            shadow::contact(spec, projection.footprint())
        }
        // Turned but not lifted: still the device's own outline, but the
        // outline it has *now*. Casting the untilted body here put a square-on
        // shadow behind a turned device — including on §7's own example, which
        // poses two frames and gives all three a soft shadow.
        Some(projection) => shadow::cast(spec, silhouette(PathData::Quad(projection.face()))),
        None => shadow::cast(spec, silhouette(placement.body_path())),
    }
}

/// What the editor hit-tests and hangs handles from (Flow Y).
fn outline(
    placement: &Placement,
    projection: Option<&Projection>,
    pose: Option<PoseAngles>,
    thickness: f32,
) -> Rect {
    match (projection, roll(pose)) {
        (Some(projection), _) => projection.bounds(thickness),
        (None, Some(degrees)) => {
            Affine::rotate_about(degrees, placement.body.center()).map_rect(placement.body)
        }
        (None, None) => placement.body,
    }
}

/// The device's true corners, or `None` where it is square-on and the rectangle
/// [`outline`] publishes already says everything.
///
/// The posed arm is the **front face**, not a hull of the face and the side
/// faces `outline` unions in: a hull is a variable-length polygon, and the strip
/// it would add is the extrusion — around 2% of the body's width. What the
/// editor draws a selection around is the screen the author is looking at.
fn shape(
    placement: &Placement,
    projection: Option<&Projection>,
    pose: Option<PoseAngles>,
) -> Option<Quad> {
    match (projection, roll(pose)) {
        (Some(projection), _) => Some(projection.face()),
        (None, Some(degrees)) => {
            Some(Affine::rotate_about(degrees, placement.body.center()).map_quad(placement.body))
        }
        (None, None) => None,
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

    const TILTED: &str = r#"{"pose":{"rotateY":-22,"rotateX":6,"rotateZ":0,"focal":2000}}"#;

    fn warped(ops: &[DrawOp]) -> Option<&DrawOp> {
        ops.iter().find(|op| matches!(op, DrawOp::Layer { effect: LayerEffect::Warp(_), .. }))
    }

    #[test]
    fn a_flat_pose_draws_exactly_what_a_device_without_one_draws() {
        // The pose is a pass over the flat composition, so switching it off has
        // to leave that composition untouched — asserted on the ops rather than
        // on pixels, which is what the IR is for.
        let assets = no_assets();
        let flat = r#"{"pose":{"rotateY":0,"rotateX":0,"rotateZ":0,"focal":2000}}"#;

        let posed = emit(&mut a_pass(&assets), &element(flat), &a_device(), SLOT, &at());
        let plain = emit(&mut a_pass(&assets), &element("{}"), &a_device(), SLOT, &at());

        assert_eq!(posed, plain);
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
    fn a_tilted_pose_is_drawn_rather_than_reported() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element(TILTED), &a_device(), SLOT, &at());

        assert!(warped(&ops).is_some(), "the composition is mapped onto the projected face");
        assert!(pass.diagnostics.is_empty(), "nothing is left unimplemented to report");
    }

    #[test]
    fn the_warped_face_carries_the_whole_flat_composition() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element(TILTED), &a_device(), SLOT, &at());

        let Some(DrawOp::Layer { ops: inside, .. }) = warped(&ops) else {
            panic!("a posed device warps one group");
        };
        let plain = emit(&mut a_pass(&assets), &element("{}"), &a_device(), SLOT, &at());
        assert_eq!(inside, &plain, "the group is the flat device, unchanged");
    }

    #[test]
    fn a_roll_alone_turns_the_device_without_projecting_it() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let rolled = r#"{"pose":{"rotateY":0,"rotateX":0,"rotateZ":8,"focal":2000}}"#;

        let ops = emit(&mut pass, &element(rolled), &a_device(), SLOT, &at());

        assert!(warped(&ops).is_none(), "rotation in the plane is affine");
        assert!(matches!(
            ops.last(),
            Some(DrawOp::Layer { effect: LayerEffect::Transform(_), .. })
        ));
    }

    #[test]
    fn a_turned_device_shows_an_extruded_edge_before_its_face() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let thick = r#"{"pose":{"rotateY":-22,"rotateX":6,"rotateZ":0,"focal":2000},"thickness":60}"#;

        let ops = emit(&mut pass, &element(thick), &a_device(), SLOT, &at());

        let edge = ops.iter().position(|op| {
            matches!(op, DrawOp::FillPath { path: PathData::Quad(_), .. })
        });
        let face = ops.iter().position(|op| matches!(op, DrawOp::Layer { effect: LayerEffect::Warp(_), .. }));
        assert!(edge.is_some() && edge < face, "the slab must occlude its own far edge");
    }

    #[test]
    fn an_extruded_edge_is_darker_than_the_frame_it_belongs_to() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let spec = a_device();
        let thick = r#"{"pose":{"rotateY":-30,"rotateX":0,"rotateZ":0,"focal":2000},"thickness":60}"#;

        let ops = emit(&mut pass, &element(thick), &spec, SLOT, &at());

        let Some(DrawOp::FillPath { paint: Paint::Solid(edge), .. }) = ops
            .iter()
            .find(|op| matches!(op, DrawOp::FillPath { path: PathData::Quad(_), .. }))
        else {
            panic!("a turned slab shows an edge");
        };
        assert!(edge.r < spec.bezel.color.r, "the edge sits in shade");
    }

    #[test]
    fn a_device_with_no_thickness_shows_no_edge() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let flat_slab =
            r#"{"pose":{"rotateY":-30,"rotateX":0,"rotateZ":0,"focal":2000},"thickness":0}"#;

        let ops = emit(&mut pass, &element(flat_slab), &a_device(), SLOT, &at());

        assert!(!ops.iter().any(|op| matches!(op, DrawOp::FillPath { path: PathData::Quad(_), .. })));
    }

    #[test]
    fn a_posed_device_reports_bounds_that_cover_its_projected_face() {
        // Buttons are outside these bounds, exactly as they are for a flat
        // device — what is published is the body as drawn, not every pixel the
        // element paints.
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element(TILTED), &a_device(), SLOT, &at());

        let Some(DrawOp::Layer { effect: LayerEffect::Warp(face), .. }) = warped(&ops) else {
            panic!("a posed device warps one group");
        };
        let bounds = pass.bounds[&at()];
        let corners = face.bounds();
        assert!(
            bounds.x <= corners.x + 0.01 && bounds.right() >= corners.right() - 0.01,
            "horizontally: hit-testing {bounds:?} against a device at {corners:?}"
        );
        assert!(
            bounds.y <= corners.y + 0.01 && bounds.bottom() >= corners.bottom() - 0.01,
            "vertically: hit-testing {bounds:?} against a device at {corners:?}"
        );
    }

    #[test]
    fn a_posed_device_publishes_the_face_it_actually_draws() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element(TILTED), &a_device(), SLOT, &at());

        let Some(DrawOp::Layer { effect: LayerEffect::Warp(face), .. }) = warped(&ops) else {
            panic!("a posed device warps one group");
        };
        assert_eq!(
            pass.outlines[&at()],
            *face,
            "the outline the editor selects by is the quad the renderer drew onto"
        );
    }

    #[test]
    fn a_rolled_device_publishes_corners_the_bounding_box_only_approximates() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let rolled = r#"{"pose":{"rotateY":0,"rotateX":0,"rotateZ":30,"focal":2000}}"#;

        emit(&mut pass, &element(rolled), &a_device(), SLOT, &at());

        let corners = pass.outlines[&at()];
        assert_ne!(corners, Quad::of(pass.bounds[&at()]), "a roll is not axis-aligned");
        assert!(
            corners.0.iter().any(|corner| corner.y < pass.bounds[&at()].center().y),
            "the top corners rise above the middle of the box around them"
        );
    }

    #[test]
    fn a_square_on_device_publishes_no_outline() {
        // Sparse by design: an upright document carries nothing extra on every
        // repaint, which is what keeps §3.2 a non-question.
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        emit(&mut pass, &element("{}"), &a_device(), SLOT, &at());

        assert!(pass.outlines.is_empty(), "a rectangle already says everything");
    }

    /// The shape a cast shadow is the silhouette of, dug out of the nest of
    /// offset/blur/opacity layers `shadow::cast` wraps it in.
    fn shadow_silhouette(op: &DrawOp) -> &PathData {
        let mut current = op;
        loop {
            match current {
                DrawOp::Layer { ops, .. } => {
                    current = ops.first().expect("a cast shadow is never empty");
                }
                DrawOp::FillPath { path, .. } => return path,
                other => panic!("a shadow is layers around one fill, not {other:?}"),
            }
        }
    }

    #[test]
    fn a_contact_shadow_is_cast_from_the_footprint_the_pose_gives_it() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let contact = r#"{"pose":{"rotateY":-25,"rotateX":10,"rotateZ":0,"focal":2000},"shadow":"contact","thickness":60}"#;

        let ops = emit(&mut pass, &element(contact), &a_device(), SLOT, &at());

        let PathData::Quad(patch) = shadow_silhouette(&ops[0]) else {
            panic!("a contact shadow is cast from a projected patch");
        };
        let face = pass.bounds[&at()];
        assert!(
            patch.bounds().center().y > face.center().y,
            "the patch belongs under the device, not across it"
        );
    }

    #[test]
    fn a_turned_device_casts_the_shadow_of_the_outline_it_has_now() {
        // Regression: an ordinary shadow on a posed device used to be cast from
        // the *untilted* body, putting a square-on shadow behind a turned
        // device — the combination §7's own example uses.
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let json = r#"{"pose":{"rotateY":-25,"rotateX":6,"rotateZ":0,"focal":2000},"shadow":"soft"}"#;

        let ops = emit(&mut pass, &element(json), &a_device(), SLOT, &at());

        assert!(
            matches!(shadow_silhouette(&ops[0]), PathData::Quad(_)),
            "a turned device's shadow follows its projected face"
        );
    }

    #[test]
    fn a_flat_device_keeps_casting_the_shadow_of_its_own_outline() {
        // `elevation` describes a height above a surface a flat picture does
        // not show, so there is no ground plane to project onto.
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element(r#"{"shadow":"contact"}"#), &a_device(), SLOT, &at());

        assert!(matches!(shadow_silhouette(&ops[0]), PathData::RoundedRect { .. }));
    }

    #[test]
    fn a_reflection_is_drawn_before_the_device_it_mirrors() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element(r#"{"reflection":"subtle"}"#), &a_device(), SLOT, &at());

        assert!(
            matches!(&ops[0], DrawOp::Layer { effect: LayerEffect::Fade { .. }, .. }),
            "a reflection is under everything, or it is drawn over the device"
        );
    }

    #[test]
    fn a_reflection_is_drawn_under_the_shadow_that_lies_on_the_surface() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let json = r#"{"reflection":"subtle","shadow":"soft"}"#;

        let ops = emit(&mut pass, &element(json), &a_device(), SLOT, &at());

        assert!(matches!(&ops[0], DrawOp::Layer { effect: LayerEffect::Fade { .. }, .. }));
        assert!(
            matches!(shadow_silhouette(&ops[1]), PathData::RoundedRect { .. }),
            "the shadow sits on the surface; the reflection is in it"
        );
    }

    #[test]
    fn a_device_without_a_reflection_emits_no_extra_layer() {
        let assets = no_assets();
        let mut pass = a_pass(&assets);

        let ops = emit(&mut pass, &element("{}"), &a_device(), SLOT, &at());

        assert!(
            !ops.iter().any(|op| matches!(op, DrawOp::Layer { effect: LayerEffect::Fade { .. }, .. })),
            "an absent reflection must cost nothing"
        );
    }

    #[test]
    fn a_reflection_mirrors_the_posed_body_rather_than_the_flat_one() {
        // The reflection is taken from the composed group *after* the pose is
        // applied, so a turned device is reflected turned. Reflecting the flat
        // body would put a square-on copy under a tilted phone — the same
        // defect the shadow had.
        let assets = no_assets();
        let mut pass = a_pass(&assets);
        let json =
            r#"{"pose":{"rotateY":-25,"rotateX":6,"rotateZ":0,"focal":2000},"reflection":"mirror"}"#;

        let ops = emit(&mut pass, &element(json), &a_device(), SLOT, &at());

        let DrawOp::Layer { ops: outer, effect: LayerEffect::Fade { .. } } = &ops[0] else {
            panic!("a reflection fades");
        };
        let DrawOp::Layer { ops: mirrored, effect: LayerEffect::Transform(_) } = &outer[0] else {
            panic!("a reflection is a mirrored copy");
        };
        assert!(
            mirrored.iter().any(|op| matches!(
                op,
                DrawOp::Layer { effect: LayerEffect::Warp(_), .. }
            )),
            "the mirrored group must be the posed device, warp and all"
        );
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
