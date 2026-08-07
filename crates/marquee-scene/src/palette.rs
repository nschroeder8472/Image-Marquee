//! Turning a screenshot's colours into palette entries (§12, Phase 7).
//!
//! The counting happens in `marquee-render::analyze`, over decoded pixels.
//! *Which* counted colour becomes `bg` and which becomes `text` is document
//! vocabulary rather than pixel work, so it lives here — and [`ColorSample`] is
//! defined on this side because the domain cannot import the renderer.
//!
//! Everything here is a pure function of the sample: the same screenshot
//! proposes the same palette on every platform (constraint #3). Ties are broken
//! by position in `dominant`, never by whichever comparison happened to run
//! first.

use serde::Serialize;

use crate::values::Rgba;

/// The contrast a proposed `text` must reach against the proposed `bg`.
///
/// WCAG AA for body text. Captions are large enough to qualify for the 3.0 bar
/// instead, but a palette is proposed once and then used for every string in
/// the document — including whatever a translator makes of it — so the stricter
/// number is the one worth holding.
pub const MIN_CONTRAST: f32 = 4.5;

/// The contrast an accent must reach against `bg` to be worth proposing.
///
/// Lower than [`MIN_CONTRAST`] because an accent carries no text: it has to be
/// *visible* against the background, not readable on it.
pub const MIN_ACCENT_CONTRAST: f32 = 3.0;

/// How much `text` is mixed into `bg` to make `muted`.
const MUTED_BLEND: f32 = 0.55;

/// What a screenshot's colours are, in terms the domain can read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColorSample {
    /// Most-used first. Empty for an image with no opaque pixels at all.
    pub dominant: Vec<Rgba>,
    /// `None` where nothing in the image was saturated enough to be an accent —
    /// an honest answer rather than a grey returned as one.
    pub accent: Option<Rgba>,
    /// Whether the image reads as dark overall.
    pub dark: bool,
}

/// Where a slot's colour came from, so a UI can say why it proposed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SlotSource {
    /// Taken from `ColorSample::dominant`.
    Dominant,
    /// Taken from `ColorSample::accent`.
    Accent,
    /// Derived rather than sampled — nothing in the image satisfied the rule.
    Contrast,
}

/// One proposed palette entry.
///
/// The source travels *on* the slot rather than in a parallel list beside it:
/// a fourth element of a `[SlotSource; 4]` is only the muted slot's source by
/// convention, and a convention is what the two halves disagree about later.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Slot {
    pub color: Rgba,
    pub source: SlotSource,
}

/// The four entries §7's own example names.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    pub bg: Slot,
    pub text: Slot,
    pub accent: Slot,
    pub muted: Slot,
}

/// Proposes a palette for a screenshot.
///
/// Total: every sample produces four colours, including the degenerate one
/// where the image had no opaque pixels. A caller that could be handed nothing
/// still has a legible pair to show, and the user edits from there.
pub fn suggest(sample: &ColorSample) -> Suggestion {
    let bg = background_of(sample);
    let text = text_over(bg.color, sample);
    let accent = accent_over(bg.color, sample, text.color);
    let muted = Slot {
        color: blend(text.color, bg.color, MUTED_BLEND),
        source: SlotSource::Contrast,
    };

    Suggestion { bg, text, accent, muted }
}

/// The WCAG contrast ratio between two colours, 1.0 to 21.0.
pub fn contrast_ratio(a: Rgba, b: Rgba) -> f32 {
    let (first, second) = (relative_luminance(a), relative_luminance(b));
    let (lighter, darker) = if first >= second { (first, second) } else { (second, first) };

    (lighter + 0.05) / (darker + 0.05)
}

/// The most-used colour, or a legible stand-in when there is none.
fn background_of(sample: &ColorSample) -> Slot {
    match sample.dominant.first() {
        Some(&color) => Slot { color, source: SlotSource::Dominant },
        None => {
            let color = if sample.dark { BLACK } else { WHITE };
            Slot { color, source: SlotSource::Contrast }
        }
    }
}

/// The dominant colour with the most contrast against `bg`, if any clears the
/// rule; otherwise black or white, whichever is more legible on it.
fn text_over(bg: Rgba, sample: &ColorSample) -> Slot {
    let best = sample
        .dominant
        .iter()
        .copied()
        .filter(|&color| contrast_ratio(color, bg) >= MIN_CONTRAST)
        // `>` rather than `>=`, so an exact tie keeps the earlier — and
        // therefore more-used — colour. A `max_by` would leave that to the
        // comparator's tie-breaking, which is not something to rely on.
        .fold(None, |best: Option<Rgba>, color| match best {
            Some(held) if contrast_ratio(held, bg) >= contrast_ratio(color, bg) => Some(held),
            _ => Some(color),
        });

    match best {
        Some(color) => Slot { color, source: SlotSource::Dominant },
        None => Slot { color: legible_over(bg), source: SlotSource::Contrast },
    }
}

