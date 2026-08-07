//! The `wasm_bindgen` surface: one `MarqueeSession` per worker.
//!
//! Deliberately thin. Every decision lives in [`MarqueeCore`]; this translates
//! `JsValue`s and moves finished pixels onto canvases, so that the part of the
//! driver worth testing is the part `cargo test` can reach.
//!
//! Requests and responses cross as plain structures via `serde-wasm-bindgen`,
//! typed on the JavaScript side by the hand-written worker protocol. The
//! parameters are `JsValue` rather than the protocol types because a bindgen
//! signature cannot name a serde type — the conversion is one line and it
//! happens here, once per call.

use std::sync::Arc;

use serde::Serialize;
use wasm_bindgen::prelude::*;
use web_sys::OffscreenCanvas;

use marquee_render::contact;
use marquee_scene::AssetRef;

use crate::protocol::{ExportRequest, HostError, PreviewRequest};
use crate::session::{MarqueeCore, deliver};
use crate::surfaces::Surfaces;

#[wasm_bindgen]
pub struct MarqueeSession {
    core: MarqueeCore,
    surfaces: Surfaces,
}

#[wasm_bindgen]
impl MarqueeSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        // A panic inside a worker otherwise surfaces as `unreachable executed`
        // with no stack, which is the least debuggable failure in the product.
        console_error_panic_hook::set_once();
        Self { core: MarqueeCore::new(), surfaces: Surfaces::default() }
    }

    pub fn put_asset(&mut self, path: &str, hash: &str, bytes: Box<[u8]>) -> Result<(), JsValue> {
        self.core.put_asset(path, hash, Arc::from(bytes)).map_err(reported)
    }

    /// A path now points at bytes already held under `hash` — the re-drop of a
    /// file this worker has seen.
    pub fn map_asset(&mut self, path: &str, hash: &str) -> Result<(), JsValue> {
        self.core.map_asset(path, hash).map_err(reported)
    }

    pub fn has_asset(&self, hash: &str) -> bool {
        self.core.has_asset(hash)
    }

    pub fn put_font(&mut self, face_id: &str, bytes: Box<[u8]>) {
        self.core.put_font(face_id, Arc::from(bytes));
    }

    pub fn has_font(&self, face_id: &str) -> bool {
        self.core.has_font(face_id)
    }

    /// How much decoded RGBA this instance may retain, in bytes.
    ///
    /// `u32` rather than `usize`: this is a `wasm32` target either way, and a
    /// number crossing from JavaScript wants a width the boundary agrees on.
    pub fn set_asset_budget(&mut self, bytes: u32) {
        self.core.set_asset_budget(bytes as usize);
    }

    /// `strings/{locale}.json`, as the host read it. Without it a `key` lookup
    /// resolves to nothing in the browser and to text in the CLI.
    pub fn put_strings(&mut self, locale: &str, table_json: &str) -> Result<(), JsValue> {
        self.core.put_strings(locale, table_json).map_err(reported)
    }

    pub fn register_surface(&mut self, surface_id: u32, canvas: OffscreenCanvas) {
        self.surfaces.register(surface_id, canvas);
    }

    pub fn resize_surface(&mut self, surface_id: u32, w: u32, h: u32) -> Result<(), JsValue> {
        self.surfaces.resize(surface_id, w, h).map_err(reported)
    }

    /// The slot this surface belonged to is gone. See [`Surfaces::release`].
    pub fn release_surface(&mut self, surface_id: u32) {
        self.surfaces.release(surface_id);
    }

    /// Paints directly into registered surfaces. Pixels never leave the worker;
    /// the response is an acknowledgment plus everything the main thread needs
    /// that is not a pixel.
    ///
    /// A surface that will not take its frame does not fail the call while
    /// others did take theirs. `painted` then means what it says — the frames
    /// that reached a surface — and the diagnostics from a render that mostly
    /// worked still arrive, instead of leaking away at an early return the way
    /// constraint #13 exists to prevent. Only a preview where *nothing* could
    /// be painted is the host having called us wrong.
    pub fn render_preview(&mut self, request: JsValue) -> Result<JsValue, JsValue> {
        let request: PreviewRequest = serde_wasm_bindgen::from_value(request)
            .map_err(|error| reported(HostError::malformed(error.to_string())))?;

        let mut preview = self.core.preview(&request).map_err(reported)?;

        match deliver(&mut preview, &self.surfaces) {
            Some(error) if preview.response.painted.is_empty() => Err(reported(error)),
            _ => encoded(&preview.response),
        }
    }

    /// Returns PNG bytes from `encode::png` — never a canvas encode, which
    /// would produce a different file from the CLI's.
    pub fn render_export(&mut self, request: JsValue) -> Result<JsValue, JsValue> {
        let request: ExportRequest = serde_wasm_bindgen::from_value(request)
            .map_err(|error| reported(HostError::malformed(error.to_string())))?;

        encoded(&self.core.export(&request).map_err(reported)?)
    }

    pub fn validate(&mut self, scene_json: &str) -> Result<JsValue, JsValue> {
        encoded(&self.core.validate(scene_json))
    }

    /// The bundled starting points, compiled in like the device catalog — no
    /// upload, no round trip to the server.
    pub fn templates(&self) -> Result<JsValue, JsValue> {
        encoded(&self.core.templates())
    }

    /// One template wired to this project's screenshots.
    ///
    /// `current_scene_json` is what keeps §8.5's locked properties alive across
    /// the swap; pass `undefined` for a project with no document yet.
    pub fn apply_template(
        &self,
        id: &str,
        screenshots: Vec<String>,
        current_scene_json: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let screenshots = screenshots
            .iter()
            .map(|path| {
                AssetRef::new(path.clone())
                    .map_err(|_| reported(HostError::malformed(format!("'{path}' is not a path"))))
            })
            .collect::<Result<Vec<_>, _>>()?;

        let applied = self
            .core
            .apply_template(id, &screenshots, current_scene_json.as_deref())
            .map_err(reported)?;
        encoded(&applied)
    }

    /// A palette read off a screenshot the host has already uploaded.
    pub fn suggest_palette(&mut self, asset: &str) -> Result<JsValue, JsValue> {
        let asset = AssetRef::new(asset)
            .map_err(|_| reported(HostError::malformed(format!("'{asset}' is not a path"))))?;

        encoded(&self.core.suggest_palette(&asset).map_err(reported)?)
    }

    /// The review page, from rows the host collected across its export run.
    ///
    /// A whole run rather than a frame, because an export is driven one frame
    /// at a time across a worker pool — there is no single response the
    /// finished page could have ridden on.
    pub fn contact_sheet(&self, entries: JsValue) -> Result<String, JsValue> {
        let entries: Vec<contact::Entry> = serde_wasm_bindgen::from_value(entries)
            .map_err(|error| reported(HostError::malformed(error.to_string())))?;

        Ok(self.core.contact_sheet(&entries))
    }

    /// Parity with `/api/schema`, so the drawer's autocomplete works offline.
    pub fn schema(&self) -> String {
        self.core.schema()
    }

    /// The fallback for paths layout never computed. The hot path reads
    /// `PreviewResponse.computed` instead.
    pub fn expand_at(&mut self, scene_json: &str, path: &str) -> Result<JsValue, JsValue> {
        encoded(&self.core.expand_at(scene_json, path).map_err(reported)?)
    }
}

impl Default for MarqueeSession {
    fn default() -> Self {
        Self::new()
    }
}

/// A host error crosses as the same structure the protocol describes, not as a
/// string — the worker forwards it to the main thread as `hostError`.
fn reported(error: HostError) -> JsValue {
    serde_wasm_bindgen::to_value(&error)
        .unwrap_or_else(|_| JsValue::from_str("the host error could not be serialized"))
}

/// Encodes a response for JavaScript, with **maps as plain objects**.
///
/// `serde_wasm_bindgen`'s default turns a `BTreeMap` into a JS `Map`, and every
/// consumer on the other side — the generated TypeScript included — declares
/// `Record<string, T>` and reaches for it with `obj[key]` and `Object.entries`.
/// Both come back empty against a `Map`, silently: `bounds` and `computed`
/// crossed the boundary intact and read as nothing, so hit-testing found no
/// elements and §8.2's expansion fell through to a round trip every time.
///
/// The schema says these are objects. This makes the wire agree with it.
fn encoded<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    let serializer = serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true);
    value.serialize(&serializer).map_err(|error| {
        reported(HostError::surface_unavailable(format!("the response would not serialize: {error}")))
    })
}
