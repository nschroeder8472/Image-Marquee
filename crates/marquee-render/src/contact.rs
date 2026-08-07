//! The contact sheet: one page showing everything an export run produced.
//!
//! §5.5 already makes `validate` the textual preflight gate. This is its visual
//! half — the thing someone opens before `fastlane deliver` to see forty
//! screenshots at once instead of forty files.
//!
//! Two properties are load-bearing and neither is decorative:
//!
//! * **Self-contained.** Thumbnails are `data:` URIs, so the page can be
//!   attached to a ticket, opened from a zip, or read with no server.
//! * **Deterministic.** No timestamp, no run id, no absolute path. Constraint
//!   #3 is written about PNG bytes, but this is the artifact a person diffs
//!   against yesterday's to answer "what actually changed" — and a run time in
//!   the header defeats exactly that.
//!
//! Built here rather than in a driver because §4.1 allows the CLI and the
//! browser no logic the other lacks, and a report over an export run is not a
//! driver policy.

use std::fmt::Write as _;

use marquee_scene::{ComplianceProfile, DeviceId, LocaleId, Severity, SizePx};
use serde::{Deserialize, Serialize};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::encode;

/// The scale a thumbnail is encoded at.
///
/// Fixed rather than configurable: the page has to be byte-identical for the
/// same document, assets and version, and a per-run dial is the one thing that
/// would stop it being so. It is also the difference between a page of ~20 KB
/// images and one of ~1.5 MB ones — ten frames across two devices and four
/// locales is ~120 MB of full-size PNGs, which no browser opens pleasantly.
pub const THUMB_SCALE: f32 = 0.12;

/// One rendered frame, as the review page shows it.
///
/// `Deserialize` because the browser's export runs one frame per call across a
/// worker pool: the host collects these rows and hands them back when the run
/// finishes, since there is no single response the whole page could ride on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub locale: LocaleId,
    pub device: DeviceId,
    /// Frame index within its sheet, zero-based.
    pub index: usize,
    /// The caption, for identifying a frame at thumbnail size.
    pub caption: Option<String>,
    /// What the store requires for this device class.
    pub declared: SizePx,
    /// What was actually rendered. Equal to `declared` on a clean run.
    pub actual: SizePx,
    /// The worst diagnostic this frame carried, if any.
    pub severity: Option<Severity>,
    /// PNG bytes at [`THUMB_SCALE`].
    pub thumbnail: Vec<u8>,
}

/// A thumbnail of a rendered frame, encoded from the pixmap that already
/// exists.
///
/// Downscaled rather than re-rendered: the export has the frame in hand, and
/// laying it out again at a smaller scale would be the same picture for the
/// cost of the whole pipeline. Bilinear, which is what the blur path already
/// uses to reduce, so both reductions answer to one sampler.
///
/// Encoded through [`encode::png`] under the run's own profile, so the
/// thumbnail is flattened onto the same backdrop as the file that ships. A
/// review page showing un-flattened pixels would hide exactly the class of
/// surprise §5.5 exists to catch.
///
/// `None` when the reduced frame cannot be allocated or encoded.
pub fn thumbnail(pixmap: &Pixmap, profile: &ComplianceProfile) -> Option<Vec<u8>> {
    let (width, height) = (
        ((pixmap.width() as f32 * THUMB_SCALE).round() as u32).max(1),
        ((pixmap.height() as f32 * THUMB_SCALE).round() as u32).max(1),
    );
    let mut small = Pixmap::new(width, height)?;

    small.draw_pixmap(
        0,
        0,
        pixmap.as_ref(),
        &PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() },
        Transform::from_scale(
            width as f32 / pixmap.width() as f32,
            height as f32 / pixmap.height() as f32,
        ),
        None,
    );

    // The frame's own compliance rules, at the thumbnail's size: same
    // flattening and same depth, and `expect` set to what was actually
    // produced, because a thumbnail is deliberately not store-sized.
    let profile = ComplianceProfile {
        expect: SizePx { w: width, h: height },
        ..*profile
    };
    encode::png(&small, &profile).output
}

