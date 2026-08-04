---
feature: scale
requirement_doc: docs/spec.md
created: 2026-08-02
status: complete
---

# Scale (Phase 5)

> Phase 5 — font distribution and colour emoji (§6.3, §13.2, §13.3), per-locale assets (§11), and the worker-pool bulk export (§3.3). Exit criteria per spec §12: **"Ready for a real multi-locale launch."**

Sibling designs, all approved and binding here:

- [[image-marquee]] — Phase 1 (Core). `FontSet`, the ordered fallback walk, `cmap` coverage bitsets, `GlyphColor`, `AssetRef`, `OutputSink` and the CLI verbs are fixed inputs. Its Known Gaps section names two of this phase's four items.
- [[editor-shell]] — Phase 2 (WASM + shell). The worker protocol and the deliberately sequential single-worker export are fixed inputs; this phase parallelises that path rather than building beside it.
- [[inspector]] — Phase 3 (Inspector), complete.
- [[depth]] — Phase 4 (Depth), complete. Left §3.2's preview budget missed by ~7 ms, with the levers named.

## Decisions Log

<!-- Add new at bottom. Never remove. -->

| Date | Decision | Reasoning | Alternatives Considered |
|------|----------|-----------|------------------------|
| 2026-08-02 | Three of the six items §12's Phase 5 row names — **coverage checks**, **fastlane layout** and the **preflight report** — are recorded as already delivered in Phase 1 rather than re-scoped here | Verified in the source this session: `GlyphCoverage` is raised in `layout/text.rs` and surfaced by both `validate` and `fonts coverage` in §6.4's own message shape; `FsOutputSink` writes `out/{locale}/{device}/N_slug.png` mirroring `fastlane deliver`; `validate` plus `report.rs` carry the exit-code contract §5.5 asks for. The same check on Phase 4's row found two of five already shipped, and skipping it there would have produced a phase that looked twice its size | Re-open all six per §12's literal row (matches the spec's table, and the first honest question in each of the three would have been "this already works — what is left?") |
| 2026-08-02 | **§13.2 colour emoji is in scope**, folded into font management rather than left as a standalone spike | §6.3 places it under fonts and §6.1 gives the reason the section exists at all — App Store captions use emoji constantly, and the failure mode is a shipped listing full of boxes or monochrome outlines. It is the oldest unpaid item in the renderer: named as a Phase 1 spike, deferred through Phases 2, 3 and 4, and `raster/glyphs.rs` still reports `UnsupportedFeature` for a `Colr` or `Bitmap` run. "Ready for a real multi-locale launch" cannot be true while the emoji in a caption renders as an outline | Keep it a separate spike (smaller phase, and it touches `raster/` rather than anything else here — at the cost of shipping a launch-ready phase whose captions degrade silently); decide at Level 1 (defers a question already four phases old) |

| 2026-08-02 | **Colour glyphs are COLR only** — v0 and v1, walked through `ttf-parser`'s existing `colr` module. `sbix` and `CBDT` keep reporting, and SVG-in-OpenType gets an arm of its own | Noto Color Emoji's current release *is* COLRv1 at ~1.6 MB, so one paint-graph walk covers the face this phase bundles and every modern Noto build, with no new dependency. Embedded bitmaps would roughly double the component for formats the project does not ship, and SVG needs a full SVG renderer inside a crate that must stay byte-reproducible — a determinism surface not worth taking for emoji | COLR + embedded bitmaps (covers older Noto and Apple faces a user might drop in; twice the work for formats we do not ship); everything including SVG (complete, and puts `resvg` in the render path) |
| 2026-08-02 | **§13.3 resolved — fonts are fetched on demand** from a pinned release, hash-verified, by `marquee-cli` alone | It is what makes §6.4's `→ marquee fonts add noto-sans-jp` lead somewhere, which is the difference between a coverage check that helps and one that scolds. Confining the HTTP client to one provisioning verb keeps the renderer offline by construction, and verifying a pinned hash means a moved or re-cut release cannot silently change what a document renders with | Vendor subsets in the repo (no network ever; tens of MB in git and a commit per language); require the user to supply them (nothing to build, and Phase 5's exit criterion is false for anyone without a font pipeline of their own) |
| 2026-08-02 | *Found while reading.* `fonts.rs:538` classifies a face with an **SVG** table and no `COLR` as `ColorGlyphs::Colr` | Invisible today, because both arms report the same "unimplemented" — but the moment the COLR walk lands it becomes a face that renders nothing and explains nothing. Fixed as part of component 2 whichever formats are supported | Leave it until an SVG face appears (the failure is silent, and the report that would have named it is exactly what gets removed) |

