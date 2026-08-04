//! Screenshots and background images: identity, size, and pixels.
//!
//! Split by payload weight, because the two consumers are not alike. Layout
//! re-runs on every slider tick and only ever needs `{w, h, colour space}`, so
//! `meta` reads headers and stops. `pixels` — the megabyte half — is called by
//! `raster/` alone (§8.6, Flow G).
//!
//! Decoding happens **here**, never in the host. A browser decoding a PNG and
//! the `image` crate decoding the same PNG may disagree in the last bit, and
//! byte-identical output across targets (constraint #3) would be gone. So hosts
//! hand over encoded bytes and this module owns everything after that,
//! including the Display P3 → sRGB conversion §5.5 requires.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;

use image::{ImageDecoder, ImageReader};
use marquee_scene::{AssetRef, Diagnostic, DiagnosticCode, JsonPointer, Outcome, Severity, SizePx};

use crate::ports::AssetSource;

/// Content hash of the encoded bytes. Identity is the content, so the same
/// screenshot referenced from four frames is decoded once (§8.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId([u8; 32]);

impl AssetId {
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    /// Hex, for diagnostics and for the host's upload index.
    pub fn to_hex(self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The inverse, for a host whose upload index is hex strings — the browser
    /// asks `has_asset(hash)` before re-sending a file it already uploaded.
    /// `None` for anything that is not 32 bytes of hex.
    pub fn from_hex(hex: &str) -> Option<Self> {
        if hex.len() != 64 {
            return None;
        }

        let mut bytes = [0u8; 32];
        for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
            let pair = std::str::from_utf8(pair).ok()?;
            *byte = u8::from_str_radix(pair, 16).ok()?;
        }
        Some(Self(bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssetMeta {
    pub id: AssetId,
    pub size: SizePx,
    pub source_space: ColorSpace,
}

/// What the file says it was authored in. Only the two that matter here: an
/// iPhone screenshot arrives in Display P3, and the store wants sRGB (§5.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSpace {
    #[default]
    Srgb,
    DisplayP3,
}

/// Decoded, straight (non-premultiplied) 8-bit sRGB RGBA.
///
/// Straight rather than premultiplied because premultiplication is the
/// rasterizer's representation, and this type is handed to whichever one
/// `raster/` uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    pub size: SizePx,
    /// `size.w * size.h * 4` bytes, row-major.
    pub rgba: Vec<u8>,
}

/// The largest file this crate will decode.
///
/// Sources here are store screenshots and background art. App Store Connect
/// caps a screenshot at 2868 × 1320 (§5.5), so 20 MB is far above anything the
/// product legitimately consumes while staying trivially manageable in memory.
/// Public so a host can refuse an upload at the door rather than accepting
/// bytes this crate will not decode.
pub const MAX_ENCODED_BYTES: usize = 20 * 1024 * 1024;

/// The largest image this crate will decode, in pixels.
///
/// A file-size cap alone does not bound the decode: a uniform 50 000 × 50 000
/// PNG compresses to a few kilobytes and expands to ~10 GB. This is the limit
/// that actually protects the allocation. 64 Mpx is ~256 MB of RGBA, and a
/// ten-frame panorama at the largest store width is 37.9 Mpx — so legitimate
/// work fits with headroom and the bomb does not.
const MAX_PIXELS: u64 = 64 * 1024 * 1024;

/// How much decoded RGBA one cache holds before it starts forgetting.
///
/// The decoded half is where the memory is: a 1320 × 2868 screenshot is 14.4 MiB
/// of RGBA whatever its file compressed to, and a multi-locale project has one
/// per locale per device per frame. Unbounded, that is hundreds of megabytes per
/// renderer — and §3.3's export pool runs N renderers at once.
///
/// Sized from the largest filmstrip that can exist rather than from taste:
/// §5.5 accepts at most [`MAX_FRAMES`] frames, and the widest store size is
/// 2064 × 2752, so a whole preview is 217 MiB of RGBA. A default that could not
/// hold one would re-decode a screenshot on every repaint, and a 5.7 Mpx decode
/// is several times §3.2's whole 16.7 ms budget.
///
/// Hosts that know better set their own with [`AssetCache::set_budget`]: §3.3's
/// export pool gives each of its N workers a share of a ceiling, and a worker
/// rendering one frame at a time needs nothing like a filmstrip's worth.
pub const DEFAULT_DECODED_BUDGET: usize = 256 * 1024 * 1024;

/// The sizing above, checked by the compiler rather than by a test.
///
/// A test states the requirement; this one enforces it. Lowering the constant
/// to save memory is exactly the plausible change that would put a decode back
/// on the preview's hot path, and it should not build.
const _: () = assert!(
    DEFAULT_DECODED_BUDGET >= 2064usize * 2752 * 4 * marquee_scene::MAX_FRAMES,
    "the default budget must hold a whole filmstrip at the largest store size"
);

/// A file as the host handed it over, with what its header said about colour.
type Encoded = (Arc<[u8]>, ColorSpace);

/// Memoizes what has been read and decoded, for one renderer instance.
///
/// `RefCell` rather than a lock: §3.3's concurrency model is N independent
/// instances, each owning its own cache, so cross-thread sharing is not a case
/// that exists. A `Mutex` here would buy nothing and cost a poisoning path.
pub struct AssetCache<S: AssetSource> {
    source: S,
    by_ref: RefCell<BTreeMap<AssetRef, AssetMeta>>,
    /// Encoded bytes and the space their header declared, retained so `pixels`
    /// can decode an id that `meta` already identified without asking the host
    /// for the file — or re-reading its profile — a second time.
    ///
    /// **Deliberately outside the budget**, which bounds the decoded half only.
    /// A file is an order of magnitude smaller than what it decodes to — 2 MiB
    /// against 22 — and in the browser these are the host registry's own `Arc`s
    /// rather than a second copy.
    ///
    /// The case this accepts is the CLI, where `FsAssetSource` mints a fresh
    /// `Arc` per read and this map is then the only copy: a 48-screenshot
    /// project retains ~96 MiB for the life of the command. Native, bounded by
    /// the project, and gone when the process exits — but it is a decision
    /// rather than something free.
    encoded: RefCell<BTreeMap<AssetId, Encoded>>,
    decoded: RefCell<Decoded>,
    budget: Cell<usize>,
}

impl<S: AssetSource> AssetCache<S> {
    pub fn new(source: S) -> Self {
        Self::with_budget(source, DEFAULT_DECODED_BUDGET)
    }

    pub fn with_budget(source: S, budget: usize) -> Self {
        Self {
            source,
            by_ref: RefCell::new(BTreeMap::new()),
            encoded: RefCell::new(BTreeMap::new()),
            decoded: RefCell::new(Decoded::default()),
            budget: Cell::new(budget),
        }
    }

    /// Resizes the budget, forgetting whatever no longer fits.
    ///
    /// The host is the one that knows: a pool worker gets a share of a ceiling
    /// the pool computed, and a single-instance host gets whatever it likes.
    pub fn set_budget(&self, budget: usize) {
        self.budget.set(budget);
        self.decoded.borrow_mut().evict_to(budget);
    }

    /// Decoded bytes currently held. What the budget is measured against.
    pub fn decoded_bytes(&self) -> usize {
        self.decoded.borrow().bytes
    }

    /// Dimensions and colour space, from the file header. What layout calls.
    ///
    /// Diagnostics come back without a document path — this call sees an
    /// `AssetRef`, not the slot that named it. The caller attributes them.
    pub fn meta(&self, asset: &AssetRef) -> Outcome<AssetMeta> {
        if let Some(meta) = self.by_ref.borrow().get(asset) {
            return Outcome::ok(*meta);
        }

        let bytes = match self.source.bytes(asset) {
            Outcome { output: Some(bytes), diagnostics } if !has_errors(&diagnostics) => bytes,
            failed => {
                return Outcome::failed(with_fallback(
                    failed.diagnostics,
                    DiagnosticCode::MissingAsset,
                    format!("'{asset}' could not be read"),
                ));
            }
        };

        let id = AssetId::of(&bytes);
        let meta = match read_header(&bytes).and_then(|(size, space)| {
            within_budget(bytes.len(), size)?;
            Ok(AssetMeta { id, size, source_space: space })
        }) {
            Ok(meta) => meta,
            Err(reason) => {
                return Outcome::failed(vec![
                    Diagnostic::error(
                        rootless(),
                        DiagnosticCode::MissingAsset,
                        format!("'{asset}' cannot be used: {reason}"),
                    )
                    .with_hint("assets must be PNG or JPEG, at store-screenshot scale"),
                ]);
            }
        };

        self.encoded.borrow_mut().insert(id, (bytes, meta.source_space));
        self.by_ref.borrow_mut().insert(asset.clone(), meta);
        Outcome::ok(meta)
    }

    /// Drops what this reference resolved to, so the next `meta` asks the host
    /// again.
    ///
    /// A path is not content: the browser's Flow J drops a *different* file on
    /// a slot that already has one, and the memo would otherwise keep serving
    /// the previous screenshot's size and pixels. The decoded bitmaps stay —
    /// they are keyed by content, so nothing about them went stale, and the
    /// budget is what eventually lets go of one nobody asks for any more.
    pub fn forget(&self, asset: &AssetRef) {
        self.by_ref.borrow_mut().remove(asset);
    }

    /// Full decode, converted to sRGB and memoized. Only `raster/` calls this.
    ///
    /// The id must have come from `meta`; nothing else can produce one. An
    /// unknown id is a caller defect rather than a document problem, and is
    /// reported as such rather than panicking inside a render.
    ///
    /// A bitmap the budget has since forgotten is decoded again, identically —
    /// decoding is deterministic, so what the cache holds changes how long a
    /// render takes and never what it produces (constraint #3).
    pub fn pixels(&self, id: AssetId) -> Outcome<Arc<Bitmap>> {
        if let Some(bitmap) = self.decoded.borrow_mut().hit(id) {
            return Outcome::ok(bitmap);
        }

        let Some((bytes, space)) = self.encoded.borrow().get(&id).cloned() else {
            return Outcome::failed(vec![Diagnostic::error(
                rootless(),
                DiagnosticCode::MissingAsset,
                format!("asset {} was never read — call meta() before pixels()", id.to_hex()),
            )]);
        };

        let bitmap = match decode(&bytes, space) {
            Ok(bitmap) => Arc::new(bitmap),
            Err(reason) => {
                return Outcome::failed(vec![Diagnostic::error(
                    rootless(),
                    DiagnosticCode::MissingAsset,
                    format!("asset {} could not be decoded: {reason}", id.to_hex()),
                )]);
            }
        };

        self.decoded.borrow_mut().insert(id, Arc::clone(&bitmap), self.budget.get());
        Outcome::ok(bitmap)
    }
}

/// Decoded bitmaps under a byte budget, least-recently-used dropped first.
///
/// LRU rather than anything cleverer because the two access patterns are both
/// friendly to it: an export touches each screenshot once and never returns, so
/// eviction there is free; a preview repaints a small hot set, which is what the
/// budget is sized to keep.
///
/// A caller holding an `Arc` from before an eviction keeps its bitmap — this
/// bounds what the cache *retains*, not what a render in progress is using.
#[derive(Default)]
struct Decoded {
    held: BTreeMap<AssetId, Held>,
    bytes: usize,
    /// Monotonic use counter. A wall clock would make eviction depend on how
    /// fast the machine is, and this is only ever compared against itself.
    clock: u64,
}

struct Held {
    bitmap: Arc<Bitmap>,
    used: u64,
    bytes: usize,
}

impl Decoded {
    /// The bitmap, marked as used just now.
    fn hit(&mut self, id: AssetId) -> Option<Arc<Bitmap>> {
        self.clock += 1;
        let clock = self.clock;
        let held = self.held.get_mut(&id)?;
        held.used = clock;
        Some(Arc::clone(&held.bitmap))
    }

    fn insert(&mut self, id: AssetId, bitmap: Arc<Bitmap>, budget: usize) {
        let bytes = bitmap.rgba.len();
        // Room made first, so the budget bounds the peak rather than trailing
        // it. One bitmap larger than the whole budget is still kept: the
        // alternative is decoding it again for every frame that names it.
        self.evict_to(budget.saturating_sub(bytes));

        self.clock += 1;
        let replaced = self.held.insert(id, Held { bitmap, used: self.clock, bytes });
        self.bytes = self.bytes - replaced.map_or(0, |held| held.bytes) + bytes;
    }

    /// Drops the least recently used until what is held fits `limit`.
    ///
    /// The scan is linear per eviction, over a map that holds tens of entries
    /// at most — a heap here would be more code than the loop it replaces.
    fn evict_to(&mut self, limit: usize) {
        while self.bytes > limit {
            let Some(oldest) =
                self.held.iter().min_by_key(|(_, held)| held.used).map(|(id, _)| *id)
            else {
                return;
            };
            if let Some(dropped) = self.held.remove(&oldest) {
                self.bytes -= dropped.bytes;
            }
        }
    }
}

fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(|diagnostic| diagnostic.severity == Severity::Error)
}

/// Keeps whatever the port reported, and adds a reason if it reported none —
/// so a silent port failure cannot become a silent renderer failure.
fn with_fallback(
    mut diagnostics: Vec<Diagnostic>,
    code: DiagnosticCode,
    message: String,
) -> Vec<Diagnostic> {
    if diagnostics.is_empty() {
        diagnostics.push(
            Diagnostic::error(rootless(), code, message)
                .with_hint("check the path, relative to the project directory"),
        );
    }
    diagnostics
}

/// The empty pointer: "this diagnostic has no document path yet".
fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

// ------------------------------------------------------------------ decode --

/// Rejects a file that is too large to be a screenshot, and an image too large
/// to decode.
///
/// Checked at `meta`, from the header, so an oversized image is refused before
/// a single pixel is allocated. Both limits are hard: silently downscaling
/// would put a resized screenshot into a store submission, which is precisely
/// what §5.5 forbids.
fn within_budget(encoded_len: usize, size: SizePx) -> Result<(), String> {
    if encoded_len > MAX_ENCODED_BYTES {
        return Err(format!(
            "the file is {:.1} MB, over the {} MB limit",
            encoded_len as f64 / (1024.0 * 1024.0),
            MAX_ENCODED_BYTES / (1024 * 1024)
        ));
    }

    let pixels = u64::from(size.w) * u64::from(size.h);
    if pixels > MAX_PIXELS {
        return Err(format!(
            "{}×{} is {:.0} megapixels, over the {} megapixel limit",
            size.w,
            size.h,
            pixels as f64 / (1024.0 * 1024.0),
            MAX_PIXELS / (1024 * 1024)
        ));
    }

    Ok(())
}

/// Dimensions and colour space without decoding pixels.
fn read_header(bytes: &[u8]) -> Result<(SizePx, ColorSpace), String> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let (w, h) = decoder.dimensions();
    let profile = decoder.icc_profile().unwrap_or_default();

