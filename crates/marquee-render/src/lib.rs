//! The renderer crate — one codebase, two targets (§2.1).
//!
//! `layout/` is the application layer: it turns a `ResolvedScene` into a
//! plain-data `DrawList` and touches no pixels. `raster/` and `encode` are
//! infrastructure: they execute a `DrawList` and write compliant PNGs, and may
//! import the IR only — never `ResolvedScene`, never `Scene`.
//!
//! Layers 1–3 of the implementation plan: ports, the IR, fonts, assets, layout,
//! and the rasterizer and encoder that turn a `DrawList` into a submittable PNG.

pub mod analyze;
pub mod assets;
pub mod bundled;
pub mod contact;
pub mod encode;
pub mod fonts;
pub mod layout;
pub mod ports;
pub mod prng;
pub mod raster;

#[cfg(test)]
mod test_fonts;

pub use analyze::{Analysis, analyze};
pub use assets::{AssetCache, AssetId, AssetMeta, Bitmap, ColorSpace};
pub use fonts::{
    ClusterFont, ColorGlyphs, FaceMetrics, FontFaceInfo, FontId, FontSet, GlyphId, Outliner,
    PositionedGlyph, ShapedRun, Shaper, TextRun,
};
pub use layout::ir::{
    Affine, BlendMode, ColorStop, DrawList, DrawOp, FrameDrawList, GlyphColor, GlyphRun,
    GlyphStroke, ImageAdjust, LayerEffect, MeshCell, Paint, PathData, Quad, SheetGeometry,
};
pub use ports::{
    AssetSource, FontProvider, FontRequest, OutputSink, OutputTarget, font_request, provision,
};
pub use raster::render;
