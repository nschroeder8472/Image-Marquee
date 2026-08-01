//! The two procedural fills: §5.4's seeded grain and its repeating patterns.
//!
//! Both arrive as a single op carrying five or six numbers rather than as the
//! thousands of primitives they stand for, so this is where they become ink.
//! Both are also pure functions of those numbers — no state, no ambient
//! randomness — which is what lets a sliced frame look the same as the sheet it
//! came from.

use marquee_scene::{Degrees, PatternKind, Rect, Rgba, Seed};
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, Mask, Paint, Path, PathBuilder, Pattern, Pixmap, Shader,
    SpreadMode, Transform,
};

use crate::prng::Prng;
use crate::raster::paint::to_color;
use crate::raster::path::to_skia_rect;

/// Separates grain from the mesh blobs that share a document's `seed`.
const GRAIN_SALT: u64 = 0x6772_6169_6E00;

/// What one `DrawOp::Noise` lays down, carried together for the same reason
/// [`Repeat`] is: the three numbers only mean anything as a set.
#[derive(Clone, Copy)]
pub(super) struct Grain {
    pub seed: Seed,
    /// The width of one cell, in frame pixels.
    pub size: f32,
    pub opacity: f32,
}

/// Draws seeded grain over `region`.
///
/// Composited with `BlendMode::Overlay`, whose neutral is mid-grey: a cell at
/// 128 leaves the backdrop exactly as it was and the spread around it darkens
/// or lightens. That is what makes grain a modulation of the art rather than a
/// grey wash laid over it.
///
/// Cells are indexed from the region's own origin and their values hashed from
/// that index, not drawn from a running sequence. Slicing translates the region
/// with the content it covers, so the same pixel of a sheet-spanning background
/// lands on the same cell in every frame — a sequence would restart at each
/// frame's left edge and tile the same grain across the set.
pub(super) fn noise(
    canvas: &mut Pixmap,
    region: Rect,
    field: Grain,
    scale: f32,
    transform: Transform,
    clip: Option<&Mask>,
) {
    // A cell smaller than one device pixel cannot be seen, and generating it
    // costs the same as one that can. At 1× this is exactly the authored grain,
    // so an export is unaffected; a 0.25× preview generates a sixteenth of the
    // cells instead of point-sampling most of them away.
    let grain = field.size.max(1.0).max(1.0 / scale.max(f32::MIN_POSITIVE));
    let (Some(rect), Some(cells)) =
        (to_skia_rect(region), grain_field(region, field.seed, grain, field.opacity))
    else {
        return;
    };

    let paint = Paint {
        shader: Pattern::new(
            cells.as_ref(),
            SpreadMode::Pad,
            // Nearest: a grain cell is a hard square by definition, and
            // smoothing it would turn coarse grain into a blur.
            FilterQuality::Nearest,
            1.0,
            Transform::from_row(grain, 0.0, 0.0, grain, region.x, region.y),
        ),
        blend_mode: BlendMode::Overlay,
        anti_alias: false,
        ..Paint::default()
    };

    canvas.fill_rect(rect, &paint, transform, clip);
}

/// One grey pixel per grain cell, alpha carrying the strength.
fn grain_field(region: Rect, seed: Seed, grain: f32, opacity: f32) -> Option<Pixmap> {
    let across = (region.w / grain).ceil().max(1.0) as u32;
    let down = (region.h / grain).ceil().max(1.0) as u32;
    let mut field = Pixmap::new(across, down)?;
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;

    for (index, pixel) in field.pixels_mut().iter_mut().enumerate() {
        let (x, y) = (index as u32 % across, index as u32 / across);
        let level = (cell_value(seed, x, y) * 255.0) as u8;
        *pixel = to_color(Rgba { r: level, g: level, b: level, a: alpha })
            .premultiply()
            .to_color_u8();
    }

    Some(field)
}

/// A cell's grey level, in `0.0..1.0`.
///
/// The document's PRNG, re-seeded per cell rather than run as a sequence. Its
/// three xorshifts and a multiply are enough avalanche to decorrelate adjacent
/// cells, and reusing it keeps the one generator this crate is allowed to have
/// (constraint #3).
fn cell_value(seed: Seed, x: u32, y: u32) -> f32 {
    let position = u64::from(x) | (u64::from(y) << 32);
    Prng::seeded(seed, GRAIN_SALT ^ position).unit()
}

// ----------------------------------------------------------------- pattern --

/// What one `DrawOp::Pattern` repeats, carried together because the five
/// numbers only mean anything as a set.
#[derive(Clone, Copy)]
pub(super) struct Repeat {
    pub kind: PatternKind,
    pub spacing: f32,
    pub thickness: f32,
    pub color: Rgba,
    pub angle: Degrees,
}

