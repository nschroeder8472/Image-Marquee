//! What crosses the WASM boundary.
//!
//! Field names are serde defaults, so a TypeScript type generated from the
//! schema and a protocol envelope hand-written beside it spell the same field
//! the same way. Renaming half the boundary to camelCase would put `fix_hint`
//! and `sceneJson` in one object.
//!
//! The error channel is narrow on purpose. `Err` means *the host called us
//! wrong*; a broken scene always comes back as `Ok` carrying diagnostics, so a
//! mid-edit document or a partially broken AI draft still previews
//! (constraint #13).

use std::collections::BTreeMap;

use marquee_scene::{
    ConcreteValue, DeviceId, Diagnostic, JsonPointer, LocaleId, Provenance, Quad, Rect, SizePx,
    Suggestion,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize)]
pub struct PreviewRequest {
    pub scene_json: String,
    /// §3.2's preview runs at 0.25; an export at 1.0 goes through
    /// [`ExportRequest`] instead.
    pub scale: f32,
    /// Frame indices the host wants repainted — its dirty set, not the whole
    /// sheet. Bounding work per call is what buys 60 fps when a WASM call
    /// cannot be preempted.
    pub frames: Vec<usize>,
    pub device: DeviceId,
    pub locale: LocaleId,
    /// Frame index → the surface registered for it.
    pub surfaces: Vec<(usize, u32)>,
    pub seq: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PreviewResponse {
    pub seq: u32,
    /// Which frames actually reached a surface. Pixels never cross — this is
    /// the acknowledgment.
    pub painted: Vec<usize>,
    pub diagnostics: Vec<Diagnostic>,
    /// Sheet-space bounds of every selectable element, keyed by the JSON
    /// Pointer addressing it. The main thread owns no bitmap and no layout, so
    /// hit-testing and snapping read these.
    pub bounds: BTreeMap<String, Rect>,
    /// The true corners of the elements that are *turned*, keyed as `bounds` is.
    ///
    /// Always present, often empty — an absent field and "nothing on this sheet
    /// is turned" must not be the same value, or a stale worker reads as a flat
    /// document. Since Phase 4 the rectangle above has described something that
    /// is no longer a rectangle, and the host owns no layout to work it out.
    pub outlines: BTreeMap<String, Quad>,
    /// What layout worked out, chiefly `autoFit` sizes. Feeds §8.2's
    /// expansion-on-touch without a second round trip.
    pub computed: BTreeMap<String, ConcreteValue>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ExportRequest {
    pub scene_json: String,
    pub device: DeviceId,
    pub locale: LocaleId,
    pub frame: usize,
    pub seq: u32,
    /// Encode a review-page thumbnail from this frame's pixmap while it exists.
    ///
    /// Per frame rather than per run because that is what an export *is* here:
    /// the host drives one frame per call across a worker pool, so there is no
    /// single response the finished page could ride on. The host collects the
    /// thumbnails and asks for the page once at the end.
    #[serde(default)]
    pub contact_sheet: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportResponse {
    pub seq: u32,
    pub frame: usize,
    /// This frame's resolved caption, which the host names the file after.
    ///
    /// Only the renderer knows it: the text may come from a string table or
    /// cascade from `defaults`, and working it out in the host would be the
    /// second implementation of resolution the whole boundary exists to
    /// prevent. Same value the CLI names its files from.
    pub slug: String,
    /// From `encode::png`, never a canvas encode: a canvas would produce a
    /// different file from the CLI's and would skip §5.5's alpha-flatten and
    /// sRGB guarantees.
    pub png: Vec<u8>,
    /// A `contact::THUMB_SCALE` PNG of the same pixmap, when the request asked
    /// for one. Encoded here rather than downscaled in the host, so the browser
    /// and the CLI put the same picture on the same page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<Vec<u8>>,
    /// What the store requires for this device class, so the host can report a
    /// frame that came out off-size without a second catalog lookup.
    pub declared: SizePx,
    pub actual: SizePx,
    pub diagnostics: Vec<Diagnostic>,
}

/// One starting point, as the gallery lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TemplateInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    /// SPDX identifier — `CC0-1.0` for everything bundled (§13.5). Carried to
    /// the picker rather than left in a file, so someone choosing a template
    /// can see what they are allowed to do with it.
    pub license: String,
    pub frames: usize,
}

/// A template wired to the project, with what became of its locks.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AppliedResponse {
    /// The document to commit, as one undoable `replaceDocument`.
    pub scene_json: String,
    pub locks_kept: Vec<JsonPointer>,
    /// Locks whose paths the new document has no room for — a shorter template
    /// applied over a longer project. Shown before the swap commits, because a
    /// lock that vanishes silently is worse than a swap that asks first.
    pub locks_dropped: Vec<JsonPointer>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PaletteResponse {
    pub suggestion: Suggestion,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ValidateResponse {
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExpandResponse {
    pub value: ConcreteValue,
    pub provenance: Provenance,
}

/// Host-level failure only. A scene problem is never one of these.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HostError {
    pub kind: HostErrorKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostErrorKind {
    /// A request that does not deserialize, a hash that does not match its
    /// bytes, a frame index outside the sheet.
    MalformedRequest,
    /// A surface id no `register_surface` ever handed out.
    UnknownSurface,
    /// The browser refused a canvas context, or an `ImageData` would not
    /// construct — the host's side of the boundary failed, not ours.
    SurfaceUnavailable,
}

impl HostError {
    pub fn malformed(message: impl Into<String>) -> Self {
        Self { kind: HostErrorKind::MalformedRequest, message: message.into() }
    }

    pub fn unknown_surface(id: u32) -> Self {
        Self {
            kind: HostErrorKind::UnknownSurface,
            message: format!("surface {id} was never registered"),
        }
    }

    /// A frame the host asked to paint without saying where.
    pub fn unknown_surface_for(frame: usize) -> Self {
        Self {
            kind: HostErrorKind::UnknownSurface,
            message: format!("frame {frame} was asked for with no surface bound to it"),
        }
    }

    pub fn surface_unavailable(message: impl Into<String>) -> Self {
        Self { kind: HostErrorKind::SurfaceUnavailable, message: message.into() }
    }
}