    Ok((SizePx { w, h }, ColorSpace::from_icc(profile.as_deref())))
}

fn decode(bytes: &[u8], space: ColorSpace) -> Result<Bitmap, String> {
    let mut reader =
        ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;

    // The same ceiling `within_budget` applied to the header, restated to the
    // decoder. A header is a claim; this is what happens if the claim was a lie.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_PIXELS * 4);
    reader.limits(limits);

    let image = reader.decode().map_err(|error| error.to_string())?.into_rgba8();

    let size = SizePx { w: image.width(), h: image.height() };
    let mut rgba = image.into_raw();
    if space == ColorSpace::DisplayP3 {
        convert_p3_to_srgb(&mut rgba);
    }

    Ok(Bitmap { size, rgba })
}

impl ColorSpace {
    /// Classifies a profile by its red colorant rather than by its description
    /// string. The description is free text — localized, vendor-specific, and
    /// absent from plenty of valid profiles — while `rXYZ` is the number that
    /// actually determines whether conversion is needed.
    fn from_icc(profile: Option<&[u8]>) -> Self {
        const SRGB_RED: [f32; 3] = [0.4360, 0.2225, 0.0139];
        const P3_RED: [f32; 3] = [0.5151, 0.2412, -0.0011];

        let Some(red) = profile.and_then(red_colorant) else {
            return Self::Srgb;
        };

        let distance = |reference: [f32; 3]| {
            red.iter().zip(reference).map(|(a, b)| (a - b) * (a - b)).sum::<f32>()
        };
        if distance(P3_RED) < distance(SRGB_RED) { Self::DisplayP3 } else { Self::Srgb }
    }
}

