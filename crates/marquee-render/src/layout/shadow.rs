//! Shadow presets, and the layer stack that casts one.
//!
//! Preset expansion happens here rather than in the domain's resolver, and the
//! reason is worth recording: the resolver expands *strings* found anywhere in
//! the document, so teaching it `"soft"` would rewrite any caption that happened
//! to read "soft" into a shadow object. Shadows are expanded from a typed slot,
//! where no such collision exists.
//!
//! The numbers are tuned for store-size frames (~1300 px wide) and are tuning
//! data, not contract — the same status as the pose table in the domain.

use marquee_scene::{
    ColorRef, Point, Rect, Reflection, ReflectionPreset, ReflectionSpec, Rgba, Shadow, ShadowPreset,
    ShadowSpec,
};

use crate::layout::ir::{Affine, BlendMode, DrawOp, LayerEffect, Paint, PathData, Quad};

/// Expands the semantic form. `None` means "draw no shadow", which is what
/// `"none"` and an absent field both mean.
pub(crate) fn concrete(shadow: Option<&Shadow>) -> Option<ShadowSpec> {
    let spec = |offset_y: f32, blur: f32, opacity: f32, elevation: f32| ShadowSpec {
        offset: Point { x: 0.0, y: offset_y },
        blur,
        spread: 0.0,
        opacity,
        color: ColorRef::Literal(Rgba::OPAQUE_BLACK),
        elevation,
    };

    match shadow? {
        Shadow::Concrete(concrete) => Some(concrete.clone()),
        Shadow::Preset(ShadowPreset::None) => None,
        Shadow::Preset(ShadowPreset::Soft) => Some(spec(24.0, 48.0, 0.30, 0.0)),
        Shadow::Preset(ShadowPreset::Medium) => Some(spec(16.0, 32.0, 0.42, 0.0)),
        Shadow::Preset(ShadowPreset::Hard) => Some(spec(8.0, 10.0, 0.55, 0.0)),
        // The device-meets-surface shadow of §5.3: close, wide and soft, with a
        // non-zero elevation so the §5.3 falloff has something to read.
        Shadow::Preset(ShadowPreset::Contact) => Some(spec(12.0, 28.0, 0.45, 1.0)),
    }
}

/// Wraps a silhouette in the offset, blur and opacity that make it a shadow.
///
/// The caller supplies the shape already painted in the shadow's colour —
/// glyphs for a caption, a rounded rect for a box — because only the caller
/// knows what the silhouette of its element is.
pub(crate) fn cast(spec: &ShadowSpec, silhouette: Vec<DrawOp>) -> Vec<DrawOp> {
    if silhouette.is_empty() {
        return silhouette;
    }

    let mut ops = silhouette;
    if spec.offset.x != 0.0 || spec.offset.y != 0.0 {
        ops = vec![DrawOp::Layer { ops, effect: LayerEffect::Offset(spec.offset) }];
    }
    if spec.blur > 0.0 {
        // The schema's `blur` is a visual radius; a Gaussian sigma of a third
        // of it is the conventional match, and it is what keeps a "blur: 48"
        // shadow from reaching three times further than it looks.
        ops = vec![DrawOp::Layer { ops, effect: LayerEffect::Blur { sigma: spec.blur / 3.0 } }];
    }

    vec![DrawOp::Layer { ops, effect: LayerEffect::Opacity(spec.opacity.clamp(0.0, 1.0)) }]
}

/// §5.3 step 5: the shadow a posed device casts onto the surface it stands on,
/// from `footprint` — the patch where the slab meets that surface.
///
/// `elevation` is the only field that drives it, and it drives three things
/// together: a device held further from the surface throws a shadow that is
/// softer, weaker and further away. Driving the blur alone, which is all §5.3's
/// wording asks for, reads as a smudge under the device rather than as a lift.
pub(crate) fn contact(spec: &ShadowSpec, footprint: Quad) -> Vec<DrawOp> {
    let lift = 1.0 + spec.elevation.max(0.0);
    let lifted = ShadowSpec {
        offset: Point { x: spec.offset.x * lift, y: spec.offset.y * lift },
        blur: spec.blur * lift,
        opacity: spec.opacity / lift,
        ..spec.clone()
    };

    cast(
        &lifted,
        vec![DrawOp::FillPath {
            path: PathData::Quad(footprint),
            paint: Paint::Solid(colour(spec)),
            blend: BlendMode::Normal,
        }],
    )
}

