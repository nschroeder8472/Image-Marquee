//! IR paint as a `tiny-skia` shader.
//!
//! Everything here is a translation. Gradient geometry, image placement and the
//! §5.4 sliders were all decided in `layout/`; a decision taken in this module
//! would be a second layout engine, and the two would disagree.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use marquee_scene::{Diagnostic, Rgba};
use tiny_skia::{
    Color, FilterQuality, GradientStop, LinearGradient, Pattern, Pixmap, RadialGradient, Shader,
    SpreadMode, SweepGradient, Transform,
};

use crate::assets::{AssetCache, AssetId, Bitmap};
use crate::layout::ir::{Affine, ColorStop, ImageAdjust, Paint};
use crate::ports::AssetSource;

/// A full turn. `SweepGradient` takes its sweep as a degree range, and §7's
/// conic background is always a whole one — `from` rotates the ramp, it does
/// not shorten it.
const FULL_TURN: f32 = 360.0;

/// Rec. 709 luminance, the weights the saturation slider desaturates towards.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// The `tiny-skia` shader for one IR paint.
///
/// Borrows from `images` rather than returning an owned shader, because an
/// image shader is a view onto a pixmap that has to outlive the fill.
pub(super) fn shader<'a, S: AssetSource>(
    paint: &Paint,
    images: &'a mut Images,
    assets: &AssetCache<S>,
    report: &mut Vec<Diagnostic>,
) -> Option<Shader<'a>> {
    match paint {
        Paint::Solid(color) => Some(Shader::SolidColor(to_color(*color))),
        Paint::LinearGradient { stops, from, to } => LinearGradient::new(
            point(from.x, from.y),
            point(to.x, to.y),
            ramp(stops),
            SpreadMode::Pad,
            Transform::identity(),
        ),
        Paint::RadialGradient { stops, center, r } => RadialGradient::new(
            point(center.x, center.y),
            0.0,
            point(center.x, center.y),
            *r,
            ramp(stops),
            SpreadMode::Pad,
            Transform::identity(),
        ),
        Paint::ConicGradient { stops, center, from } => SweepGradient::new(
            point(center.x, center.y),
            0.0,
            FULL_TURN,
            ramp(stops),
            SpreadMode::Pad,
            Transform::from_rotate_at(from.0, center.x, center.y),
        ),
        Paint::Image { asset, transform, adjust } => {
            let pixmap = images.get(*asset, *adjust, assets, report)?;
            Some(Pattern::new(
                pixmap.as_ref(),
                SpreadMode::Pad,
                // Bilinear, not nearest: a screenshot is always scaled to its
                // slot, and nearest would alias the text inside it.
                FilterQuality::Bilinear,
                1.0,
                to_transform(*transform),
            ))
        }
    }
}

pub(super) fn to_color(color: Rgba) -> Color {
    Color::from_rgba8(color.r, color.g, color.b, color.a)
}

pub(super) fn to_transform(affine: Affine) -> Transform {
    Transform::from_row(affine.a, affine.b, affine.c, affine.d, affine.e, affine.f)
}

fn point(x: f32, y: f32) -> tiny_skia::Point {
    tiny_skia::Point::from_xy(x, y)
}

fn ramp(stops: &[ColorStop]) -> Vec<GradientStop> {
    stops.iter().map(|stop| GradientStop::new(stop.at, to_color(stop.color))).collect()
}

// ------------------------------------------------------------------ images --

/// Decoded assets as premultiplied pixmaps, with the §5.4 sliders already
/// applied, for the life of one raster pass.
///
/// Separate from `AssetCache`, which memoizes the *decode*. This memoizes the
/// conversion after it — premultiplying a 3.8 Mpx background is not something
/// to repeat per op when a frame draws the same image behind several layers.
#[derive(Default)]
pub(super) struct Images {
    /// Keyed by the adjustment too: the same asset at two brightnesses is two
    /// different sets of pixels.
    ///
    /// A failure is remembered as `None` rather than left out. An asset that
    /// cannot be decoded fails the same way for every op that names it, and
    /// retrying would report the identical diagnostic once per op.
    ready: BTreeMap<(AssetId, u32, u32), Option<Pixmap>>,
}

