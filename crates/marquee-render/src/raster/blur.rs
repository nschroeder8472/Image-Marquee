//! Gaussian blur, written out rather than taken from a library.
//!
//! `tiny-skia` has no blur, and every shadow in §5.3 plus `Overlay::Blur` needs
//! one. The algorithm is the three-box-blur approximation the SVG filter spec
//! defines for `feGaussianBlur`, chosen because it is *specified* — a published
//! sequence of integer box passes, not an implementation detail that can drift.
//! A library whose kernel changed on a minor release would silently invalidate
//! every golden image (constraint #3), the same argument that keeps the PRNG
//! in-crate.
//!
//! Box passes run on premultiplied bytes, which is what a `Pixmap` already
//! holds, and is the representation in which averaging is correct.

use tiny_skia::{Color, FilterQuality, IntRect, Pixmap, PixmapPaint, Transform};

/// How far a blur of a given sigma can move ink. Matches `layout::ir`, whose
/// slicing keeps an op alive over exactly this distance.
pub(super) const REACH: f32 = 3.0;

/// SVG's `feGaussianBlur` box-size constant: `3 × √(2π) / 4`.
const BOX_SIZE_FACTOR: f32 = 1.879_971_2;

/// Blurs `region` of `pixmap` in place.
///
/// The region is the caller's promise about where ink can be: everything
/// outside it is transparent and stays transparent, so restricting the passes
/// to a band around the content changes nothing about the result and keeps the
/// cost proportional to the shadow rather than to the frame.
pub(super) fn gaussian(pixmap: &mut Pixmap, sigma: f32, region: IntRect) {
    if sigma <= 0.0 {
        return;
    }

    if let Some(factor) = downsample_factor(sigma)
        && reduced(pixmap, sigma, factor)
    {
        return;
    }

    let columns = span(region.left(), region.right(), pixmap.width());
    let rows = span(region.top(), region.bottom(), pixmap.height());
    // One buffer for every line of every pass: the window has to read the
    // original values while it overwrites them, and allocating that per line
    // would be thousands of allocations for one shadow.
    let mut scratch = Vec::with_capacity(columns.1.max(rows.1));

    let size = box_size(sigma);
    if size < 2 {
        // Below two pixels the box approximation degenerates to the identity —
        // it cannot represent a sub-pixel spread — so a small blur would simply
        // not happen. That is invisible at 1×, but a preview scales sigma down
        // by four, which would drop a shadow the export shows. Skia takes the
        // same way out: use the Gaussian itself where the approximation to it
        // has stopped working. The kernel is two or three taps wide here, so it
        // costs nothing.
        let kernel = gaussian_kernel(sigma);
        horizontal_kernel(pixmap, columns, rows, &kernel, &mut scratch);
        vertical_kernel(pixmap, columns, rows, &kernel, &mut scratch);
        return;
    }

    for (left, right) in passes(size) {
        horizontal(pixmap, columns, rows, left, right, &mut scratch);
        vertical(pixmap, columns, rows, left, right, &mut scratch);
    }
}

/// The widest blur computed at full resolution.
///
/// Above this the passes cost the whole group for a result whose detail is,
/// by definition, larger than the pixels carrying it.
const DIRECT_SIGMA_LIMIT: f32 = 16.0;

/// What sigma the reduced copy is blurred at. Small enough to be cheap, wide
/// enough that the box approximation is still a good Gaussian.
const REDUCED_SIGMA: f32 = 8.0;

/// The power-of-two reduction a sigma this wide deserves, or `None` when it is
/// narrow enough to blur directly.
///
/// A power of two so the sampling grid stays aligned to the source pixels,
/// which keeps the reduction reproducible rather than dependent on rounding at
/// an arbitrary ratio.
fn downsample_factor(sigma: f32) -> Option<u32> {
    if sigma <= DIRECT_SIGMA_LIMIT {
        return None;
    }
    let steps = (sigma / REDUCED_SIGMA).log2().floor().max(1.0);
    Some(1u32 << (steps as u32).min(6))
}