/// Draws a repeating dot, line, grid or crosshatch fill over `region` (§5.4).
pub(super) fn pattern(
    canvas: &mut Pixmap,
    region: Rect,
    repeat: Repeat,
    transform: Transform,
    clip: Option<&Mask>,
) {
    let Some(figure) = figure(region, repeat) else {
        return;
    };

    let paint = Paint {
        shader: Shader::SolidColor(to_color(repeat.color)),
        anti_alias: true,
        ..Paint::default()
    };
    // Clipped to the region rather than generated to fit it: the figure is
    // built over a rotated-and-inflated area so that turning it does not leave
    // bald corners, and the clip is what puts the edge back where it belongs.
    let Some(bounded) = bounded_by(canvas, region, transform, clip) else {
        return;
    };

    canvas.fill_path(&figure, &paint, FillRule::Winding, transform, Some(&bounded));
}

/// The caller's clip narrowed to the region, in device space.
fn bounded_by(
    canvas: &Pixmap,
    region: Rect,
    transform: Transform,
    clip: Option<&Mask>,
) -> Option<Mask> {
    let path = PathBuilder::from_rect(to_skia_rect(region)?);

    match clip {
        Some(clip) => {
            let mut narrowed = clip.clone();
            narrowed.intersect_path(&path, FillRule::Winding, true, transform);
            Some(narrowed)
        }
        None => {
            let mut mask = Mask::new(canvas.width(), canvas.height())?;
            mask.fill_path(&path, FillRule::Winding, true, transform);
            Some(mask)
        }
    }
}

/// The pattern as one path, in the region's own space.
fn figure(region: Rect, repeat: Repeat) -> Option<Path> {
    let Repeat { kind, color: _, angle, .. } = repeat;
    let spacing = repeat.spacing.max(1.0);
    let thickness = repeat.thickness.max(0.0);

    let mut builder = PathBuilder::new();
    // Rotation sweeps content in from outside the region, so the figure is
    // generated over the circle that contains the region however it turns.
    let reach = region.w.hypot(region.h) / 2.0;
    let centre = region.center();
    let covered = Rect::new(centre.x - reach, centre.y - reach, reach * 2.0, reach * 2.0);

    match kind {
        PatternKind::Dots => dots(&mut builder, covered, spacing, thickness, angle.0),
        PatternKind::Lines => lines(&mut builder, covered, spacing, thickness, angle.0),
        PatternKind::Grid => {
            lines(&mut builder, covered, spacing, thickness, angle.0);
            lines(&mut builder, covered, spacing, thickness, angle.0 + 90.0);
        }
        PatternKind::Crosshatch => {
            lines(&mut builder, covered, spacing, thickness, angle.0 + 45.0);
            lines(&mut builder, covered, spacing, thickness, angle.0 - 45.0);
        }
    }

    builder.finish()
}

/// A dot lattice at `degrees`, `spacing` apart, each dot `thickness` across.
///
/// The dial turns the lattice, not the dots: a circle looks the same rotated,
/// but the rows it sits in do not. §8.3 lists `angle` as a control on the
/// pattern, and a control that moves nothing is the same defect as a property
/// the renderer ignores.
fn dots(builder: &mut PathBuilder, covered: Rect, spacing: f32, thickness: f32, degrees: f32) {
    let radius = thickness / 2.0;
    if radius <= 0.0 {
        return;
    }

    let centre = covered.center();
    let turn = Transform::from_rotate_at(degrees, centre.x, centre.y);

    for step_y in 0..steps(covered.h, spacing) {
        for step_x in 0..steps(covered.w, spacing) {
            let mut at = tiny_skia::Point::from_xy(
                covered.x + step_x as f32 * spacing,
                covered.y + step_y as f32 * spacing,
            );
            turn.map_point(&mut at);
            builder.push_circle(at.x, at.y, radius);
        }
    }
}

/// Parallel bars at `degrees`, `spacing` apart, each `thickness` wide.
fn lines(builder: &mut PathBuilder, covered: Rect, spacing: f32, thickness: f32, degrees: f32) {
    if thickness <= 0.0 {
        return;
    }

    let centre = covered.center();
    let turn = Transform::from_rotate_at(degrees, centre.x, centre.y);

    for step in 0..steps(covered.h, spacing) {
        let y = covered.y + step as f32 * spacing;
        let Some(bar) = to_skia_rect(Rect::new(covered.x, y, covered.w, thickness)) else {
            continue;
        };
        let Some(bar) = PathBuilder::from_rect(bar).transform(turn) else {
            continue;
        };
        builder.push_path(&bar);
    }
}

