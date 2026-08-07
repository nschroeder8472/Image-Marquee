//! What a screenshot looks like, in the terms §9.2 asks a model to theme by.
//!
//! §9.2's `analyze_screenshot` exists so a draft can match the app it is
//! selling instead of guessing at it: the accent a model picks from a
//! description is a coin flip, and the one already in the screenshot is right
//! by construction. Everything here is read off the decoded pixels the renderer
//! already holds — no new decode, no new dependency, no network.
//!
//! Deliberately a pure function over a [`Bitmap`] rather than a method on the
//! cache: it is the same answer for the same pixels, so it is testable without
//! a filesystem and safe to call from either driver.

use marquee_scene::Rgba;

use crate::assets::Bitmap;

/// How many colours a summary names.
///
/// Enough to describe a background, a surface and an accent — which is what
/// §9.2's consumer is choosing between — and few enough that the model is not
/// picking one of thirty near-identical greys.
const SUMMARY_COLOURS: usize = 5;

/// Channel bits kept when colours are bucketed.
///
/// 4 bits per channel is 4096 buckets: fine enough that a brand blue and a
/// link blue land apart, coarse enough that a gradient does not become four
/// thousand distinct "dominant" colours.
const BUCKET_BITS: u8 = 4;

/// Above this, a bucket is a colour the design *chose* rather than one the
/// compressor left behind. A share of the image, not a pixel count, so the
/// threshold means the same thing at every device class.
const MINIMUM_SHARE: f32 = 0.005;

/// Relative luminance above which the image reads as light.
///
/// The midpoint of the same 0–1 luminance §9.3's contrast heuristics are
/// written against, so "is this a dark app" is answered the same way twice.
const LIGHT_THRESHOLD: f32 = 0.5;

/// What one screenshot is, for a caller deciding how to theme around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub width: u32,
    pub height: u32,
    /// Most-used colours first, at most [`SUMMARY_COLOURS`] of them.
    pub dominant: Vec<Rgba>,
    /// Mean relative luminance, 0–1.
    pub luminance: f32,
    /// `luminance < 0.5` — a dark UI wants a light caption over it.
    pub dark: bool,
    /// The most saturated colour with a real share of the image.
    ///
    /// `None` for a screenshot with no saturated colour in it at all, which is
    /// an honest answer rather than a grey returned as an accent.
    pub accent: Option<Rgba>,
}

impl From<&Analysis> for marquee_scene::ColorSample {
    /// What the domain needs to propose a palette, and nothing else.
    ///
    /// The conversion lives on this side because the dependency runs this way:
    /// `marquee-scene` cannot import a renderer, and *which* colour becomes
    /// `bg` is document vocabulary rather than pixel work. Counting the pixels
    /// stays here; naming them is `palette`'s.
    fn from(analysis: &Analysis) -> Self {
        Self {
            dominant: analysis.dominant.clone(),
            accent: analysis.accent,
            dark: analysis.dark,
        }
    }
}

/// Reads a decoded screenshot into the summary §9.2's tool returns.
pub fn analyze(bitmap: &Bitmap) -> Analysis {
    let pixels: Vec<Rgba> = bitmap
        .rgba
        .chunks_exact(4)
        // A pixel that is mostly transparent is not a colour anyone sees. It is
        // also what an app's rounded corners are made of, so counting it would
        // make "the dominant colour" partly the backdrop behind the art.
        .filter(|pixel| pixel[3] >= 128)
        .map(|pixel| Rgba { r: pixel[0], g: pixel[1], b: pixel[2], a: pixel[3] })
        .collect();

    let dominant = dominant_colours(&pixels);
    let luminance = mean_luminance(&pixels);

    Analysis {
        width: bitmap.size.w,
        height: bitmap.size.h,
        accent: accent_of(&dominant),
        dominant,
        luminance,
        dark: luminance < LIGHT_THRESHOLD,
    }
}

