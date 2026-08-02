//! The canvases the worker owns.
//!
//! Preview pixels never cross back to the main thread. The worker holds an
//! `OffscreenCanvas` per visible frame, transferred once at startup, and a
//! finished pixmap is written straight into it — no transfer, no
//! `putImageData` on the main thread, nothing competing with the UI.
//!
//! The consequence is that the worker owns surface sizing too: a device-class
//! or frame-count change has to arrive as an explicit `resize_surface`.

use std::collections::BTreeMap;

use tiny_skia::Pixmap;
use wasm_bindgen::{Clamped, JsCast};
use web_sys::{ImageData, OffscreenCanvas, OffscreenCanvasRenderingContext2d};

use crate::protocol::HostError;
use crate::session::Painter;

/// Every surface this worker paints, by the id the host registered it under.
#[derive(Default)]
pub struct Surfaces {
    canvases: BTreeMap<u32, OffscreenCanvas>,
}

impl Surfaces {
    pub fn register(&mut self, id: u32, canvas: OffscreenCanvas) {
        self.canvases.insert(id, canvas);
    }

    /// Forgets a surface whose slot is gone.
    ///
    /// Without this the registry only grows: `transferControlToOffscreen` works
    /// once per element, so every frame a host deletes, duplicates or remounts
    /// arrives as a *new* canvas under a new id, and the one it replaced would
    /// be held — with its pixel buffer — for the life of the worker.
    ///
    /// Releasing an id nobody registered is not an error. The host has one
    /// canvas per slot and a slot that never painted has nothing to release,
    /// so refusing here would make teardown order something callers have to
    /// get right.
    pub fn release(&mut self, id: u32) {
        self.canvases.remove(&id);
    }

    pub fn resize(&mut self, id: u32, width: u32, height: u32) -> Result<(), HostError> {
        let canvas = self.canvases.get(&id).ok_or_else(|| HostError::unknown_surface(id))?;
        canvas.set_width(width);
        canvas.set_height(height);
        Ok(())
    }

    fn put(&self, id: u32, pixmap: &Pixmap) -> Result<(), HostError> {
        let canvas = self.canvases.get(&id).ok_or_else(|| HostError::unknown_surface(id))?;
        let context = context_of(canvas)?;

        let mut straight = demultiplied(pixmap);
        let image = ImageData::new_with_u8_clamped_array_and_sh(
            Clamped(&mut straight),
            pixmap.width(),
            pixmap.height(),
        )
        .map_err(|error| HostError::surface_unavailable(described(error)))?;

        context
            .put_image_data(&image, 0.0, 0.0)
            .map_err(|error| HostError::surface_unavailable(described(error)))
    }
}

impl Painter for Surfaces {
    /// Moves one finished frame onto its surface. What to do when it will not
    /// go is [`crate::session::deliver`]'s decision, not this one's.
    fn paint(&self, surface: u32, pixmap: &Pixmap) -> Result<(), HostError> {
        self.put(surface, pixmap)
    }
}

/// `ImageData` is straight RGBA; a `Pixmap` is premultiplied.
///
/// Undoing the multiply rather than handing the canvas premultiplied bytes is
/// what keeps a half-transparent caption shadow at the strength it was drawn —
/// the same rule the PNG encoder follows for the opposite reason.
fn demultiplied(pixmap: &Pixmap) -> Vec<u8> {
    let mut straight = Vec::with_capacity(pixmap.pixels().len() * 4);
    for pixel in pixmap.pixels() {
        let color = pixel.demultiply();
        straight.extend_from_slice(&[color.red(), color.green(), color.blue(), color.alpha()]);
    }
    straight
}

fn context_of(canvas: &OffscreenCanvas) -> Result<OffscreenCanvasRenderingContext2d, HostError> {
    canvas
        .get_context("2d")
        .map_err(|error| HostError::surface_unavailable(described(error)))?
        .ok_or_else(|| HostError::surface_unavailable("the canvas has no 2d context"))?
        .dyn_into::<OffscreenCanvasRenderingContext2d>()
        .map_err(|_| HostError::surface_unavailable("the 2d context is not the expected type"))
}

/// Whatever the browser said, as text. A `JsValue` carries no `Display`, and a
/// host error whose message is "an error occurred" helps nobody.
fn described(error: wasm_bindgen::JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}
