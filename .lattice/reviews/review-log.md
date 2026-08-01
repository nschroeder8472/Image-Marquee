# Review Log

## 2026-08-01 — marquee-cli, the driver (Phase 1, layer 4 of 4)
- **Scope**: 13 new files in `marquee-cli` plus `marquee-render::bundled`; presentation and infrastructure, the whole layer a trust boundary
- **Atoms**: clean-code, architecture, secure-coding, test-quality (no domain files, so DDD not loaded)
- **Result**: 0 critical, 4 warning, 8 suggestion
- **Key findings**: a typo'd `--devices` silently produced an empty plan, wrote nothing and exited 0 — verified, and the verb exists to gate CI; the symlink-escape test passed vacuously on Windows because `symlink_dir` needs privilege, so the one case lexical checks cannot catch had never run here; `attributed()` stamped `/output/{locale}/{device}`, which is not a pointer into the document — a recurrence of layer 1's §9.2 finding, one layer up; `fonts list` discarded the diagnostics that would name an unparseable font
- **Strengths**: the path choke point held under attack — component-wise `starts_with`, nearest-existing-ancestor resolution so export paths work before they exist, and every document-supplied path routed through it including the constant `fonts/`. The end-to-end file earned itself immediately, catching `render` writing a full six-image set built on placeholder screenshots
- **Resolution**: all 12 fixed same day, suite 442 → 444 green. An empty plan is now an error and unparseable `--devices`/`--locales` values are reported (verified: exit 1 where it was 0); the link test uses a Windows junction so it actually runs (6.96 s, was 0.00 s); `attributed()` puts the combination in the message and stamps `/output`, restoring §9.2; `fonts list` reports what it cannot parse; fonts are provisioned once per run rather than per locale × device; the atomic-write temporary carries the pid; `fonts add` exits 3 rather than 1

## 2026-08-01 — marquee-render raster + encode (Phase 1, layer 3 of 4)
- **Scope**: 8 new files (~2,100 lines), 4 modified, 1 moved; infrastructure plus application-layer touches in `fonts.rs`/`layout/`
- **Atoms**: clean-code, architecture, secure-coding, test-quality (no domain files, so DDD not loaded)
- **Result**: 1 critical, 8 warning, 6 suggestion
- **Key findings**: `raster/glyphs.rs` traced outlines *before* raising the colour-glyph diagnostic, so a bitmap-only emoji face — the case the §13.2 branch exists for — rendered nothing and reported nothing, and the test passed because its fixture had outlines; layer groups rendered into a frame-sized pixmap, clipping a shadow's caster away before its own offset or blur could carry it in; `PatternKind::Dots` ignored `angle` behind a comment claiming a rotated lattice is indistinguishable; `Outliner::outline` reintroduced the bare `FontId` index layer 2's review had replaced with a named accessor
- **Strengths**: the IR boundary held under its first second consumer — `raster/` imports `layout::ir` and nothing else, and the one legitimate violation (both layers needing the seeded PRNG) was resolved by moving the utility above both rather than by relaxing the rule
- **Resolution**: all 15 fixed same day, suite 336 → 349 green. Correct compositing cost 3× (270 → 811 ms per frame), bought back by computing wide blurs on a power-of-two reduced copy (→ 278 ms; preview 44.4 → 18.9 ms against §3.2's 16.7 ms). A golden PNG now enforces constraint #3, sub-box sigmas convolve a real kernel so previews stop dropping small shadows, `Layer` nesting is bounded at 24, and `tiny-skia`/`png` are patch-pinned like every other output-affecting dependency

## 2026-07-31 — marquee-render application layer (Phase 1, layer 2 of 4)
- **Scope**: 13 new files (~5,000 lines) plus 6 domain files touched; application, in-crate infrastructure, ports, domain, tests
- **Atoms**: clean-code, architecture, domain-driven-design, secure-coding, test-quality
- **Result**: 0 critical, 5 warning, 6 suggestion
- **Key findings**: `balance: true` costs **48.7 ms per 3-frame sheet** (measured, release) against §3.2's 16.7 ms budget — nested bisection over line breaking, with a `rustybuzz::Face` re-parse inside every `shape()`; `device.rs:89,101` percentage `bezelWidth`/`cornerRadius` resolve in slot space then get multiplied by the catalog-space fit factor, so a `"2%"` override is scaled twice; `fonts.rs:474` a face that fails to re-parse returns an empty run, so a caption vanishes with no diagnostic
- **Strengths**: the IR's `PartialEq` paid off immediately — determinism, slicing and span behaviour are all asserted without a rasterizer, and the end-to-end test on §7's own document caught a layer-1 defect that 122 unit tests and a full review had missed
- **Resolution**: all 5 warnings fixed same day, 3 regression tests added, suite 275 → 278 green. `FontSet::shaper()` holds parsed faces for a pass and a `Measurer` memoizes candidate widths (48.7 ms → **11.1 ms** with balance, 3.8 → 1.5 ms without); bezel and radius percentages now resolve in device space; `PositionedGlyph` moved to `fonts` so the IR is depended on rather than mutual; unshapeable faces are rejected at `add_face`, where a diagnostic channel exists; one `face()` accessor names the foreign-`FontId` case instead of five silent index panics. Suggestions carried to layer 3

## 2026-07-31 — marquee-scene domain layer (Phase 1, layer 1 of 4)
- **Scope**: 12 files, ~2,600 lines; domain layer only (`crates/marquee-scene`), tests included
- **Atoms**: clean-code, architecture, domain-driven-design, secure-coding, test-quality
- **Result**: 1 critical, 6 warning, 6 suggestion
- **Key findings**: `patch.rs:202` a lock covering the whole patch target returns `Value::Null`, which merge-patch reads as delete — verified to destroy the frame and fail the re-parse, and the branch is untested; `resolve.rs:160,163` deserialize failures discard the error and can return a failed `Outcome` with zero diagnostics; `devices.rs:153` diagnostic `path` is not a JSON Pointer into the document, breaking the §9.2 contract
- **Strengths**: the schema-walking unknown-key collector and the shared merge implementation both target the same decay mode — checks that silently stop covering the schema — and `tests/spec_example.rs` pins the contract to §7's own document
- **Follow-up**: `AssetRef` deliberately permits traversal; containment is layer 4's `resolve_in_root` and is now a hard requirement there
- **Resolution**: all 13 fixed same day with 10 regression tests; suite 121 → 130 green. `strip_locked` now yields an empty object (no-op) rather than `Value::Null`; typed-conversion failures carry an `InvalidValue` diagnostic with the path; `MissingStoreSize` and `ConflictingFields` codes added; `parse_value` removes the patch path's string round trip; `SchemaWalker` borrows its definitions