fn steps(extent: f32, spacing: f32) -> u32 {
    (extent / spacing).ceil() as u32 + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, PremultipliedColorU8};

    const REGION: Rect = Rect { x: 0.0, y: 0.0, w: 32.0, h: 32.0 };

    /// The backdrop the tests draw onto: `Overlay`'s neutral, so any change is
    /// the texture's doing.
    const NEUTRAL: u8 = 128;

    fn canvas() -> Pixmap {
        let mut pixmap = Pixmap::new(32, 32).expect("allocates");
        pixmap.fill(Color::from_rgba8(NEUTRAL, NEUTRAL, NEUTRAL, 255));
        pixmap
    }

    fn grained(seed: Seed, grain: f32) -> Pixmap {
        let mut pixmap = canvas();
        noise(&mut pixmap, REGION, Grain { seed, size: grain, opacity: 0.5 }, 1.0, Transform::identity(), None);
        pixmap
    }

    fn speckle() -> Grain {
        Grain { seed: Seed(3), size: 1.0, opacity: 0.5 }
    }

    fn grid(kind: PatternKind, spacing: f32, thickness: f32, angle: f32) -> Repeat {
        Repeat { kind, spacing, thickness, color: Rgba::OPAQUE_BLACK, angle: Degrees(angle) }
    }

    fn colour(pixmap: &Pixmap, x: u32, y: u32) -> PremultipliedColorU8 {
        pixmap.pixel(x, y).expect("in bounds")
    }

    #[test]
    fn the_same_seed_grains_to_the_same_bytes() {
        assert_eq!(grained(Seed(7), 1.0).data(), grained(Seed(7), 1.0).data());
    }

    #[test]
    fn a_different_seed_grains_differently() {
        assert_ne!(grained(Seed(7), 1.0).data(), grained(Seed(8), 1.0).data());
    }

    #[test]
    fn grain_disturbs_the_surface_it_covers() {
        let grained = grained(Seed(3), 1.0);

        let disturbed = (0..32).any(|x| colour(&grained, x, 0).red() != NEUTRAL);

        assert!(disturbed, "grain that changes nothing is not grain");
    }

    /// The reason cells are indexed from the region rather than drawn from a
    /// running sequence: slicing moves a sheet-spanning op into each frame's
    /// own space, and the grain has to travel with it. Here the same 64-wide
    /// background is drawn whole, then as the second frame's slice of itself.
    #[test]
    fn slicing_a_sheet_spanning_background_keeps_its_grain_in_place() {
        let mut sheet = Pixmap::new(64, 32).expect("allocates");
        sheet.fill(Color::from_rgba8(NEUTRAL, NEUTRAL, NEUTRAL, 255));
        let mut frame = Pixmap::new(32, 32).expect("allocates");
        frame.fill(Color::from_rgba8(NEUTRAL, NEUTRAL, NEUTRAL, 255));

        noise(&mut sheet, Rect::new(0.0, 0.0, 64.0, 32.0), speckle(), 1.0, Transform::identity(), None);
        // What `DrawList::frame_view(1)` produces: the same op, translated.
        noise(&mut frame, Rect::new(-32.0, 0.0, 64.0, 32.0), speckle(), 1.0, Transform::identity(), None);

        assert_eq!(
            colour(&sheet, 32, 5),
            colour(&frame, 0, 5),
            "the same point of the same background must grain the same way"
        );
    }

    #[test]
    fn coarser_grain_paints_in_larger_blocks() {
        let coarse = grained(Seed(5), 4.0);

        assert_eq!(colour(&coarse, 0, 0), colour(&coarse, 3, 3), "a cell is one value");
    }

    #[test]
    fn a_pattern_puts_ink_inside_its_region() {
        let mut pixmap = canvas();

        pattern(&mut pixmap, REGION, grid(PatternKind::Grid, 8.0, 2.0, 0.0), Transform::identity(), None);

        let inked = pixmap.pixels().iter().any(|pixel| pixel.red() < NEUTRAL);
        assert!(inked);
    }

    #[test]
    fn a_pattern_stays_inside_its_region() {
        let mut pixmap = canvas();
        let corner = Rect::new(0.0, 0.0, 8.0, 8.0);

        pattern(&mut pixmap, corner, grid(PatternKind::Crosshatch, 3.0, 1.0, 0.0), Transform::identity(), None);

        assert_eq!(colour(&pixmap, 20, 20).red(), NEUTRAL, "a rotated figure must still be clipped");
    }

    #[test]
    fn every_pattern_kind_draws_something() {
        for kind in [PatternKind::Dots, PatternKind::Lines, PatternKind::Grid, PatternKind::Crosshatch] {
            let mut pixmap = canvas();

            pattern(&mut pixmap, REGION, grid(kind, 8.0, 3.0, 30.0), Transform::identity(), None);

            assert!(
                pixmap.pixels().iter().any(|pixel| pixel.red() < NEUTRAL),
                "{kind:?} drew nothing"
            );
        }
    }
}