/// Blurs a reduced copy and scales it back.
///
/// The trick every 2D engine uses for wide blurs, and it is exact where it
/// matters: a §5.4 mesh background at sigma 344 has no detail finer than a
/// hundred pixels, so computing it on a thirty-second-scale copy discards
/// nothing that survives the blur. It is the difference between a cost
/// proportional to the group and one proportional to the group divided by a
/// thousand.
///
/// `false` when the reduction could not be allocated, leaving the caller to
/// blur directly.
fn reduced(pixmap: &mut Pixmap, sigma: f32, factor: u32) -> bool {
    let small = |extent: u32| extent.div_ceil(factor).max(1);
    let Some(mut copy) = Pixmap::new(small(pixmap.width()), small(pixmap.height())) else {
        return false;
    };

    let shrink = 1.0 / factor as f32;
    copy.draw_pixmap(
        0,
        0,
        pixmap.as_ref(),
        &PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() },
        Transform::from_scale(shrink, shrink),
        None,
    );

    let Some(whole) = IntRect::from_xywh(0, 0, copy.width(), copy.height()) else {
        return false;
    };
    gaussian(&mut copy, sigma * shrink, whole);

    pixmap.fill(Color::TRANSPARENT);
    pixmap.draw_pixmap(
        0,
        0,
        copy.as_ref(),
        &PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() },
        Transform::from_scale(factor as f32, factor as f32),
        None,
    );
    true
}

/// The box width the SVG spec derives from a standard deviation.
fn box_size(sigma: f32) -> u32 {
    if sigma <= 0.0 {
        return 0;
    }
    (sigma * BOX_SIZE_FACTOR + 0.5) as u32
}

/// A normalized Gaussian, as fixed-point weights summing to `WEIGHT_ONE`.
///
/// Integer weights rather than floats so the convolution is exact arithmetic on
/// every platform, the same reason the box passes work in integers.
fn gaussian_kernel(sigma: f32) -> Vec<u32> {
    let radius = (sigma * REACH).ceil().max(1.0) as usize;
    let raw: Vec<f32> = (0..=radius * 2)
        .map(|index| {
            let offset = index as f32 - radius as f32;
            (-(offset * offset) / (2.0 * sigma * sigma)).exp()
        })
        .collect();

    let total: f32 = raw.iter().sum();
    let mut weights: Vec<u32> =
        raw.iter().map(|value| (value / total * WEIGHT_ONE as f32 + 0.5) as u32).collect();

    // Rounding leaves the sum a little off one; the centre tap absorbs it, so
    // a uniform field stays exactly uniform.
    let rounded: u32 = weights.iter().sum();
    weights[radius] = weights[radius] + WEIGHT_ONE - rounded.min(WEIGHT_ONE);
    weights
}

/// The fixed-point scale kernel weights are expressed in.
const WEIGHT_ONE: u32 = 1 << 12;

/// The three passes, as the number of pixels each window reaches left and
/// right of the pixel it writes.
///
/// An odd box centres on the pixel three times. An even one cannot, so the spec
/// offsets the first two passes in opposite directions and widens the third by
/// one — which is what makes the result symmetric.
fn passes(size: u32) -> [(u32, u32); 3] {
    let half = size / 2;
    if size % 2 == 1 {
        [(half, half); 3]
    } else {
        [(half, half.saturating_sub(1)), (half.saturating_sub(1), half), (half, half)]
    }
}

/// A half-open index range into one axis of the pixmap.
type Span = (usize, usize);

fn horizontal(
    pixmap: &mut Pixmap,
    columns: Span,
    rows: Span,
    left: u32,
    right: u32,
    scratch: &mut Vec<[u32; 4]>,
) {
    let stride = pixmap.width() as usize * 4;

    for row in rows.0..rows.1 {
        let at = row * stride;
        let line = &mut pixmap.data_mut()[at..at + stride];
        blur_line(line, 4, columns, left as usize, right as usize, scratch);
    }
}

fn vertical(
    pixmap: &mut Pixmap,
    columns: Span,
    rows: Span,
    left: u32,
    right: u32,
    scratch: &mut Vec<[u32; 4]>,
) {
    let stride = pixmap.width() as usize * 4;

    for column in columns.0..columns.1 {
        let at = column * 4;
        let line = &mut pixmap.data_mut()[at..];
        blur_line(line, stride, rows, left as usize, right as usize, scratch);
    }
}

fn horizontal_kernel(
    pixmap: &mut Pixmap,
    columns: Span,
    rows: Span,
    kernel: &[u32],
    scratch: &mut Vec<[u32; 4]>,
) {
    let stride = pixmap.width() as usize * 4;

    for row in rows.0..rows.1 {
        let at = row * stride;
        let line = &mut pixmap.data_mut()[at..at + stride];
        convolve_line(line, 4, columns, kernel, scratch);
    }
}