/// The buckets holding the most pixels, each reported as its bucket's centre.
///
/// The centre rather than a member pixel, so the answer does not depend on
/// which pixel happened to be visited first — the same rule the rest of this
/// crate follows for anything that reaches an output file (constraint #3).
fn dominant_colours(pixels: &[Rgba]) -> Vec<Rgba> {
    if pixels.is_empty() {
        return Vec::new();
    }

    let shift = 8 - BUCKET_BITS;
    let buckets = 1usize << BUCKET_BITS;
    let mut counts = vec![0u32; buckets * buckets * buckets];
    for pixel in pixels {
        counts[bucket_index(*pixel, shift, buckets)] += 1;
    }

    let floor = (pixels.len() as f32 * MINIMUM_SHARE).ceil() as u32;
    let mut ranked: Vec<(u32, usize)> = counts
        .iter()
        .enumerate()
        .filter(|(_, count)| **count >= floor.max(1))
        .map(|(index, count)| (*count, index))
        .collect();

    // By count, then by index: two buckets holding the same number of pixels
    // must not swap places between runs, or a draft's palette changes without
    // the screenshot changing.
    ranked.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    ranked.truncate(SUMMARY_COLOURS);
    ranked.into_iter().map(|(_, index)| bucket_centre(index, buckets)).collect()
}

fn bucket_index(pixel: Rgba, shift: u8, buckets: usize) -> usize {
    let red = (pixel.r >> shift) as usize;
    let green = (pixel.g >> shift) as usize;
    let blue = (pixel.b >> shift) as usize;
    (red * buckets + green) * buckets + blue
}

/// The middle of a bucket, so a reported colour is representative of the range
/// it stands for rather than of its darkest corner.
fn bucket_centre(index: usize, buckets: usize) -> Rgba {
    let blue = index % buckets;
    let green = (index / buckets) % buckets;
    let red = index / (buckets * buckets);
    let width = 256 / buckets;
    let centre = |channel: usize| (channel * width + width / 2).min(255) as u8;
    Rgba { r: centre(red), g: centre(green), b: centre(blue), a: 255 }
}

/// Rec. 709 relative luminance, the same weights `raster` uses for grey.
fn luminance_of(pixel: Rgba) -> f32 {
    let channel = |value: u8| value as f32 / 255.0;
    0.2126 * channel(pixel.r) + 0.7152 * channel(pixel.g) + 0.0722 * channel(pixel.b)
}

fn mean_luminance(pixels: &[Rgba]) -> f32 {
    if pixels.is_empty() {
        return 0.0;
    }
    // Summed in f64: a 2868 × 1320 screenshot is 3.8 million terms, and an f32
    // accumulator stops moving long before the last row.
    let total: f64 = pixels.iter().map(|pixel| luminance_of(*pixel) as f64).sum();
    (total / pixels.len() as f64) as f32
}

/// Saturation as HSV defines it: how far the colour is from grey.
fn saturation_of(pixel: Rgba) -> f32 {
    let high = pixel.r.max(pixel.g).max(pixel.b) as f32;
    let low = pixel.r.min(pixel.g).min(pixel.b) as f32;
    if high == 0.0 { 0.0 } else { (high - low) / high }
}