/// Expands a reflection's semantic form. `None` means "draw none".
pub(crate) fn concrete_reflection(reflection: Option<&Reflection>) -> Option<ReflectionSpec> {
    match reflection? {
        Reflection::Concrete(concrete) => Some(concrete.clone()),
        Reflection::Preset(ReflectionPreset::None) => None,
        Reflection::Preset(ReflectionPreset::Subtle) => {
            Some(ReflectionSpec { strength: 0.22, length: 0.35, gap: None })
        }
        Reflection::Preset(ReflectionPreset::Mirror) => {
            Some(ReflectionSpec { strength: 0.45, length: 0.9, gap: None })
        }
    }
}

/// The device mirrored below its own baseline, fading with distance.
///
/// A sibling of [`contact`] rather than an `Overlay`: an overlay is handed a
/// rectangle and stacks over a composed background, before any element exists,
/// so it could not know where the device is — and this is defined entirely by
/// that. Drawn *before* the contact shadow, because the shadow lies on the
/// surface and the reflection is in it.
///
/// `gap` arrives resolved: `ReflectionSpec::gap` is a `Dimension`, and the
/// percentages in one are measured against the device's own space, which is
/// knowledge `device.rs` holds and this module does not.
pub(crate) fn reflection(group: &[DrawOp], body: Rect, spec: &ReflectionSpec, gap: f32) -> Vec<DrawOp> {
    let strength = spec.strength.clamp(0.0, 1.0);
    let length = spec.length.max(0.0);
    if group.is_empty() || strength == 0.0 || length == 0.0 {
        return Vec::new();
    }

    // Mirroring about `axis` maps y to `2 * axis - y`, which puts the body's
    // bottom edge at the top of the reflection and its top edge furthest away.
    let axis = body.y + body.h + gap / 2.0;
    let mirror = Affine::scale(1.0, -1.0).then_translate(0.0, 2.0 * axis);

    let top = body.y + body.h + gap;
    vec![DrawOp::Layer {
        ops: vec![DrawOp::Layer {
            ops: group.to_vec(),
            effect: LayerEffect::Transform(mirror),
        }],
        // `strength` rides on the ramp's near end rather than on an `Opacity`
        // layer of its own: one multiplication either way, and one fewer
        // offscreen for `raster/` to allocate per device.
        effect: LayerEffect::Fade {
            top,
            bottom: top + body.h * length,
            top_alpha: strength,
            bottom_alpha: 0.0,
        },
    }]
}

