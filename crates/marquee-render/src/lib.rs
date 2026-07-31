//! The renderer crate — one codebase, two targets (§2.1).
//!
//! `layout/` is the application layer: it turns a `ResolvedScene` into a
//! plain-data `DrawList` and touches no pixels. `raster/` and `encode` are
//! infrastructure: they execute a `DrawList` and write compliant PNGs, and may
//! import the IR only — never `ResolvedScene`, never `Scene`.
//!
//! Layer 2 of the implementation plan. Not yet written.
