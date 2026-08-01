# Review Log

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