/// The review page, grouped by locale × device in the order the entries arrive.
///
/// Ordering is the caller's: an export run already walks locales and devices in
/// a defined order, and re-sorting here would be a second opinion about it.
pub fn page(entries: &[Entry]) -> String {
    let mut html = String::with_capacity(entries.len() * 4096);
    html.push_str(HEAD);

    write_summary(&mut html, entries);

    let mut current: Option<(&LocaleId, &DeviceId)> = None;
    for entry in entries {
        if current != Some((&entry.locale, &entry.device)) {
            if current.is_some() {
                html.push_str("</div></section>\n");
            }
            let _ = writeln!(
                html,
                "<section><h2>{} · {}</h2><div class=\"set\">",
                escape(entry.locale.as_str()),
                escape(entry.device.as_str())
            );
            current = Some((&entry.locale, &entry.device));
        }
        write_frame(&mut html, entry);
    }
    if current.is_some() {
        html.push_str("</div></section>\n");
    }

    html.push_str(TAIL);
    html
}

fn write_summary(html: &mut String, entries: &[Entry]) {
    let sets = entries
        .iter()
        .map(|entry| (&entry.locale, &entry.device))
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let flagged = entries.iter().filter(|entry| entry.severity.is_some()).count();
    let off_size = entries.iter().filter(|entry| entry.actual != entry.declared).count();

    let _ = writeln!(
        html,
        "<p class=\"summary\">{} across {} · {flagged} flagged · {off_size} off-size</p>",
        plural(entries.len(), "frame"),
        plural(sets, "set"),
    );
}

fn write_frame(html: &mut String, entry: &Entry) {
    let state = match entry.severity {
        Some(Severity::Error) => "error",
        Some(Severity::Warning) => "warning",
        None => "clean",
    };
    let size = if entry.actual == entry.declared {
        format!("{}×{}", entry.actual.w, entry.actual.h)
    } else {
        // Named both ways round: an off-size frame is the failure §5.5 exists
        // to catch, and "1284×2778, needs 1320×2868" says what to do about it.
        format!(
            "{}×{}, needs {}×{}",
            entry.actual.w, entry.actual.h, entry.declared.w, entry.declared.h
        )
    };

    let _ = writeln!(
        html,
        "<figure class=\"{state}\"><img alt=\"frame {}\" src=\"data:image/png;base64,{}\">\
         <figcaption><b>{}</b><span>{}</span></figcaption></figure>",
        entry.index + 1,
        encode::base64(&entry.thumbnail),
        entry.index + 1,
        escape(entry.caption.as_deref().unwrap_or(&size)),
    );
}