/// The image's accent, where it has one that can be seen against `bg`.
///
/// Falls back to the text colour rather than inventing a hue: a screenshot with
/// no saturated colour in it has no accent, and a fabricated one would be the
/// single value in the palette that is about nothing in the app.
fn accent_over(bg: Rgba, sample: &ColorSample, text: Rgba) -> Slot {
    match sample.accent {
        Some(color) if contrast_ratio(color, bg) >= MIN_ACCENT_CONTRAST => {
            Slot { color, source: SlotSource::Accent }
        }
        _ => Slot { color: text, source: SlotSource::Contrast },
    }
}

/// Black or white, whichever contrasts more with `over`.
///
/// Pure rather than softened: this is the fallback, and a fallback's job is
/// legibility. A near-black chosen for taste would lose contrast in exactly the
/// case that reached here, which is the case where nothing else was legible.
fn legible_over(over: Rgba) -> Rgba {
    if contrast_ratio(WHITE, over) >= contrast_ratio(BLACK, over) { WHITE } else { BLACK }
}

/// `from` mixed into `to` by `t`, in the 8-bit sRGB the document stores.
///
/// Not linearized: a palette entry is a value a designer reads back as a hex
/// code and nudges, so the midpoint should be the one the colour picker shows.
fn blend(from: Rgba, to: Rgba, t: f32) -> Rgba {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8;

    Rgba { r: mix(from.r, to.r), g: mix(from.g, to.g), b: mix(from.b, to.b), a: 255 }
}