/// The accent, chosen from the colours that already earned a place.
///
/// Picking from `dominant` rather than from every pixel is what keeps a single
/// saturated stray — one notification badge, one antialiased edge — from being
/// reported as the app's accent colour.
fn accent_of(dominant: &[Rgba]) -> Option<Rgba> {
    dominant
        .iter()
        .copied()
        .filter(|colour| saturation_of(*colour) > 0.25)
        .max_by(|left, right| {
            saturation_of(*left)
                .partial_cmp(&saturation_of(*right))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

#[cfg(test)]
mod tests {
    use marquee_scene::SizePx;

    use super::*;

    fn bitmap(width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> Bitmap {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let colour = pixel(x, y);
                rgba.extend_from_slice(&[colour.r, colour.g, colour.b, colour.a]);
            }
        }
        Bitmap { size: SizePx { w: width, h: height }, rgba }
    }

    const NAVY: Rgba = Rgba { r: 11, g: 16, b: 32, a: 255 };
    const BLUE: Rgba = Rgba { r: 91, g: 140, b: 255, a: 255 };

    #[test]
    fn a_dark_screenshot_reports_itself_dark() {
        let analysis = analyze(&bitmap(16, 16, |_, _| NAVY));

        assert!(analysis.dark, "luminance {} should read as dark", analysis.luminance);
        assert_eq!((analysis.width, analysis.height), (16, 16));
    }

    #[test]
    fn a_light_screenshot_reports_itself_light() {
        let white = Rgba { r: 250, g: 250, b: 252, a: 255 };

        let analysis = analyze(&bitmap(16, 16, |_, _| white));

        assert!(!analysis.dark, "luminance {} should read as light", analysis.luminance);
    }

    /// §9.2's whole reason for the tool: the accent is the app's, not a guess.
    #[test]
    fn the_accent_is_the_saturated_colour_and_not_the_background() {
        // A navy app with a blue accent on a tenth of its pixels — the shape of
        // every dark app screenshot with a primary button in it.
        let analysis = analyze(&bitmap(20, 20, |_, y| if y < 2 { BLUE } else { NAVY }));

        let accent = analysis.accent.expect("a saturated colour is present");
        assert!(accent.b > accent.r, "the accent is the blue, not the navy: {accent:?}");
        assert!(
            saturation_of(accent) > saturation_of(NAVY),
            "the background is the *dominant* colour and must not win the accent"
        );
    }

    /// An honest `None` beats a grey reported as an accent — a caller told
    /// "the accent is #808080" will theme to it.
    #[test]
    fn a_greyscale_screenshot_has_no_accent_to_report() {
        let analysis = analyze(&bitmap(16, 16, |x, _| {
            let grey = (x * 16) as u8;
            Rgba { r: grey, g: grey, b: grey, a: 255 }
        }));

        assert_eq!(analysis.accent, None);
    }

    #[test]
    fn dominant_colours_are_ordered_by_how_much_of_the_image_they_cover() {
        let analysis = analyze(&bitmap(20, 20, |_, y| if y < 2 { BLUE } else { NAVY }));

        let first = analysis.dominant.first().expect("a colour");
        assert!(first.b < 128, "the navy covers nine tenths of it: {first:?}");
        assert!(analysis.dominant.len() >= 2, "the accent is in the list too");
    }

    /// The same pixels must give the same answer whatever order they arrive in
    /// — a palette that moves between runs is a draft that moves with it.
    #[test]
    fn two_analyses_of_the_same_pixels_agree_exactly() {
        let image = bitmap(24, 24, |x, y| Rgba {
            r: (x * 9) as u8,
            g: (y * 7) as u8,
            b: ((x + y) * 5) as u8,
            a: 255,
        });

        assert_eq!(analyze(&image), analyze(&image));
    }

    /// Transparent pixels are not colours anyone sees, and a screenshot with
    /// rounded corners is made partly of them.
    #[test]
    fn fully_transparent_pixels_do_not_count_toward_the_palette() {
        let clear = Rgba { r: 255, g: 0, b: 0, a: 0 };

        let analysis = analyze(&bitmap(16, 16, |x, _| if x == 0 { clear } else { NAVY }));

        assert!(
            analysis.dominant.iter().all(|colour| colour.r < 128),
            "a transparent red column became a dominant colour: {:?}",
            analysis.dominant
        );
    }

    #[test]
    fn an_image_with_nothing_visible_in_it_reports_nothing_rather_than_panicking() {
        let clear = Rgba { r: 0, g: 0, b: 0, a: 0 };

        let analysis = analyze(&bitmap(8, 8, |_, _| clear));

        assert!(analysis.dominant.is_empty());
        assert_eq!(analysis.accent, None);
        assert_eq!(analysis.luminance, 0.0);
    }
}