| 2026-08-02 | **Sans and emoji are compiled in; everything else is fetched.** `bundled.rs` gains Noto Color Emoji (COLRv1, ~1.6 MB) beside Noto Sans; serif, mono and every CJK subset come from `fonts add` | §6.3 asks for four faces, but the rule that matters is which absence degrades *silently*. A missing serif family reports through the coverage check and names its subset; a missing emoji face renders an outline where a colour glyph belongs, which is the failure §6.3 exists to prevent — and §6.1's own example caption is "Private by design 🔒". Emoji must be present for capability 2's criterion to be true out of the box; serif and mono need only be reachable | Bundle all four per §6.3's text (~2.2 MB, and two faces most projects never reference); sans only (smallest binary and the most consistent rule — everything past the Latin default is provisioned — and emoji then degrades silently until someone runs a command) |
| 2026-08-02 | `RenderSession.exportAll` **stays** as the single-worker export path beside the pool | Confirmed with the author at Level 4. It is Phase 2's tested path and the fallback when `Worker` construction fails | Delete it and let the pool handle `size === 1` as an ordinary case (one path, one set of tests, no drift between two ways to export) |

| 2026-08-02 | Design approved at Level 4. Status set to `approved` — ready for implementation | L1–L4 all persisted, every AA–AD flow maps to at least one contract, and no contract exists without a flow behind it. Requirement-spec drift check complete: two open-question resolutions, two overrides and two scope notes written to `docs/spec.md` `## Links`. Two sibling docs need amendments when the work lands — [[image-marquee]] for the `{locale}` expansion, `GlyphColor::Svg` and the `fonts add` semantics, [[editor-shell]] for the pool beside `exportAll` | — |
| 2026-08-03 | *Implementation.* **Contract addition beyond L4:** a decoded-asset budget — `AssetCache::{with_budget, set_budget}`, `DEFAULT_DECODED_BUDGET`, `MarqueeSession::set_asset_budget`, the worker's `setAssetBudget` message — and `marquee_scene::MAX_FRAMES` made public to bound it | Flow AD warms every worker with every asset, and a screenshot decodes to ~15 MiB whatever it compressed to, so N instances multiply a cost the design priced only for the *encoded* bytes. The host is the only party that knows N, so the budget is set from outside rather than assumed inside. A const assertion ties the default to `MAX_FRAMES × the widest store size`, which is why the constant had to leave `marquee-scene` | Leave the cache unbounded (the pool's own sizing then divides a ceiling by a per-worker figure that grows without limit); cap it inside `marquee-render` (the renderer would be guessing at a number only the host can know) |
| 2026-08-03 | *Implementation.* Pool sizing is `auto` by default — `navigator.deviceMemory` when it answers, an assumed figure when it does not — and `sizing` is recorded **after** spawning | L3 named the cap a lever wanting a measurement rather than a guess; the measurement put eight workers with a full CJK set at 4.2 GiB, well past §3.3's "a few hundred MB". `docs/spec.md` §3.3 was corrected to the measured 300 MiB – 1.8 GiB after the budget landed | A fixed cap (the number that is wrong on both a 4 GiB laptop and a 64 GiB desktop) |
| 2026-08-03 | *Cross-component verification.* The compiled-in faces became **one table** — `BUNDLED_FACES` plus `bundled_face(id)` in `fs/fonts.rs` — read by both `FsFontProvider::sources` and `GET /api/fonts/{id}` | Found here, not by any per-component review: `sources` grew a second bundled face and `get_font` kept its single `face_id == BUNDLED_FACE_ID` branch, so `/api/fonts` advertised `bundled:noto-color-emoji` and serving it 404'd. The browser therefore had no emoji face at all — component 2 rendering colour in the CLI and nothing in the preview, which is constraint #3 broken across targets for exactly the documents §6.3 exists for. Proven with a test that loops the listing, so a third bundled face cannot reintroduce it | Add a second `else if` for the emoji id (restores the same decay one face later); serve every id out of `sources()` (re-reads the whole `fonts/` directory per request — N² bytes at cold start for a CJK project) |
| 2026-08-03 | *Cross-component verification.* `RegistryFonts` holds faces in **upload order** (a sequence) rather than sorted by id | The same seam, one layer on: with the emoji face finally fetchable, `BTreeMap` iteration put `bundled:noto-color-emoji` ahead of `bundled:noto-sans-regular`, and `FontSet::first` — what a caption naming no family gets — reads position 0. Fixing the 404 alone would have made every unstyled caption in the browser render as tofu. Upload order is deterministic because `/api/fonts` answers in the native driver's load order and both upload paths (`ensureFonts`, `collectUploads`) walk that list in order | Sort with a key mirroring `sources()` (writes the order down twice, in two crates, and the two decay apart); an explicit ordinal on `put` (widens the host protocol to state something the call order already says) |
| 2026-08-04 | *Review fixes, components 1–2.* **Deviation from the approved L4 contract:** `GlyphColor::Colr` carries the block's `Paint` rather than nothing | L4 wrote `Colr` as a bare variant on the reading that a colour face draws its own colour. It draws its own colour for the glyphs it has COLR entries for; everything else falls back to an outline, and those glyphs are the block's *text*. With the paint dropped at `layout/text.rs`, they inked black whatever `caption.color` said — white-on-dark, §6.1's own combination, one step from invisible. Constraint #8 requires a declared property to be effective, so the contract was wrong rather than the code | Correct the comment to say black and log the colour loss as a gap (keeps L4 literal, leaves a declared property doing nothing) |
| 2026-08-04 | *Review fixes.* `Colr`'s clip and layer stacks take a slot per push even when the push builds nothing, and a stroke that cannot reach a colour glyph reports | `ttf-parser` pops for every push it made, so an early `return` inside `push_clip`/`push_layer` made the matching pop consume the enclosing level — proven both ways before fixing. A COLR base glyph also has no outline for §8.3's stroke to trace, so the stroke silently did nothing on exactly the glyphs the comment said it covered | Keep the guards and document the desync (a known-wrong renderer); drop the depth cap (unbounded memory on a malformed graph, and fonts are untrusted per #13) |
| 2026-08-03 | *Cross-component verification.* `byte-identity.mjs` now uploads faces from `/api/fonts` and renders a caption carrying §6.1's own emoji | It uploaded assets through the real route and no fonts at all, so the WASM half ran on its built-in Noto Sans while the CLI ran on two faces — the one check standing behind constraint #2 was comparing different font sets and reporting identity. Latent until this phase, decisive from now on: a COLRv1 lock is gradient fills and layer composites, which is precisely where `tiny-skia`'s wasm32 and x86-64 SIMD paths would diverge. Falsified by disabling the upload — the WASM half then fails with "has codepoints no loaded font covers" | Upload the fonts but keep the Latin-only caption (the new render path stays uncompared across targets); leave it (the check reads as covering constraint #2 while the phase's riskiest pixels are outside it) |
| 2026-08-03 | *Cross-component verification.* The end-to-end test pinning §11's gap was **replaced** by capability 1's own criterion — two locales, per-locale screenshots, one render, different pixels — plus a missing-screenshot case | The old test and its doc comment described behaviour component 1 had removed, and passed only because its fixture used literal paths: a comment asserting a gap that is closed reads as a guarantee that it is open. Nothing at the CLI level had exercised the placeholder end to end; the missing-screenshot test is self-falsifying, since the pre-`for_locale` code would have rendered the `en-US` shots and exited clean | Leave it and add a new test beside it (two tests, one of them lying) |

## Open Questions

Carried into this design. §13.2 and §13.3 are **resolved above**; what remains:

1. ~~**§13.3 font subset distribution.**~~ **Resolved 2026-08-02** — fetch on demand from a pinned release, hash-verified, in the CLI alone.
2. ~~**§13.2 colour emoji.**~~ **Resolved 2026-08-02** — COLR v0 and v1 only; bitmaps and SVG report, each distinguishably.
3. ~~**How a locale reaches an asset path.**~~ **Resolved 2026-08-02** at Level 3, shipped 2026-08-03 — an explicit `{locale}` placeholder in the document, substituted textually and totally by `AssetRef::for_locale` at resolve time. Opt-in, so a path without one is shared by every locale.

Opened during implementation and **carried past this phase**:

4. **The two targets order file faces differently.** `FsFontProvider::sources` puts the bundled faces first and then `fonts/` sorted by *path*; the browser loads whatever `/api/fonts` listed, in that order — which agrees today because the listing *is* that order and the browser's face set is fixed at cold start. A face added to `fonts/` mid-session would append in the browser and sort into place natively, so `FontSet::first` and the fallback walk could disagree until reload. Nothing in the product adds a face mid-session yet; the day something does, this is where it breaks.

## Design: Level 1 -- Capabilities

Approved 2026-08-02.

| # | Capability | Success criterion |
|---|---|---|
| 1 | **Every locale renders its own screenshots.** §11 says shots resolve from `shots/{locale}/`; today `AssetRef` is a literal path and a second locale silently re-uses the first one's images. | Drop `shots/ja-JP/01.png` beside `shots/en-US/01.png`, add `ja-JP` to `output.locales`, and one `marquee render` produces both sets — the Japanese frames showing Japanese screenshots, with no document edit between them. |
| 2 | **A caption renders in any language the project has a font for — and its emoji render in colour.** Fonts become a managed directory that can actually be filled (§13.3), and `GlyphColor::Colr` / `Bitmap` stop reporting and start drawing (§13.2, §6.3). | `"Private by design 🔒"` renders the lock in colour, not as an outline or a box. A Japanese caption renders with a CJK face the project supplies; without one the build fails with §6.4's line naming the subset to add — and that line now leads somewhere. |
| 3 | **Bulk export uses the whole machine.** §3.3's worker pool: N independent WASM instances, each owning its module and memory, each producing whole frames, pixels returned as transferable `ArrayBuffer`s. Phase 2 built the sequential path deliberately so this extends it. | An 8-frame × 2-device × 3-locale export saturates N workers and finishes several times faster than the sequential path — and produces **byte-identical** files, because constraint #3 does not care how many workers touched them. |

**Explicitly not in Phase 5**, though §12's row and §11 name them — all four verified in the source: coverage checks (`GlyphCoverage`, surfaced by `validate` and `fonts coverage`), fastlane layout (`out/{locale}/{device}/N_slug.png`), the preflight report (`validate` + `report.rs` + exit codes), and translated-caption overflow (`CaptionOverflow`, with a test asserting silent overflow is impossible). Also out: §3.2's preview budget, ~7 ms of Phase 1 debt with its levers named in [[depth]]; and everything in Phases 6–7.

Capability 2 deliberately keeps distribution and colour rendering together: they are different work in different crates, but they share the criterion that matters — a caption in any language, with emoji, looking right — and splitting them invites shipping the half that leaves the other degrading silently, which is what §6.3 warns about.

Capability 3 is scoped to the **browser**. §3.3's worker pool is a WASM design and Phase 2's export is the path it extends; the CLI's `render` stays single-threaded, since native threads are a different mechanism and a new dependency decision.

## Design: Level 2 -- Components

Approved 2026-08-02. Clean architecture, default mode. The first phase since Phase 2 to touch all four crates plus the editor — thinly, in four places that barely know about each other.

### Components

| # | Component | Where | Layer | Owns |
|---|---|---|---|---|
| 1 | **Locale-aware assets** | `marquee-scene/src/resolve.rs` | Domain | Expanding a locale into an `AssetRef` at resolve time, so `shots/{locale}/01.png` becomes `shots/ja-JP/01.png` before anything tries to read it. The resolver already takes a `LocaleId` and already rewrites the document. |
| 2 | **Colour glyphs** | `marquee-render/src/raster/emoji.rs` (new) | Infrastructure | The COLR paint graph walked into `tiny-skia` fills. Replaces the `GlyphColor::Colr` arm that reports and inks flat black; `glyphs.rs` keeps the monochrome path and dispatches. |
| 3 | **Font provisioning** | `marquee-cli/src/fonts/` (new) | Infrastructure (driver) | What `marquee fonts add` needs to stop exiting non-zero: a pinned index of subsets, a fetch, a hash check, atomic placement in the project's `fonts/`. **In the driver, never in `marquee-render`** — the renderer stays offline by construction. |
| 4 | **Export pool** | `editor/src/lib/render/pool.ts` (new) | Application (TS) | N workers, each an independent WASM instance, fed one whole frame at a time from the export matrix. Dispatch, back-pressure, ordering; PNG bytes returned as transferable buffers. |

### Topology

```
  ┌── marquee-scene ──────────────┐        ┌── marquee-render ─────────────┐
  │  Resolver::resolve            │        │  raster/glyphs.rs             │
  │    ① {locale} → AssetRef      │        │    monochrome  ─┐             │
  └───────────────────────────────┘        │                 ├─▶ ② emoji.rs│
                                           │    Colr ────────┘  COLR walk  │
  ┌── marquee-cli ────────────────┐        └───────────────────────────────┘
  │  verbs/scaffold.rs            │
  │    fonts add ──▶ ③ fonts/     │        ┌── editor ─────────────────────┐
  │        pinned index · fetch   │        │  preview worker  (Phase 2,    │
  │        hash check · place     │        │                   untouched)  │
  └───────────────────────────────┘        │  ④ pool.ts ──▶ N export       │
                                           │                   workers     │
                                           └───────────────────────────────┘
```

The four are independent: ① is a string rewrite in the domain, ② is pixels in infrastructure, ③ is I/O in a driver, ④ is scheduling in TypeScript. None imports another. ③ is the only component that touches the network, and it sits in the driver, so §2's "never a network call to render or export" stays true — provisioning is a verb, not a render path.

### Domain model (DDD)

| Concept | Classification |
|---|---|
| The `{locale}` placeholder | **Domain vocabulary** — a schema convention about what an `AssetRef` may contain, so it belongs beside the other things `Resolver` expands. |
| A provisioned font file | **Not domain.** Bytes in a directory; `FontProvider` already abstracts where faces come from. |
| The export matrix | **Not domain, and not new.** Phase 1's `OutputTarget { locale, device, index, slug }` already names one unit of export work. |

**No domain events**, fifth phase running.

### Challenged and cut

| Candidate | Verdict |
|---|---|
| A `FontRegistry` in `marquee-render` | **Cut.** `FontSet` plus the `FontProvider` port already answer "what faces do I have"; provisioning is about getting files onto disk. |
| A shared worker pool for preview *and* export | **Cut.** §3.3 keeps the preview worker dedicated so drags never queue behind bulk work — merging them rebuilds the coupling Phase 2 wrote a comment apologising for. |
| A `LocalePath` value object | **Cut.** `AssetRef` is already a parse-validated newtype; this is one expansion rule, not a second type. |
| Parallel export in the CLI | **Cut** at Level 1. Different mechanism, new dependency. |

## Design: Level 3 -- Interactions

Approved 2026-08-02. The sibling lettering ran A–Z across Phases 1–4, so Phase 5 rolls over to AA–AD.

### Flow AA -- a locale reaches its screenshots (§11)

```
Resolver::resolve(scene, locale, device, strings)
  … existing passes: defaults cascade · @tokens · poses · named regions · % → px
  └─ NEW: every AssetRef in the document
        contains "{locale}" ?  ─▶ substitute the run's LocaleId
        otherwise             ─▶ left exactly as written
```

- **A resolve-time rewrite, not a lookup.** The document keeps `shots/{locale}/01.png`; only the `ResolvedScene` carries the substituted path. Phase 3's inspector shows what the author wrote, `apply_patch` round-trips it, and one document stays portable across locales — the point of §11.
- **Absent placeholder means unchanged**, so every existing document keeps working and a single-locale project never meets the convention.
- **A missing per-locale file reports where it always did.** `AssetSource` fails with the pointer that named it and `render` refuses to write a set when any combination errored — so a missing `ja-JP` shot fails the run instead of shipping the `en-US` one, which is what today's silent re-use does.
- **Not a semantic value** in constraint #9's sense: no control expands it on touch, so it stays out of `computed` and `meta.origins`.

### Flow AB -- a colour glyph is drawn (§13.2)

```
GlyphRun { color: GlyphColor::Colr, glyphs, … }
  └─ emoji::draw, per glyph, at that glyph's own position
       ttf-parser: face.paint(glyph_id, palette, &mut Painter)
         outline_glyph(id)      ─▶ trace into a tiny-skia path
         push_clip / pop_clip   ─▶ the clip stack raster already keeps
         push_layer(mode)       ─▶ offscreen + composite, as LayerEffect does
         paint_solid(idx,α)     ─▶ CPAL palette entry → Solid
         paint_linear/radial/sweep ─▶ the Paint variants that exist
         transform(affine)      ─▶ Affine, which exists
       unsupported composite mode ─▶ one diagnostic, then draw the layer flat
```

The walk maps onto primitives `raster/` already has, which is why this is one module rather than a rewrite. A run is painted **glyph by glyph** rather than traced into one path, because each glyph is a graph of its own. `Bitmap` and a new `Svg` keep reporting, told apart by the `fonts.rs:538` correction. Monochrome is untouched, so constraint #3 holds byte-for-byte on every document without emoji.

### Flow AC -- `marquee fonts add <subset>` (§13.3)

```
marquee fonts add noto-sans-jp
  ├─ look up the checked-in index: subset → { url, blake3, bytes }
  │     unknown subset ─▶ list what is available, exit non-zero
  ├─ already in fonts/ and hash matches ─▶ say so, exit 0, fetch nothing
  ├─ fetch over HTTPS from the pinned release
  │     no network ─▶ diagnostic naming the file and its URL, exit non-zero
  ├─ VERIFY blake3 against the index BEFORE anything is written
  │     mismatch ─▶ discard, report, exit non-zero
  └─ atomic temp + rename into <project>/fonts/, through resolve_in_root
```

The phase's only **trust boundary**, and the first since Phase 2's `/api/*`. Bytes arrive from a network and become a file the renderer loads, so: HTTPS only; the URL comes from the checked-in index and never from user input; size bounded by the index's own figure before allocation; hash checked before placement; destination through the same `resolve_in_root` choke point every other write uses. Hash-before-write is what keeps §2.7 true — a re-cut upstream release fails loudly instead of silently changing what every future render produces.

### Flow AD -- bulk export across the pool (§3.3)

```
export requested
  ├─ matrix := locales × devices × frames        (Phase 1's OutputTarget, unchanged)
  ├─ N := min(hardwareConcurrency − 1, cap, matrix.len())
  ├─ warm: each worker gets the module and EVERY asset it will need
  │     N instances, N memories — assets upload once per worker, not once
  └─ dispatch loop
        idle worker ◀── next target ── queue
        worker ──▶ PNG bytes (transferable) + target ──▶ written by the host
        worker dies ─▶ its in-flight target returns to the queue, once
                       every worker dead ─▶ fail the export, say why
        cancel ─▶ stop dispatch, terminate, report what was written

preview worker: untouched, never in the pool (§3.3)
```

Results arrive out of order and are placed by the `OutputTarget` they carry. Byte-identical output is free rather than tested-for: each frame is an independent deterministic render with no cross-frame state, and the seeded PRNG travels inside the ops. The warm step is the cost this accepts — §3.3 priced it at "a few hundred MB" for eight workers with a full CJK set, so N is capped rather than assumed free.

### Contract additions this level implies

| Addition | Owner | Sibling doc to update |
|---|---|---|
| `{locale}` expansion in `Resolver::resolve` (behaviour, no signature change) | `marquee-scene` | [[image-marquee]] |
| `GlyphColor::Svg` split out of `Colr` | `marquee-render` | [[image-marquee]] |
| `fonts/subsets.json` index + `fonts add` semantics | `marquee-cli` | [[image-marquee]] |
| `ExportPool`, replacing `RenderSession.exportAll` as the export entry point | `editor` | [[editor-shell]] |

**No domain events**, fifth phase running.

### Named, not solved

1. **N copies of the fonts.** A CJK project with eight workers is the case §3.3 accepted in principle and nobody has measured. The cap is the lever; its value wants a measurement rather than a guess.
2. **`fonts add` needs an HTTP client** — the first new `marquee-cli` dependency since `clap`. It must be blocking, `rustls`-based, and drag in no async runtime.

## Design: Level 4 -- Contracts

Approved 2026-08-02. Rust and TypeScript, each authoritative for its half. Every item traces to an AA–AD flow.

### `marquee-scene` -- the locale placeholder

```rust
impl AssetRef {
    /// The placeholder §11 defines, written literally in the document.
    pub const LOCALE_PLACEHOLDER: &'static str = "{locale}";

    /// This path with `{locale}` replaced by the run's locale. Unchanged when
    /// the path carries no placeholder, which is every document written before
    /// this convention existed.
    ///
    /// Substitution is textual and total: a path may name the locale more than
    /// once (`shots/{locale}/{locale}-01.png`) and every occurrence is replaced.
    pub fn for_locale(&self, locale: &LocaleId) -> Self;
}
```

`Resolver::resolve` keeps its signature exactly; it calls this on every `AssetRef` it passes through.

### `marquee-render` -- colour glyphs

```rust
/// Which colour mechanism a face carries. `Svg` split from `Colr` in Phase 5:
/// different tables needing different renderers, and reporting them as one hid
/// a face that would draw nothing.
pub enum ColorGlyphs { Colr, Bitmap, Svg }

pub enum GlyphColor { Monochrome(Paint), Colr, Bitmap, Svg }

// raster/emoji.rs — new
/// Paints one COLR glyph's layer graph at `origin`.
///
/// `None` when the face's graph uses something this walk cannot express; the
/// caller reports once per run rather than once per glyph.
pub(super) fn draw<S: AssetSource>(
    canvas: &mut Pixmap,
    face: &Face<'_>,
    glyph: PositionedGlyph,
    size_px: f32,
    palette: u16,
    pass: &mut Pass<'_, S>,
    transform: Transform,
) -> Option<()>;
```

The `Painter` implementation is internal to `emoji.rs` — it exists to satisfy `ttf-parser`'s trait and has no callers of its own.

### `marquee-cli` -- font provisioning

```rust
// fonts/index.rs — the checked-in manifest, compiled in like devices.json
#[derive(Deserialize)]
pub struct Subset {
    pub name: String,          // "noto-sans-jp"
    pub file: String,          // "NotoSansJP-Regular.ttf"
    pub url: String,           // pinned release asset, HTTPS
    pub blake3: String,
    pub bytes: u64,            // the allocation bound, checked before the read
}

pub struct SubsetIndex { /* opaque */ }

impl SubsetIndex {
    pub fn bundled() -> Self;                            // include_str!("subsets.json")
    pub fn get(&self, name: &str) -> Option<&Subset>;
    pub fn names(&self) -> impl Iterator<Item = &str>;   // what `add` lists on a miss
}

// fonts/provision.rs
/// Fetches `subset` into `<project>/fonts/`, or reports why it could not.
///
/// Verifies the hash **before** the file is placed, so a re-cut upstream
/// release fails loudly rather than changing what every later render produces.
pub fn provision(root: &Path, subset: &Subset, net: &dyn Fetch) -> Outcome<Provisioned>;

pub enum Provisioned { Fetched { bytes: u64 }, AlreadyPresent }

/// The one seam the network sits behind — so provisioning is testable without
/// one, and so nothing else in the CLI can reach out by accident.
pub trait Fetch {
    fn get(&self, url: &str, max_bytes: u64) -> Outcome<Vec<u8>>;
}
```

The HTTP implementation of `Fetch` is the phase's one new dependency: blocking, `rustls`-backed, no async runtime, pinned exact like every other output-affecting crate.

### `editor` -- the export pool

```ts
export interface ExportPool {
  /// Spawns workers and gives each one the module and every asset it will
  /// need. N instances means N copies — §3.3's accepted cost.
  warm(assets: AssetUpload[]): Promise<void>;

  /// Runs the whole matrix. Results are placed by the target they carry, not
  /// by the order they arrive in.
  run(request: ExportAllRequest, onProgress: (p: ExportProgress) => void): Promise<ExportSummary>;

  /// Stops dispatch and terminates. The summary reports what was written.
  cancel(): void;

  readonly size: number;      // workers actually spawned
}

export interface ExportTarget { locale: string; device: string; index: number; slug: string }

export interface ExportResult {
  target: ExportTarget;
  png: ArrayBuffer;           // transferable, zero-copy out of the worker
}

export function createExportPool(limit?: number): ExportPool;
```

`ExportAllRequest`, `ExportProgress`, `ExportSummary` and `Diagnostic` are Phase 2's, unchanged. `RenderSession.exportAll` **stays** as the single-worker path.

### Coverage check -- every AA–AD flow maps to a contract

| Flow | Contract |
|---|---|
| AA | `AssetRef::LOCALE_PLACEHOLDER`, `AssetRef::for_locale` |
| AB | `ColorGlyphs::Svg`, `GlyphColor::{Colr, Bitmap, Svg}`, `emoji::draw` |
| AC | `Subset`, `SubsetIndex`, `provision`, `Provisioned`, `Fetch` |
| AD | `ExportPool`, `createExportPool`, `ExportTarget`, `ExportResult` |

Deliberately absent: the `Painter` implementation, the worker-side message shapes (Phase 2's protocol carries them unchanged), the pool's cap constant, and the subset list itself — data, like `devices.json`.

## Design Summary

Approved 2026-08-02 at Level 4. Ready for implementation.

### Components and layer assignments

| Component | Where | Layer |
|---|---|---|
| Locale-aware assets | `crates/marquee-scene/src/resolve.rs` + `values.rs` | Domain |
| Colour glyphs | `crates/marquee-render/src/raster/emoji.rs` (new) | Infrastructure |
| Font provisioning | `crates/marquee-cli/src/fonts/` (new) | Infrastructure (driver) |
| Export pool | `editor/src/lib/render/pool.ts` (new) | Application (TS) |

Extended, not new: `bundled.rs` gains Noto Color Emoji; `fonts.rs` splits `ColorGlyphs::Svg` out of `Colr`; `glyphs.rs` dispatches instead of reporting; `scaffold.rs`'s `fonts add` gains a real implementation.

### Key contracts and interfaces

- **Domain**: `AssetRef::LOCALE_PLACEHOLDER`, `AssetRef::for_locale(&LocaleId)`; `Resolver::resolve` unchanged in signature
- **Render**: `ColorGlyphs { Colr, Bitmap, Svg }`, `GlyphColor { Monochrome, Colr, Bitmap, Svg }`, `emoji::draw`
- **CLI**: `Subset`, `SubsetIndex`, `provision(root, subset, &dyn Fetch) -> Outcome<Provisioned>`, the `Fetch` seam
- **Editor**: `ExportPool { warm, run, cancel, size }`, `createExportPool(limit?)`, `ExportTarget`, `ExportResult`

### Architectural constraints (beyond the spec's own)

- The network lives behind `Fetch`, in the driver, and nowhere else — the renderer stays offline by construction
- A subset's hash is verified **before** the file is placed, so a re-cut release fails loudly rather than changing output
- `{locale}` is expanded into the `ResolvedScene`, never into the document
- The preview worker is never part of the export pool (§3.3)
- Colour glyph output is deterministic in-crate: no system font, no platform rasterizer, same paths and paints as every other primitive
- Monochrome text is untouched, so constraint #3 holds byte-for-byte on documents without emoji

### Domain model decisions

No new aggregate, no new entity. `AssetRef` gains one expansion rule — the `{locale}` placeholder is domain vocabulary, in the same sense `@tokens` and pose presets are. A provisioned font file is bytes in a directory, not domain. The export matrix is Phase 1's `OutputTarget`, unchanged. **No domain events**, fifth phase running.

### Open questions resolved during design

- *§13.2 — how are colour glyphs rendered?* → COLR v0 and v1 only, through `ttf-parser`'s existing module. Bitmaps and SVG report, distinguishably.
- *§13.3 — how do fonts arrive?* → Fetched on demand from a pinned release, hash-verified, by the CLI alone.
- *How does a locale reach an asset path?* → An explicit `{locale}` placeholder, expanded at resolve time. Opt-in, backwards compatible.
- *What is compiled in?* → Sans and emoji; everything else is fetched, because those are the two absences that would otherwise degrade silently.
- *Does `exportAll` survive the pool?* → Yes, as the single-worker path and the fallback when `Worker` construction fails.

### Requirement spec drift check

Completed 2026-08-02 against `docs/spec.md`. Two open-question resolutions (§13.2, §13.3), two design overrides (§6.3 bundled faces, §11 placeholder convention) and two scope notes (four of §12's six Phase 5 items delivered in Phase 1; the worker pool is browser-only) written to that document's `## Links` section.

## Constraints

Spec §2/§3 constraints apply in full — see [[image-marquee]] `## Constraints` for all 14. Set at Level 1 for the ones this phase is defined by.

## Key Files

| Path | Role |
|---|---|
| `docs/spec.md` | Canonical requirement doc — §3.3, §6, §11, §12 |
| `.lattice/context/image-marquee.md` | Phase 1 blueprint — `FontSet`, coverage, assets, output sink |
| `.lattice/context/editor-shell.md` | Phase 2 blueprint — worker protocol, sequential export |
| `.lattice/context/scale.md` | This context anchor doc |

### Written this phase

| Path | Component | Layer |
|---|---|---|
| `crates/marquee-scene/src/values.rs` | ① `AssetRef::LOCALE_PLACEHOLDER`, `for_locale` | Domain |
| `crates/marquee-scene/src/resolve.rs` | ① `localize_frame` / `localize_sheet` / `localize_background`, called on every `AssetRef` the resolver passes | Domain |
| `crates/marquee-render/src/raster/emoji.rs` | ② the COLR paint graph walked into `tiny-skia` — outlines in font units, one placement transform at fill time | Infrastructure |
| `crates/marquee-render/src/raster/glyphs.rs` | ② dispatches to `emoji::draw` instead of reporting | Infrastructure |
| `crates/marquee-render/src/fonts.rs` | ② `ColorGlyphs::Svg` split out of `Colr` | Application |
| `crates/marquee-render/fonts/NotoColorEmoji-COLRv1.ttf` | ② the bundled face (4.76 MB, no-flags build), with its OFL | — |
| `crates/marquee-cli/src/fonts/{mod,index,provision}.rs` | ③ the `Fetch` seam, the pinned index, hash-before-place | Infrastructure (driver) |
| `crates/marquee-cli/fonts/subsets.json` | ③ the checked-in manifest — data, like `devices.json` | — |
| `crates/marquee-cli/src/bin/index-subsets.rs` | ③ regenerates the manifest; parses each candidate before recording its hash | Tooling |
| `crates/marquee-cli/src/fs/fonts.rs` | ③ `BUNDLED_FACES` / `bundled_face` — the one table both the listing and `/api/fonts/{id}` read | Infrastructure (driver) |
| `editor/src/lib/render/pool.ts` | ④ N workers, dispatch, back-pressure, requeue-once, automatic sizing | Application (TS) |
| `crates/marquee-render/src/assets.rs` | ④'s budget — `AssetCache` with an evictable decoded half | Infrastructure |
| `crates/marquee-wasm/src/registry.rs` | ④'s seam — faces held in the order the host listed them | Infrastructure |