/// WCAG relative luminance: sRGB channels linearized, then weighted.
///
/// **Deliberately not `marquee-render::analyze`'s `luminance_of`**, which
/// applies the same weights to the *gamma-encoded* values. That one is a cheap
/// perceptual sort for "does this image read as dark"; this one is the
/// specified input to a contrast ratio, and the two disagree by up to a factor
/// of three in the midtones. Unifying them would silently break whichever
/// caller lost its definition.
fn relative_luminance(color: Rgba) -> f32 {
    let channel = |value: u8| {
        let value = value as f32 / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };

    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

const WHITE: Rgba = Rgba { r: 255, g: 255, b: 255, a: 255 };
const BLACK: Rgba = Rgba { r: 0, g: 0, b: 0, a: 255 };

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(hex: &str) -> Rgba {
        Rgba::parse_hex(hex).expect("fixture should be a valid hex colour")
    }

    /// A dark app: near-black background, white and grey UI, a blue accent.
    fn dark_app() -> ColorSample {
        ColorSample {
            dominant: vec![rgb("#0B1020"), rgb("#FFFFFF"), rgb("#9AA6C4"), rgb("#5B8CFF")],
            accent: Some(rgb("#5B8CFF")),
            dark: true,
        }
    }

    #[test]
    fn the_most_used_colour_becomes_the_background() {
        let sample = dark_app();

        let suggestion = suggest(&sample);

        assert_eq!(suggestion.bg, Slot { color: rgb("#0B1020"), source: SlotSource::Dominant });
    }

    #[test]
    fn text_is_the_dominant_colour_with_the_most_contrast_against_the_background() {
        let sample = dark_app();

        let suggestion = suggest(&sample);

        assert_eq!(suggestion.text, Slot { color: rgb("#FFFFFF"), source: SlotSource::Dominant });
    }

    #[test]
    fn the_accent_is_taken_from_the_image_when_it_can_be_seen() {
        let sample = dark_app();

        let suggestion = suggest(&sample);

        assert_eq!(suggestion.accent, Slot { color: rgb("#5B8CFF"), source: SlotSource::Accent });
    }

    #[test]
    fn muted_sits_between_the_background_and_the_text() {
        let sample = dark_app();

        let suggestion = suggest(&sample);

        let to_bg = contrast_ratio(suggestion.muted.color, suggestion.bg.color);
        let to_text = contrast_ratio(suggestion.muted.color, suggestion.text.color);
        assert!(to_bg > 1.0 && to_text > 1.0, "muted must differ from both, got {to_bg} and {to_text}");
        assert!(
            to_bg < contrast_ratio(suggestion.text.color, suggestion.bg.color),
            "muted must be closer to the background than the text is"
        );
    }

    #[test]
    fn text_is_derived_when_no_dominant_colour_is_legible_on_the_background() {
        // Four near-identical greys: nothing in the image can carry a caption.
        let sample = ColorSample {
            dominant: vec![rgb("#808080"), rgb("#858585"), rgb("#7A7A7A")],
            accent: None,
            dark: false,
        };

        let suggestion = suggest(&sample);

        assert_eq!(suggestion.text.source, SlotSource::Contrast);
    }

    #[test]
    fn a_derived_text_colour_clears_the_contrast_rule() {
        let sample = ColorSample {
            dominant: vec![rgb("#808080"), rgb("#858585")],
            accent: None,
            dark: false,
        };

        let suggestion = suggest(&sample);

        let ratio = contrast_ratio(suggestion.text.color, suggestion.bg.color);
        assert!(ratio >= MIN_CONTRAST, "derived text must be legible, got {ratio}");
    }

    #[test]
    fn the_accent_falls_back_to_the_text_colour_when_the_image_has_none() {
        let sample = ColorSample {
            dominant: vec![rgb("#101010"), rgb("#F0F0F0")],
            accent: None,
            dark: true,
        };

        let suggestion = suggest(&sample);

        assert_eq!(suggestion.accent.color, suggestion.text.color);
        assert_eq!(suggestion.accent.source, SlotSource::Contrast);
    }

    #[test]
    fn an_accent_too_close_to_the_background_is_refused() {
        let sample = ColorSample {
            dominant: vec![rgb("#101010"), rgb("#F0F0F0")],
            // Nearly the background: visible in the histogram, invisible on screen.
            accent: Some(rgb("#151515")),
            dark: true,
        };

        let suggestion = suggest(&sample);

        assert_eq!(suggestion.accent.source, SlotSource::Contrast);
    }

    #[test]
    fn an_empty_sample_still_produces_a_legible_pair() {
        let sample = ColorSample::default();

        let suggestion = suggest(&sample);

        let ratio = contrast_ratio(suggestion.text.color, suggestion.bg.color);
        assert!(ratio >= MIN_CONTRAST, "a palette from nothing must still be readable, got {ratio}");
    }

    #[test]
    fn an_empty_dark_sample_proposes_a_dark_background() {
        let sample = ColorSample { dominant: Vec::new(), accent: None, dark: true };

        let suggestion = suggest(&sample);

        assert_eq!(suggestion.bg.color, BLACK);
    }

    #[test]
    fn contrast_ratio_matches_the_wcag_extremes() {
        let ratio = contrast_ratio(WHITE, BLACK);

        // 21:1 is the maximum the formula can produce, and the value every
        // reference implementation agrees on.
        assert!((ratio - 21.0).abs() < 0.01, "expected 21.0, got {ratio}");
    }

    #[test]
    fn contrast_ratio_is_symmetric() {
        let forward = contrast_ratio(rgb("#0B1020"), rgb("#5B8CFF"));
        let backward = contrast_ratio(rgb("#5B8CFF"), rgb("#0B1020"));

        assert_eq!(forward, backward);
    }

    #[test]
    fn a_colour_has_no_contrast_with_itself() {
        let ratio = contrast_ratio(rgb("#5B8CFF"), rgb("#5B8CFF"));

        assert!((ratio - 1.0).abs() < f32::EPSILON, "expected 1.0, got {ratio}");
    }

    #[test]
    fn an_exact_tie_keeps_the_more_used_colour() {
        // Both clear the rule against the background and are equally far from
        // it, so the earlier entry — the one more of the screenshot is made of —
        // must win, whatever order the fold happens to visit them in.
        let sample = ColorSample {
            dominant: vec![rgb("#000000"), rgb("#FFFFFF"), rgb("#FFFFFF")],
            accent: None,
            dark: true,
        };

        let suggestion = suggest(&sample);

        assert_eq!(suggestion.text.color, rgb("#FFFFFF"));
    }

    #[test]
    fn the_same_sample_always_proposes_the_same_palette() {
        let sample = dark_app();

        let first = suggest(&sample);
        let second = suggest(&sample);

        assert_eq!(first, second);
    }

    #[test]
    fn a_slot_source_serializes_as_the_name_the_editor_reads() {
        let json = serde_json::to_string(&SlotSource::Dominant).expect("serializes");

        assert_eq!(json, "\"dominant\"");
    }
}