/// The colour a shadow silhouette is painted in.
pub(crate) fn colour(spec: &ShadowSpec) -> Rgba {
    match &spec.color {
        ColorRef::Literal(rgba) => *rgba,
        ColorRef::Token(_) => Rgba::OPAQUE_BLACK,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::ir::{BlendMode, Paint, PathData};

    fn a_shape() -> Vec<DrawOp> {
        vec![DrawOp::FillPath {
            path: PathData::Rect(Rect::new(0.0, 0.0, 10.0, 10.0)),
            paint: Paint::Solid(Rgba::OPAQUE_BLACK),
            blend: BlendMode::Normal,
        }]
    }

    fn preset(json: &str) -> Shadow {
        serde_json::from_str(json).expect("fixture should parse")
    }

    fn a_reflection(json: &str) -> Reflection {
        serde_json::from_str(json).expect("fixture should parse")
    }

    const BODY: Rect = Rect { x: 100.0, y: 200.0, w: 300.0, h: 600.0 };

    fn subtle() -> ReflectionSpec {
        ReflectionSpec { strength: 0.25, length: 0.4, gap: None }
    }

    #[test]
    fn the_none_reflection_preset_draws_nothing() {
        assert_eq!(concrete_reflection(Some(&a_reflection("\"none\""))), None);
    }

    #[test]
    fn an_absent_reflection_draws_nothing() {
        assert_eq!(concrete_reflection(None), None);
    }

    #[test]
    fn a_reflection_of_nothing_is_nothing() {
        let ops = reflection(&[], BODY, &subtle(), 0.0);

        assert!(ops.is_empty(), "an empty group has no reflection to draw");
    }

    #[test]
    fn a_reflection_at_zero_strength_draws_nothing() {
        let spec = ReflectionSpec { strength: 0.0, ..subtle() };

        let ops = reflection(&a_shape(), BODY, &spec, 0.0);

        assert!(ops.is_empty(), "an invisible reflection should cost no offscreen");
    }

    #[test]
    fn a_reflection_starts_at_the_devices_baseline() {
        let ops = reflection(&a_shape(), BODY, &subtle(), 0.0);

        let DrawOp::Layer { effect: LayerEffect::Fade { top, .. }, .. } = &ops[0] else {
            panic!("a reflection fades");
        };
        assert_eq!(*top, BODY.y + BODY.h);
    }

    #[test]
    fn a_gap_pushes_the_reflection_away_from_the_device() {
        let ops = reflection(&a_shape(), BODY, &subtle(), 40.0);

        let DrawOp::Layer { effect: LayerEffect::Fade { top, .. }, .. } = &ops[0] else {
            panic!("a reflection fades");
        };
        assert_eq!(*top, BODY.y + BODY.h + 40.0);
    }

    #[test]
    fn the_ramp_runs_the_stated_fraction_of_the_devices_height() {
        let spec = ReflectionSpec { strength: 0.25, length: 0.5, gap: None };

        let ops = reflection(&a_shape(), BODY, &spec, 0.0);

        let DrawOp::Layer { effect: LayerEffect::Fade { top, bottom, .. }, .. } = &ops[0] else {
            panic!("a reflection fades");
        };
        assert_eq!(*bottom - *top, BODY.h * 0.5);
    }

    #[test]
    fn the_ramp_starts_at_the_stated_strength_and_reaches_nothing() {
        let ops = reflection(&a_shape(), BODY, &subtle(), 0.0);

        let DrawOp::Layer { effect: LayerEffect::Fade { top_alpha, bottom_alpha, .. }, .. } =
            &ops[0]
        else {
            panic!("a reflection fades");
        };
        assert_eq!((*top_alpha, *bottom_alpha), (0.25, 0.0));
    }

    #[test]
    fn a_reflection_mirrors_the_group_about_the_baseline() {
        let ops = reflection(&a_shape(), BODY, &subtle(), 0.0);

        let DrawOp::Layer { ops: inner, .. } = &ops[0] else { panic!("a reflection fades") };
        let DrawOp::Layer { effect: LayerEffect::Transform(mirror), .. } = &inner[0] else {
            panic!("a reflection is a mirrored copy");
        };
        // The body's bottom edge is the fold, so it maps to itself; its top
        // edge lands a body-height below.
        let baseline = BODY.y + BODY.h;
        assert_eq!(mirror.apply(Point { x: 0.0, y: baseline }).y, baseline);
        assert_eq!(mirror.apply(Point { x: 0.0, y: BODY.y }).y, baseline + BODY.h);
    }

    #[test]
    fn the_none_preset_casts_no_shadow() {
        assert_eq!(concrete(Some(&preset("\"none\""))), None);
    }

    #[test]
    fn an_absent_shadow_casts_no_shadow() {
        assert_eq!(concrete(None), None);
    }

    #[test]
    fn a_preset_expands_to_a_concrete_spec() {
        let expanded = concrete(Some(&preset("\"soft\""))).expect("soft casts a shadow");

        assert!(expanded.blur > 0.0 && expanded.opacity > 0.0);
    }

    #[test]
    fn a_concrete_shadow_is_used_as_written() {
        let authored = preset(
            r##"{"offset":{"x":4,"y":8},"blur":2,"opacity":0.9,"color":"#112233"}"##,
        );

        let expanded = concrete(Some(&authored)).expect("a concrete shadow casts itself");

        assert_eq!(expanded.offset, Point { x: 4.0, y: 8.0 });
        assert_eq!(colour(&expanded), Rgba { r: 0x11, g: 0x22, b: 0x33, a: 255 });
    }

    #[test]
    fn casting_nests_offset_inside_blur_inside_opacity() {
        let spec = concrete(Some(&preset("\"soft\""))).unwrap();

        let ops = cast(&spec, a_shape());

        let [DrawOp::Layer { ops: blurred, effect: LayerEffect::Opacity(_) }] = &ops[..] else {
            panic!("the outermost layer carries opacity");
        };
        let [DrawOp::Layer { ops: offset, effect: LayerEffect::Blur { .. } }] = &blurred[..] else {
            panic!("blur wraps the offset silhouette");
        };
        assert!(matches!(offset[..], [DrawOp::Layer { effect: LayerEffect::Offset(_), .. }]));
    }

    #[test]
    fn a_shadow_with_no_offset_or_blur_is_only_an_opacity_layer() {
        let spec = ShadowSpec {
            offset: Point { x: 0.0, y: 0.0 },
            blur: 0.0,
            spread: 0.0,
            opacity: 0.5,
            color: ColorRef::Literal(Rgba::OPAQUE_BLACK),
            elevation: 0.0,
        };

        let ops = cast(&spec, a_shape());

        assert!(matches!(ops[..], [DrawOp::Layer { effect: LayerEffect::Opacity(_), .. }]));
    }

    #[test]
    fn casting_nothing_produces_nothing() {
        let spec = concrete(Some(&preset("\"hard\""))).unwrap();

        assert!(cast(&spec, Vec::new()).is_empty(), "an empty element has no silhouette");
    }
}