/// Reads the `rXYZ` tag out of an ICC profile: the D50-adapted XYZ of the
/// profile's red primary.
fn red_colorant(profile: &[u8]) -> Option<[f32; 3]> {
    const HEADER_LEN: usize = 128;
    const TAG_ENTRY_LEN: usize = 12;
    /// 4-byte type signature, 4 reserved bytes, then three s15Fixed16 values.
    const XYZ_VALUES_AT: usize = 8;

    let be_u32 = |at: usize| -> Option<u32> {
        profile.get(at..at + 4).map(|four| u32::from_be_bytes(four.try_into().expect("four bytes")))
    };

    let count = be_u32(HEADER_LEN)? as usize;
    let entry_of = |index: usize| HEADER_LEN + 4 + index * TAG_ENTRY_LEN;

    let tag = (0..count).find(|index| {
        profile.get(entry_of(*index)..entry_of(*index) + 4) == Some(b"rXYZ")
    })?;
    let at = be_u32(entry_of(tag) + 4)? as usize + XYZ_VALUES_AT;

    let s15fixed16 = |index: usize| -> Option<f32> {
        let raw = be_u32(at + index * 4)? as i32;
        Some(raw as f32 / 65536.0)
    };
    Some([s15fixed16(0)?, s15fixed16(1)?, s15fixed16(2)?])
}