/// `1 frame`, `2 frames`. English only, like the rest of this page — the sheet
/// is a developer-facing artifact, not one of the localized screenshots.
fn plural(count: usize, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

/// The five characters that would otherwise let a caption close a tag.
///
/// A caption is author text and can be anything — including a translated string
/// nobody on the team can read. Escaping it is not politeness, it is what keeps
/// a `<` in a caption from silently swallowing the rest of the page.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

const HEAD: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<title>Contact sheet</title>
<style>
:root { color-scheme: light dark; }
body { margin: 2rem; font: 14px/1.5 system-ui, sans-serif; }
h1 { font-size: 1.2rem; margin: 0; }
h2 { font-size: 1rem; margin: 2rem 0 .5rem; font-weight: 600; }
.summary { margin: .25rem 0 0; opacity: .7; }
.set { display: flex; flex-wrap: wrap; gap: 1rem; }
figure { margin: 0; width: 160px; }
figure img { width: 100%; height: auto; display: block; border-radius: 6px;
             border: 2px solid transparent; background: #8884; }
figure.warning img { border-color: #d19a00; }
figure.error img { border-color: #d13438; }
figcaption { display: flex; flex-direction: column; margin-top: .35rem; font-size: 12px; }
figcaption span { opacity: .7; }
</style></head><body>
<h1>Contact sheet</h1>
"#;

const TAIL: &str = "</body></html>\n";

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(locale: &str, device: &str, index: usize) -> Entry {
        Entry {
            locale: LocaleId::new(locale).expect("a locale"),
            device: DeviceId::new(device).expect("a device"),
            index,
            caption: Some(format!("Frame {}", index + 1)),
            declared: SizePx { w: 1320, h: 2868 },
            actual: SizePx { w: 1320, h: 2868 },
            severity: None,
            thumbnail: vec![0x89, b'P', b'N', b'G'],
        }
    }

    fn a_pixmap(width: u32, height: u32) -> Pixmap {
        let mut pixmap = Pixmap::new(width, height).expect("allocates");
        pixmap.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        pixmap
    }

    fn profile_for(width: u32, height: u32) -> ComplianceProfile {
        ComplianceProfile::for_size(SizePx { w: width, h: height })
    }

    #[test]
    fn a_thumbnail_is_scaled_by_the_fixed_factor() {
        let bytes =
            thumbnail(&a_pixmap(1000, 2000), &profile_for(1000, 2000)).expect("encodes");

        let decoded = ::image::load_from_memory(&bytes).expect("a PNG");
        assert_eq!((decoded.width(), decoded.height()), (120, 240));
    }

    #[test]
    fn a_thumbnail_of_a_tiny_frame_is_still_at_least_one_pixel() {
        // `Pixmap::new(0, 0)` fails, so a frame small enough to round to zero
        // would otherwise produce no thumbnail and a broken image on the page.
        let bytes = thumbnail(&a_pixmap(4, 4), &profile_for(4, 4)).expect("encodes");

        let decoded = ::image::load_from_memory(&bytes).expect("a PNG");
        assert_eq!((decoded.width(), decoded.height()), (1, 1));
    }

    #[test]
    fn the_same_frame_always_produces_the_same_thumbnail() {
        let pixmap = a_pixmap(500, 900);
        let profile = profile_for(500, 900);

        assert_eq!(thumbnail(&pixmap, &profile), thumbnail(&pixmap, &profile));
    }

    #[test]
    fn a_page_embeds_every_thumbnail_it_was_given() {
        let entries = vec![entry("en-US", "iphone-6.9", 0), entry("en-US", "iphone-6.9", 1)];

        let html = page(&entries);

        assert_eq!(html.matches("data:image/png;base64,").count(), 2);
    }

    #[test]
    fn a_page_needs_nothing_from_the_network() {
        let html = page(&[entry("en-US", "iphone-6.9", 0)]);

        assert!(!html.contains("http://"), "a review page must open from a zip");
        assert!(!html.contains("https://"));
        assert!(!html.contains("<script"), "and must not need scripting to be read");
    }

    #[test]
    fn a_page_groups_by_locale_and_device() {
        let entries = vec![
            entry("en-US", "iphone-6.9", 0),
            entry("en-US", "ipad-13", 0),
            entry("de-DE", "iphone-6.9", 0),
        ];

        let html = page(&entries);

        assert_eq!(html.matches("<section>").count(), 3);
        assert_eq!(html.matches("</section>").count(), 3, "every section must close");
    }

    #[test]
    fn consecutive_frames_of_one_set_share_a_section() {
        let entries = vec![entry("en-US", "iphone-6.9", 0), entry("en-US", "iphone-6.9", 1)];

        let html = page(&entries);

        assert_eq!(html.matches("<section>").count(), 1);
    }

    #[test]
    fn a_flagged_frame_is_marked_so_it_can_be_found_by_eye() {
        let mut flagged = entry("en-US", "iphone-6.9", 0);
        flagged.severity = Some(Severity::Error);

        let html = page(&[flagged]);

        assert!(html.contains("figure class=\"error\""));
        assert!(html.contains("1 flagged"));
    }

    #[test]
    fn an_off_size_frame_names_what_it_should_have_been() {
        let mut wrong = entry("en-US", "iphone-6.9", 0);
        wrong.caption = None;
        wrong.actual = SizePx { w: 1284, h: 2778 };

        let html = page(&[wrong]);

        assert!(html.contains("1284×2778, needs 1320×2868"), "{html}");
        assert!(html.contains("1 off-size"));
    }

    #[test]
    fn a_caption_cannot_close_a_tag() {
        let mut hostile = entry("en-US", "iphone-6.9", 0);
        hostile.caption = Some("</figcaption><script>alert(1)</script>".into());

        let html = page(&[hostile]);

        assert!(!html.contains("<script"), "author text is escaped, never trusted: {html}");
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn the_page_carries_nothing_that_changes_between_runs() {
        // The one property that makes the sheet diffable. A timestamp here
        // would be the obvious thing to add and would defeat the whole point.
        let entries = vec![entry("en-US", "iphone-6.9", 0)];

        assert_eq!(page(&entries), page(&entries));
    }

    #[test]
    fn an_empty_run_still_produces_a_readable_page() {
        let html = page(&[]);

        assert!(html.contains("0 frames across 0 sets"));
        assert!(page(&[entry("en-US", "iphone-6.9", 0)]).contains("1 frame across 1 set"));
        assert!(html.ends_with("</body></html>\n"));
    }
}
