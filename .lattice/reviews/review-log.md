# Review Log

## 2026-07-31 — marquee-scene domain layer (Phase 1, layer 1 of 4)
- **Scope**: 12 files, ~2,600 lines; domain layer only (`crates/marquee-scene`), tests included
- **Atoms**: clean-code, architecture, domain-driven-design, secure-coding, test-quality
- **Result**: 1 critical, 6 warning, 6 suggestion
- **Key findings**: `patch.rs:202` a lock covering the whole patch target returns `Value::Null`, which merge-patch reads as delete — verified to destroy the frame and fail the re-parse, and the branch is untested; `resolve.rs:160,163` deserialize failures discard the error and can return a failed `Outcome` with zero diagnostics; `devices.rs:153` diagnostic `path` is not a JSON Pointer into the document, breaking the §9.2 contract
- **Strengths**: the schema-walking unknown-key collector and the shared merge implementation both target the same decay mode — checks that silently stop covering the schema — and `tests/spec_example.rs` pins the contract to §7's own document
- **Follow-up**: `AssetRef` deliberately permits traversal; containment is layer 4's `resolve_in_root` and is now a hard requirement there
- **Resolution**: all 13 fixed same day with 10 regression tests; suite 121 → 130 green. `strip_locked` now yields an empty object (no-op) rather than `Value::Null`; typed-conversion failures carry an `InvalidValue` diagnostic with the path; `MissingStoreSize` and `ConflictingFields` codes added; `parse_value` removes the patch path's string round trip; `SchemaWalker` borrows its definitions