/// Display P3 and sRGB share a transfer function and a white point, so the
/// conversion is: decode gamma, apply the primaries matrix, re-encode.
///
/// Done here rather than by a colour-management library because the matrix has
/// to be the same on both targets, exactly, forever (constraint #3).
fn convert_p3_to_srgb(rgba: &mut [u8]) {
    /// Linear Display P3 to linear sRGB, both D65.
    const MATRIX: [[f32; 3]; 3] = [
        [1.2249401, -0.2249404, 0.0],
        [-0.0420569, 1.0420571, 0.0],
        [-0.0196376, -0.0786361, 1.0982735],
    ];

    for pixel in rgba.chunks_exact_mut(4) {
        let linear = [
            srgb_to_linear(pixel[0]),
            srgb_to_linear(pixel[1]),
            srgb_to_linear(pixel[2]),
        ];
        for (channel, row) in pixel.iter_mut().zip(MATRIX) {
            let converted: f32 = row.iter().zip(linear).map(|(m, value)| m * value).sum();
            *channel = linear_to_srgb(converted);
        }
        // Alpha is not a colour and is left exactly as authored.
    }
}

fn srgb_to_linear(channel: u8) -> f32 {
    let value = f32::from(channel) / 255.0;
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(value: f32) -> u8 {
    let clamped = value.clamp(0.0, 1.0);
    let encoded = if clamped <= 0.0031308 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0 + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2×1 PNG, encoded here so the test owns its fixture rather than
    /// depending on a file that could be replaced without the test noticing.
    fn png(width: u32, height: u32) -> Arc<[u8]> {
        let mut bytes = Vec::new();
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 40, 40, 255]));
        image
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("the fixture encodes");
        bytes.into()
    }

    struct FixedSource {
        bytes: Arc<[u8]>,
        reads: std::cell::Cell<usize>,
    }

    impl AssetSource for FixedSource {
        fn bytes(&self, _asset: &AssetRef) -> Outcome<Arc<[u8]>> {
            self.reads.set(self.reads.get() + 1);
            Outcome::ok(Arc::clone(&self.bytes))
        }
    }

    /// A distinct image per reference.
    ///
    /// The fixed source hands every path the same bytes, and identity here is
    /// content — so eviction would have exactly one entry to choose between.
    /// Sizes differ so the encodings, and therefore the ids, do too.
    struct VariedSource {
        by_path: BTreeMap<String, Arc<[u8]>>,
    }

    impl AssetSource for VariedSource {
        fn bytes(&self, asset: &AssetRef) -> Outcome<Arc<[u8]>> {
            match self.by_path.get(asset.as_str()) {
                Some(bytes) => Outcome::ok(Arc::clone(bytes)),
                None => Outcome::failed(Vec::new()),
            }
        }
    }

    struct AbsentSource;

    impl AssetSource for AbsentSource {
        fn bytes(&self, _asset: &AssetRef) -> Outcome<Arc<[u8]>> {
            Outcome::failed(Vec::new())
        }
    }

    fn asset() -> AssetRef {
        AssetRef::new("shots/en-US/01.png").unwrap()
    }

    fn cache(width: u32, height: u32) -> AssetCache<FixedSource> {
        AssetCache::new(FixedSource { bytes: png(width, height), reads: std::cell::Cell::new(0) })
    }

    /// `count` screenshots, each 100 × (100 + i) — ~40 KB of RGBA apiece.
    fn budgeted(count: u32, budget: usize) -> AssetCache<VariedSource> {
        let by_path = (0..count)
            .map(|index| (shot(index).as_str().to_owned(), png(100, 100 + index)))
            .collect();
        AssetCache::with_budget(VariedSource { by_path }, budget)
    }

    fn shot(index: u32) -> AssetRef {
        AssetRef::new(format!("shots/en-US/{index}.png")).unwrap()
    }

    /// Reads and decodes one, the way a render does.
    fn drawn(cache: &AssetCache<VariedSource>, index: u32) -> Arc<Bitmap> {
        let meta = cache.meta(&shot(index)).output.expect("the fixture decodes");
        cache.pixels(meta.id).output.expect("the fixture decodes")
    }

    fn holds(cache: &AssetCache<VariedSource>, index: u32) -> bool {
        let meta = cache.meta(&shot(index)).output.expect("the fixture decodes");
        cache.decoded.borrow().held.contains_key(&meta.id)
    }

    #[test]
    fn meta_reports_the_dimensions_from_the_header() {
        let cache = cache(320, 693);

        let meta = cache.meta(&asset()).output.expect("the fixture decodes");

        assert_eq!(meta.size, SizePx { w: 320, h: 693 });
    }

    #[test]
    fn a_second_meta_call_does_not_ask_the_host_again() {
        let cache = cache(4, 4);

        cache.meta(&asset());
        cache.meta(&asset());

        assert_eq!(cache.source.reads.get(), 1, "layout calls meta on every slider tick");
    }

    /// Flow J drops a different screenshot on a slot that already has one. The
    /// memo is keyed by path, so without this the new file is never read.
    #[test]
    fn forgetting_a_reference_makes_the_next_meta_ask_again() {
        let cache = cache(4, 4);

        cache.meta(&asset());
        cache.forget(&asset());
        cache.meta(&asset());

        assert_eq!(cache.source.reads.get(), 2);
    }

    /// The budget is about the decoded half. §3.3 runs N of these at once, and
    /// unbounded it is hundreds of megabytes each.
    #[test]
    fn everything_decoded_is_kept_while_it_fits() {
        let cache = budgeted(3, 1024 * 1024);

        for index in 0..3 {
            drawn(&cache, index);
        }

        assert_eq!(cache.decoded_bytes(), 40_000 + 40_400 + 40_800);
    }

    #[test]
    fn decoding_past_the_budget_drops_the_least_recently_used() {
        let cache = budgeted(3, 100_000);

        drawn(&cache, 0);
        drawn(&cache, 1);
        drawn(&cache, 2);

        assert!(!holds(&cache, 0), "the oldest use is what goes");
        assert!(holds(&cache, 1) && holds(&cache, 2));
        assert!(cache.decoded_bytes() <= 100_000);
    }

    /// Least-recently-*used*, not first-in. A preview repaints the same small
    /// hot set, and a queue would evict exactly the frames on screen.
    #[test]
    fn using_a_bitmap_again_saves_it_from_the_next_eviction() {
        let cache = budgeted(3, 100_000);

        drawn(&cache, 0);
        drawn(&cache, 1);
        drawn(&cache, 0);
        drawn(&cache, 2);

        assert!(holds(&cache, 0), "it was the most recently used");
        assert!(!holds(&cache, 1));
    }

    /// Constraint #3: what the cache holds changes how long a render takes and
    /// never what it produces.
    #[test]
    fn a_bitmap_the_budget_forgot_decodes_to_the_same_pixels() {
        let cache = budgeted(3, 100_000);
        let before = drawn(&cache, 0);

        drawn(&cache, 1);
        drawn(&cache, 2);
        let after = drawn(&cache, 0);

        assert!(!Arc::ptr_eq(&before, &after), "this proves nothing unless it was evicted");
        assert_eq!(before, after);
    }

    /// The host is the one that knows: a pool worker gets a share of a ceiling
    /// the pool computed, and it may be told after it has already decoded.
    #[test]
    fn lowering_the_budget_forgets_down_to_it_at_once() {
        let cache = budgeted(3, 1024 * 1024);
        for index in 0..3 {
            drawn(&cache, index);
        }

        cache.set_budget(50_000);

        assert!(cache.decoded_bytes() <= 50_000);
        assert!(holds(&cache, 2), "the newest use survives");
    }

    /// Refusing to hold it would mean decoding it again for every frame that
    /// names it, which is worse than briefly exceeding the budget.
    #[test]
    fn one_bitmap_larger_than_the_whole_budget_is_still_kept() {
        let cache = budgeted(1, 1_000);

        drawn(&cache, 0);

        assert!(holds(&cache, 0));
        assert_eq!(cache.decoded_bytes(), 40_000);
    }

    #[test]
    fn an_id_survives_the_round_trip_through_hex() {
        let id = AssetId::of(b"screenshot bytes");

        assert_eq!(AssetId::from_hex(&id.to_hex()), Some(id));
    }

    #[test]
    fn a_hash_the_host_mistyped_is_not_an_id() {
        assert_eq!(AssetId::from_hex("beef"), None, "too short");
        assert_eq!(AssetId::from_hex(&"z".repeat(64)), None, "not hex");
    }

    #[test]
    fn identity_is_the_content_not_the_path() {
        let one = AssetId::of(b"same bytes");
        let other = AssetId::of(b"same bytes");

        assert_eq!(one, other);
    }

    #[test]
    fn a_missing_asset_is_reported_even_when_the_host_says_nothing() {
        let cache = AssetCache::new(AbsentSource);

        let outcome = cache.meta(&asset());

        assert_eq!(outcome.diagnostics.len(), 1, "a silent port must not become a silent renderer");
        assert!(outcome.has_errors());
    }

    #[test]
    fn a_port_diagnostic_arrives_without_a_document_path_for_the_caller_to_fill_in() {
        let cache = AssetCache::new(AbsentSource);

        let outcome = cache.meta(&asset());

        assert_eq!(outcome.diagnostics[0].path.as_str(), "", "the cache cannot know the slot");
    }

    #[test]
    fn pixels_decodes_to_straight_rgba() {
        let cache = cache(2, 3);
        let meta = cache.meta(&asset()).output.unwrap();

        let bitmap = cache.pixels(meta.id).output.expect("the fixture decodes");

        assert_eq!(bitmap.rgba.len(), 2 * 3 * 4);
        assert_eq!(&bitmap.rgba[0..4], &[200, 40, 40, 255]);
    }

    #[test]
    fn pixels_for_an_id_that_was_never_identified_is_reported_not_panicked() {
        let cache = cache(1, 1);

        let outcome = cache.pixels(AssetId::of(b"never read"));

        assert!(outcome.output.is_none() && outcome.has_errors());
    }

    #[test]
    fn a_store_sized_screenshot_is_within_budget() {
        // App Store Connect's largest required size, landscape 13" iPad.
        assert!(within_budget(4 * 1024 * 1024, SizePx { w: 2752, h: 2064 }).is_ok());
    }

    #[test]
    fn a_ten_frame_panorama_at_store_width_is_within_budget() {
        assert!(within_budget(8 * 1024 * 1024, SizePx { w: 13_200, h: 2868 }).is_ok());
    }

    #[test]
    fn a_file_over_the_size_limit_is_refused() {
        let refused = within_budget(MAX_ENCODED_BYTES + 1, SizePx { w: 100, h: 100 });

        assert!(refused.is_err_and(|reason| reason.contains("MB limit")));
    }

    #[test]
    fn a_decompression_bomb_is_refused_on_its_header_not_its_file_size() {
        // A uniform 50 000² PNG compresses to a few kilobytes and expands to
        // ~10 GB — the file-size limit alone would let it through.
        let refused = within_budget(4_000, SizePx { w: 50_000, h: 50_000 });

        assert!(refused.is_err_and(|reason| reason.contains("megapixel limit")));
    }

    #[test]
    fn an_oversized_asset_is_reported_rather_than_decoded() {
        let cache = AssetCache::new(FixedSource {
            bytes: vec![0u8; MAX_ENCODED_BYTES + 1].into(),
            reads: std::cell::Cell::new(0),
        });

        let outcome = cache.meta(&asset());

        assert!(outcome.output.is_none() && outcome.has_errors());
    }

    #[test]
    fn a_profileless_image_is_treated_as_srgb() {
        assert_eq!(ColorSpace::from_icc(None), ColorSpace::Srgb);
    }

    #[test]
    fn a_display_p3_profile_is_recognized_by_its_red_primary() {
        let profile = icc_with_red_colorant([0.5151, 0.2412, -0.0011]);

        assert_eq!(ColorSpace::from_icc(Some(&profile)), ColorSpace::DisplayP3);
    }

    #[test]
    fn an_srgb_profile_is_recognized_by_its_red_primary() {
        let profile = icc_with_red_colorant([0.4360, 0.2225, 0.0139]);

        assert_eq!(ColorSpace::from_icc(Some(&profile)), ColorSpace::Srgb);
    }

    #[test]
    fn a_truncated_profile_falls_back_to_srgb_rather_than_failing_the_render() {
        let profile = vec![0u8; 130];

        assert_eq!(ColorSpace::from_icc(Some(&profile)), ColorSpace::Srgb);
    }

    #[test]
    fn converting_p3_leaves_neutral_grey_where_it_was() {
        let mut pixel = [128, 128, 128, 255];

        convert_p3_to_srgb(&mut pixel);

        assert_eq!(pixel[0..3], [128, 128, 128], "the two spaces share a white point");
    }

    #[test]
    fn converting_p3_widens_a_saturated_red() {
        let mut pixel = [255, 0, 0, 255];

        convert_p3_to_srgb(&mut pixel);

        assert_eq!(pixel[3], 255, "alpha is not a colour");
        assert!(pixel[1] == 0 && pixel[2] == 0, "P3's red primary is outside sRGB and clamps");
    }

    /// Builds the smallest ICC profile the classifier reads: a header, one tag
    /// entry, and an XYZType value.
    fn icc_with_red_colorant(red: [f32; 3]) -> Vec<u8> {
        let mut profile = vec![0u8; 128];
        profile.extend_from_slice(&1u32.to_be_bytes());
        profile.extend_from_slice(b"rXYZ");
        let tag_at = 128 + 4 + 12;
        profile.extend_from_slice(&(tag_at as u32).to_be_bytes());
        profile.extend_from_slice(&20u32.to_be_bytes());
        profile.extend_from_slice(b"XYZ ");
        profile.extend_from_slice(&0u32.to_be_bytes());
        for value in red {
            profile.extend_from_slice(&((value * 65536.0).round() as i32).to_be_bytes());
        }
        profile
    }
}