impl Images {
    fn get<S: AssetSource>(
        &mut self,
        asset: AssetId,
        adjust: ImageAdjust,
        assets: &AssetCache<S>,
        report: &mut Vec<Diagnostic>,
    ) -> Option<&Pixmap> {
        let key = (asset, adjust.brightness.to_bits(), adjust.saturation.to_bits());
        if let Entry::Vacant(slot) = self.ready.entry(key) {
            let outcome = assets.pixels(asset);
            report.extend(outcome.diagnostics);
            slot.insert(outcome.output.as_deref().and_then(|bitmap| to_pixmap(bitmap, adjust)));
        }
        self.ready.get(&key)?.as_ref()
    }
}

/// Straight sRGB bytes to a premultiplied pixmap, adjusting as it goes.
///
/// One pass over the pixels rather than adjust-then-premultiply, because these
/// are megabytes and the second pass would be pure traffic.
pub(super) fn to_pixmap(bitmap: &Bitmap, adjust: ImageAdjust) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(bitmap.size.w, bitmap.size.h)?;

    for (source, target) in bitmap.rgba.chunks_exact(4).zip(pixmap.pixels_mut()) {
        let [r, g, b] = adjusted([source[0], source[1], source[2]], adjust);
        *target = Color::from_rgba8(r, g, b, source[3]).premultiply().to_color_u8();
    }

    Some(pixmap)
}

/// The §5.4 brightness and saturation sliders, both neutral at 1.0.
///
/// Applied to the encoded values rather than to linear light. That is what the
/// editor's preview of the same two sliders will do — they are a look, not a
/// photometric operation — and matching it matters more than being physical.
fn adjusted(channels: [u8; 3], adjust: ImageAdjust) -> [u8; 3] {
    if adjust == ImageAdjust::default() {
        return channels;
    }

    let values = channels.map(|channel| f32::from(channel) / 255.0);
    let luma: f32 = values.iter().zip(LUMA).map(|(value, weight)| value * weight).sum();

    values.map(|value| {
        let saturated = luma + (value - luma) * adjust.saturation;
        ((saturated * adjust.brightness).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use marquee_scene::SizePx;

    fn grey(level: u8) -> [u8; 3] {
        [level, level, level]
    }

    #[test]
    fn neutral_adjustment_leaves_a_pixel_exactly_as_authored() {
        let pixel = [37, 200, 91];

        assert_eq!(adjusted(pixel, ImageAdjust::default()), pixel);
    }

    #[test]
    fn brightness_scales_towards_white() {
        let adjust = ImageAdjust { brightness: 2.0, ..ImageAdjust::default() };

        assert_eq!(adjusted(grey(100), adjust), grey(200));
    }

    #[test]
    fn brightness_clamps_rather_than_wrapping() {
        let adjust = ImageAdjust { brightness: 4.0, ..ImageAdjust::default() };

        assert_eq!(adjusted(grey(200), adjust), grey(255));
    }

    #[test]
    fn zero_saturation_collapses_a_colour_to_its_luminance() {
        let adjust = ImageAdjust { saturation: 0.0, ..ImageAdjust::default() };

        let [r, g, b] = adjusted([255, 0, 0], adjust);

        assert_eq!((r, g, b), (54, 54, 54), "Rec. 709 luminance of pure red");
    }

    #[test]
    fn saturation_leaves_a_neutral_pixel_neutral() {
        let adjust = ImageAdjust { saturation: 3.0, ..ImageAdjust::default() };

        assert_eq!(adjusted(grey(128), adjust), grey(128));
    }

    #[test]
    fn a_bitmap_becomes_a_premultiplied_pixmap_of_the_same_size() {
        let bitmap = Bitmap { size: SizePx { w: 2, h: 1 }, rgba: vec![255, 0, 0, 128, 0, 0, 255, 255] };

        let pixmap = to_pixmap(&bitmap, ImageAdjust::default()).expect("2×1 allocates");

        assert_eq!((pixmap.width(), pixmap.height()), (2, 1));
        assert_eq!(pixmap.pixel(0, 0).expect("in bounds").alpha(), 128);
    }
}
