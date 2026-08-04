//! Regenerates `fonts/subsets.json` — the catalogue `marquee fonts add` reads.
//!
//! A development tool, not part of the shipped surface. It exists because the
//! index records a **hash** for every subset, and a hash can only come from the
//! bytes: writing the file by hand would mean either guessing or pasting, and
//! both produce an index that installs nothing.
//!
//! ```text
//! cargo run -p marquee-cli --bin index-subsets > crates/marquee-cli/fonts/subsets.json
//! ```
//!
//! Adding a subset is one line in `CANDIDATES` and one run of this. Changing
//! the pinned commit is one constant — and the diff then shows every hash that
//! moved, which is the review this file exists to make possible.
//!
//! Every candidate is **parsed as a font before its hash is recorded**. The
//! index is the trust anchor: downstream, a matching hash is what authorises an
//! install, so a hash of the wrong bytes does not fail — it succeeds at
//! installing the wrong thing.

use std::io::Read;
use std::time::Duration;

/// `google/fonts`, pinned. A moving branch would make the index describe
/// whatever was there the day someone ran this.
const FONTS_COMMIT: &str = "2796410152d4f9524b68ed46e69c1b60f8e0f7c3";

/// `googlefonts/noto-emoji`, pinned — the same commit the bundled COLRv1 face
/// comes from, so the flags face and the face it completes agree.
const EMOJI_COMMIT: &str = "f3ae03f5e9b3b8516fa151f7168159ca1a3e7515";

/// name, file, what it covers, and where it comes from.
const CANDIDATES: &[(&str, &str, &str, Source)] = &[
    (
        "noto-sans-jp",
        "NotoSansJP.ttf",
        "Japanese — hiragana, katakana, kanji",
        Source::GoogleFonts("ofl/notosansjp/NotoSansJP%5Bwght%5D.ttf"),
    ),
    (
        "noto-sans-kr",
        "NotoSansKR.ttf",
        "Korean — hangul",
        Source::GoogleFonts("ofl/notosanskr/NotoSansKR%5Bwght%5D.ttf"),
    ),
    (
        "noto-sans-sc",
        "NotoSansSC.ttf",
        "Simplified Chinese",
        Source::GoogleFonts("ofl/notosanssc/NotoSansSC%5Bwght%5D.ttf"),
    ),
    (
        "noto-sans-tc",
        "NotoSansTC.ttf",
        "Traditional Chinese",
        Source::GoogleFonts("ofl/notosanstc/NotoSansTC%5Bwght%5D.ttf"),
    ),
    (
        "noto-serif",
        "NotoSerif.ttf",
        "Latin serif — §6.3's serif of the bundled set",
        Source::GoogleFonts("ofl/notoserif/NotoSerif%5Bwdth,wght%5D.ttf"),
    ),
    (
        "noto-sans-mono",
        "NotoSansMono.ttf",
        "Latin monospace — §6.3's mono of the bundled set",
        Source::GoogleFonts("ofl/notosansmono/NotoSansMono%5Bwdth,wght%5D.ttf"),
    ),
    (
        "noto-emoji-flags",
        "NotoColorEmoji-flagsonly.ttf",
        "flag emoji, which the bundled colour face leaves out",
        Source::NotoEmoji("fonts/NotoColorEmoji-flagsonly.ttf"),
    ),
];

#[derive(Clone, Copy)]
enum Source {
    GoogleFonts(&'static str),
    NotoEmoji(&'static str),
}

impl Source {
    fn url(self) -> String {
        match self {
            Self::GoogleFonts(path) => {
                format!("https://raw.githubusercontent.com/google/fonts/{FONTS_COMMIT}/{path}")
            }
            Self::NotoEmoji(path) => {
                format!("https://raw.githubusercontent.com/googlefonts/noto-emoji/{EMOJI_COMMIT}/{path}")
            }
        }
    }
}

/// Refuses to record a hash of something that is not a face.
///
/// The hash this tool writes is the trust anchor for every `marquee fonts add`:
/// downstream, matching it is what *authorises* the install. So a moved path, a
/// proxy answering 200 with an error page, or a captive portal would otherwise
/// produce an entry that faithfully describes an HTML document — and the check
/// on the other side would then guarantee those bytes land as a `.ttf`.
///
/// Parsing is the cheapest way to say "these are the bytes we meant". The glyph
/// count is there because an sfnt header alone is four bytes anyone can emit.
fn glyphs_in_face(name: &str, url: &str, bytes: &[u8]) -> u16 {
    let face = ttf_parser::Face::parse(bytes, 0)
        .unwrap_or_else(|error| panic!("{name}: {url} did not return a font: {error}"));
    let glyphs = face.number_of_glyphs();
    assert!(glyphs > 0, "{name}: {url} parsed but carries no glyphs — the index will not record it");
    glyphs
}

fn main() {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .https_only(true)
        .build()
        .into();

    let mut entries = Vec::new();
    for (name, file, covers, source) in CANDIDATES {
        let url = source.url();
        eprint!("{name} … ");

        let mut bytes = Vec::new();
        agent
            .get(&url)
            .call()
            .unwrap_or_else(|error| panic!("{name}: {url} could not be fetched: {error}"))
            .into_body()
            .as_reader()
            .read_to_end(&mut bytes)
            .unwrap_or_else(|error| panic!("{name}: {url} could not be read: {error}"));

        let glyphs = glyphs_in_face(name, &url, &bytes);
        eprintln!("{} bytes, {glyphs} glyphs", bytes.len());
        entries.push(format!(
            "  {{\n    \"name\": \"{name}\",\n    \"file\": \"{file}\",\n    \"covers\": \"{covers}\",\n    \"url\": \"{url}\",\n    \"blake3\": \"{}\",\n    \"bytes\": {}\n  }}",
            blake3::hash(&bytes).to_hex(),
            bytes.len()
        ));
    }

    println!("[\n{}\n]", entries.join(",\n"));
}