fn vertical_kernel(
    pixmap: &mut Pixmap,
    columns: Span,
    rows: Span,
    kernel: &[u32],
    scratch: &mut Vec<[u32; 4]>,
) {
    let stride = pixmap.width() as usize * 4;

    for column in columns.0..columns.1 {
        let at = column * 4;
        let line = &mut pixmap.data_mut()[at..];
        convolve_line(line, stride, rows, kernel, scratch);
    }
}

/// One direct convolution pass, for the sub-pixel sigmas the box passes cannot
/// express. Padded at both ends like the box window, and for the same reason.
fn convolve_line(
    line: &mut [u8],
    stride: usize,
    (from, to): Span,
    kernel: &[u32],
    source: &mut Vec<[u32; 4]>,
) {
    let length = to.saturating_sub(from);
    let radius = kernel.len() / 2;
    if length == 0 || kernel.len() < 2 {
        return;
    }

    source.clear();
    source.resize(radius, [0; 4]);
    source.extend((from..to).map(|index| {
        let at = index * stride;
        [
            u32::from(line[at]),
            u32::from(line[at + 1]),
            u32::from(line[at + 2]),
            u32::from(line[at + 3]),
        ]
    }));
    source.resize(radius + length + radius, [0; 4]);

    for index in 0..length {
        let mut sum = [0u32; 4];
        for (weight, pixel) in kernel.iter().zip(&source[index..index + kernel.len()]) {
            for (total, value) in sum.iter_mut().zip(pixel) {
                *total += weight * value;
            }
        }

        let at = (from + index) * stride;
        for (channel, total) in sum.iter().enumerate() {
            line[at + channel] = ((total + WEIGHT_ONE / 2) / WEIGHT_ONE).min(255) as u8;
        }
    }
}

/// Clamps a region edge pair to the pixmap, as a half-open index range.
fn span(from: i32, to: i32, limit: u32) -> Span {
    let low = from.clamp(0, limit as i32) as usize;
    let high = to.clamp(0, limit as i32) as usize;
    (low.min(high), high)
}

