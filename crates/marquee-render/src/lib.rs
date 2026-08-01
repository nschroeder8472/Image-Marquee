//! The renderer crate — one codebase, two targets (§2.1).
//!
//! `layout/` is the application layer: it turns a `ResolvedScene` into a
//! plain-data `DrawList` and touches no pixels. `raster/` and `encode` are
//! infrastructure: they execute a `DrawList` and write compliant PNGs, and may
//! import the IR only — never `ResolvedScene`, never `Scene`.
//!
//! Layer 2 of the implementation plan: ports, the IR, fonts, assets and layout.
//! `raster/` and `encode` are layer 3.

pub mod assets;
pub mod fonts;
pub mod layout;
pub mod ports;

#[cfg(test)]
mod test_fonts;

pub use assets::{AssetCache, AssetId, AssetMeta, Bitmap, ColorSpace};
pub use fonts::{
    ClusterFont, ColorGlyphs, FaceMetrics, FontFaceInfo, FontId, FontSet, GlyphId, PositionedGlyph,
    ShapedRun, Shaper, TextRun,
};
pub use layout::ir::{
    Affine, BlendMode, ColorStop, DrawList, DrawOp, FrameDrawList, GlyphColor, GlyphRun,
    GlyphStroke, ImageAdjust, LayerEffect, MeshCell, Paint, PathData, Quad, SheetGeometry,
};
pub use ports::{AssetSource, FontProvider, FontRequest, OutputSink, OutputTarget};