/// One box pass over a strided line of RGBA bytes.
///
/// A sliding window: each step adds the pixel entering the box and subtracts
/// the one leaving it, so the cost is independent of the radius. Everything
/// outside the span reads as transparent, which is what it is.
fn blur_line(
    line: &mut [u8],
    stride: usize,
    (from, to): Span,
    left: usize,
    right: usize,
    source: &mut Vec<[u32; 4]>,
) {
    let length = to.saturating_sub(from);
    let window = left + right + 1;
    if length == 0 || window < 2 {
        return;
    }

    // The window is padded with transparent pixels at both ends rather than
    // bounds-checked at every step. Twenty-three million window slides per
    // full-frame shadow is not the place for a branch per channel.
    source.clear();
    source.resize(left, [0; 4]);
    source.extend((from..to).map(|index| {
        let at = index * stride;
        [
            u32::from(line[at]),
            u32::from(line[at + 1]),
            u32::from(line[at + 2]),
            u32::from(line[at + 3]),
        ]
    }));
    source.resize(left + length + right + 1, [0; 4]);

    let mut sum = [0u32; 4];
    for pixel in &source[..window] {
        for (total, value) in sum.iter_mut().zip(pixel) {
            *total += value;
        }
    }

    let divisor = window as u32;
    for index in 0..length {
        let at = (from + index) * stride;
        for (channel, total) in sum.iter().enumerate() {
            // Round rather than truncate: three truncating passes visibly drag
            // a shadow towards transparent.
            line[at + channel] = ((total + divisor / 2) / divisor) as u8;
        }

        let (leaving, entering) = (source[index], source[index + window]);
        for ((total, out), into) in sum.iter_mut().zip(leaving).zip(entering) {
            *total = *total - out + into;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, PremultipliedColorU8};

    fn full(pixmap: &Pixmap) -> IntRect {
        IntRect::from_xywh(0, 0, pixmap.width(), pixmap.height()).expect("non-empty")
    }

    fn dot(size: u32) -> Pixmap {
        let mut pixmap = Pixmap::new(size, size).expect("allocates");
        let centre = size / 2;
        pixmap.pixels_mut()[(centre * size + centre) as usize] =
            Color::from_rgba8(0, 0, 0, 255).premultiply().to_color_u8();
        pixmap
    }

    fn alpha(pixmap: &Pixmap, x: u32, y: u32) -> u8 {
        pixmap.pixel(x, y).map_or(0, PremultipliedColorU8::alpha)
    }

    #[test]
    fn a_zero_sigma_leaves_the_image_untouched() {
        let mut pixmap = dot(9);
        let before = pixmap.data().to_vec();

        let region = full(&pixmap);

        gaussian(&mut pixmap, 0.0, region);

        assert_eq!(pixmap.data(), before.as_slice());
    }

    #[test]
    fn a_blurred_dot_spreads_into_its_neighbours() {
        let mut pixmap = dot(21);

        let region = full(&pixmap);

        gaussian(&mut pixmap, 3.0, region);

        assert!(alpha(&pixmap, 10, 10) < 255, "the centre gives up coverage");
        assert!(alpha(&pixmap, 12, 10) > 0, "and its neighbours gain it");
    }

    #[test]
    fn a_blur_is_symmetric_about_the_point_it_spreads() {
        let mut pixmap = dot(21);

        let region = full(&pixmap);

        gaussian(&mut pixmap, 4.0, region);

        assert_eq!(alpha(&pixmap, 7, 10), alpha(&pixmap, 13, 10), "left and right must match");
        assert_eq!(alpha(&pixmap, 10, 7), alpha(&pixmap, 10, 13), "top and bottom must match");
    }

    #[test]
    fn blurring_a_uniform_field_leaves_its_interior_unchanged() {
        let mut pixmap = Pixmap::new(41, 41).expect("allocates");
        pixmap.fill(Color::from_rgba8(0, 0, 0, 255));

        let region = full(&pixmap);

        gaussian(&mut pixmap, 2.0, region);

        assert_eq!(alpha(&pixmap, 20, 20), 255, "an average of equals is that value");
    }

    #[test]
    fn the_same_input_blurs_to_the_same_bytes_every_time() {
        let (mut once, mut again) = (dot(31), dot(31));

        let region = full(&once);

        gaussian(&mut once, 5.5, region);
        gaussian(&mut again, 5.5, region);

        assert_eq!(once.data(), again.data(), "constraint #3 is decided here");
    }

    #[test]
    fn a_sigma_too_small_for_the_box_passes_still_softens_an_edge() {
        let mut pixmap = Pixmap::new(9, 9).expect("allocates");
        pixmap.pixels_mut()[4 * 9 + 4] = Color::from_rgba8(0, 0, 0, 255).premultiply().to_color_u8();
        let region = full(&pixmap);

        // Three box passes of width one are the identity; a 0.25× preview
        // scales every shadow into this range.
        gaussian(&mut pixmap, 0.7, region);

        assert!(alpha(&pixmap, 4, 4) < 255, "the centre must give up coverage");
        assert!(alpha(&pixmap, 5, 4) > 0, "and its neighbour must gain some");
    }

    #[test]
    fn a_wide_blur_is_computed_on_a_reduced_copy_and_still_spreads() {
        let mut pixmap = Pixmap::new(256, 256).expect("allocates");
        pixmap.fill(Color::TRANSPARENT);
        for y in 120..136 {
            for x in 120..136 {
                pixmap.pixels_mut()[y * 256 + x] =
                    Color::from_rgba8(0, 0, 0, 255).premultiply().to_color_u8();
            }
        }
        let region = full(&pixmap);

        gaussian(&mut pixmap, 40.0, region);

        assert!(downsample_factor(40.0).is_some(), "this sigma takes the reduced path");
        assert!(alpha(&pixmap, 128, 128) < 255, "the block gives up coverage");
        assert!(alpha(&pixmap, 128, 190) > 0, "and spreads far past its own edge");
    }

    #[test]
    fn a_wide_blur_of_a_uniform_field_leaves_its_interior_alone() {
        let mut pixmap = Pixmap::new(256, 256).expect("allocates");
        pixmap.fill(Color::from_rgba8(0, 0, 0, 255));
        let region = full(&pixmap);

        gaussian(&mut pixmap, 40.0, region);

        assert_eq!(alpha(&pixmap, 128, 128), 255, "reduction must not dim what it resamples");
    }

    #[test]
    fn a_narrow_blur_is_never_reduced() {
        assert_eq!(downsample_factor(16.0), None, "the direct path keeps ordinary shadows exact");
    }

    #[test]
    fn restricting_the_region_matches_blurring_the_whole_pixmap() {
        let (mut whole, mut banded) = (dot(31), dot(31));
        let band = IntRect::from_xywh(5, 5, 21, 21).expect("non-empty");

        let everything = full(&whole);

        gaussian(&mut whole, 2.0, everything);
        gaussian(&mut banded, 2.0, band);

        assert_eq!(whole.data(), banded.data(), "a band around the ink is the whole story");
    }
}
