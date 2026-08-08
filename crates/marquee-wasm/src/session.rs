//! The driver's whole behaviour, minus the canvas.
//!
//! Plain Rust on purpose. The only thing that genuinely needs a browser is
//! moving finished pixels into an `OffscreenCanvas`, so that is all the
//! bindgen shim does — everything a preview or an export actually decides
//! happens here, where `cargo test` can reach it.
//!
//! This composes the Phase 1 pipeline and adds nothing to it: parse, validate,
//! resolve, lay out, slice, raster, encode, in that order and no other.

use std::collections::BTreeMap;
use std::sync::Arc;

use marquee_render::layout::{self, LaidOutSheet};
use marquee_render::ports::{FontProvider, FontRequest, font_request};
use marquee_render::{AssetCache, FontSet, analyze, contact, encode, raster};
use marquee_scene::{
    AssetRef, ComplianceProfile, DeviceCatalog, DeviceId, Diagnostic, JsonPointer, LocaleId,
    Outcome, Resolver, Scene, SizePx, StringKey, StringTable, TemplateCatalog, TemplateId,
    check_compliance, palette, parse_scene,
};
use tiny_skia::Pixmap;

use crate::protocol::{
    AppliedResponse, ExpandResponse, ExportRequest, ExportResponse, HostError, PaletteResponse,
    PreviewRequest, PreviewResponse, TemplateInfo, ValidateResponse,
};
use crate::registry::{RegistryAssets, RegistryFonts, cached};

/// An export is 1×, always. A preview's scale is the host's to choose; an
/// export's is the store's.
const EXPORT_SCALE: f32 = 1.0;

/// What `validate` checks a document against when it declares no locales.
/// Mirrors the CLI, which names the same tag for the same reason: the export
/// path is `out/{locale}/…`, so some tag has to stand in.
const DEFAULT_LOCALE: &str = "en-US";

/// One project, held for the life of a worker.
pub struct MarqueeCore {
    uploads: RegistryAssets,
    assets: AssetCache<RegistryAssets>,
    provider: RegistryFonts,
    faces: Provisioned,
    /// `strings/{locale}.json`, uploaded per locale by the host.
    ///
    /// Not on the approved L4 surface. Without it the browser resolves every
    /// `key` lookup to nothing while the CLI resolves it to text, and
    /// capability 5's byte-identical criterion would hold only for projects
    /// with no string table at all.
    strings: BTreeMap<LocaleId, StringTable>,
    catalog: DeviceCatalog,
}

/// The parsed faces, kept between calls.
///
/// Provisioning re-parses every face and a preview runs on every slider tick —
/// Phase 1 measured re-parsing as half the cost of a sheet. `request` is the
/// key because a document that changes its fallbacks needs a different set, and
/// the diagnostics are held alongside so a cache hit cannot silently drop the
/// font warnings the miss reported.
#[derive(Default)]
struct Provisioned {
    request: Option<FontRequest>,
    fonts: FontSet,
    diagnostics: Vec<Diagnostic>,
}

/// A laid-out sheet, plus what the export path names its files after.
///
/// The captions are taken here rather than handed out as a whole
/// `ResolvedScene`: a file name is the only thing the host needs from one, and
/// it is the one thing the host cannot work out for itself.
struct Laid {
    sheet: LaidOutSheet,
    captions: Vec<String>,
}

/// One frame's finished pixels and the surface they belong on.
pub struct PaintedFrame {
    pub frame: usize,
    pub surface: u32,
    pub pixmap: Pixmap,
}

/// What a preview produced: pixels for the shim to move, and everything else
/// for the host.
pub struct Preview {
    pub frames: Vec<PaintedFrame>,
    pub response: PreviewResponse,
}

impl Default for MarqueeCore {
    fn default() -> Self {
        Self::new()
    }
}

impl MarqueeCore {
    pub fn new() -> Self {
        let (uploads, assets) = cached();
        Self {
            uploads,
            assets,
            provider: RegistryFonts::default(),
            faces: Provisioned::default(),
            strings: BTreeMap::new(),
            catalog: DeviceCatalog::bundled(),
        }
    }

    pub fn put_asset(&mut self, path: &str, hash: &str, bytes: Arc<[u8]>) -> Result<(), HostError> {
        self.uploads.put(path, hash, bytes)?;
        self.forget(path);
        Ok(())
    }

    pub fn map_asset(&mut self, path: &str, hash: &str) -> Result<(), HostError> {
        self.uploads.map(path, hash)?;
        self.forget(path);
        Ok(())
    }

    pub fn has_asset(&self, hash: &str) -> bool {
        self.uploads.has(hash)
    }

    pub fn put_font(&mut self, face_id: &str, bytes: Arc<[u8]>) {
        self.provider.put(face_id, bytes);
        // The held set was built from the faces available a moment ago.
        self.faces = Provisioned::default();
    }

    pub fn has_font(&self, face_id: &str) -> bool {
        self.provider.has(face_id)
    }

    /// How much decoded RGBA this instance may retain.
    ///
    /// The host sets it because the host is the one that knows how many
    /// instances there are: §3.3's export pool divides a ceiling among N
    /// workers, and each of them holds screenshots that decode to ~15 MiB
    /// apiece. Only affects what is kept between renders — never what a render
    /// produces, since decoding is deterministic.
    pub fn set_asset_budget(&mut self, bytes: usize) {
        self.assets.set_budget(bytes);
    }

    /// Takes `strings/{locale}.json` as the host read it off disk.
    pub fn put_strings(&mut self, locale: &str, table_json: &str) -> Result<(), HostError> {
        let locale = LocaleId::new(locale)
            .map_err(|_| HostError::malformed(format!("'{locale}' is not a BCP 47 tag")))?;
        let entries: BTreeMap<StringKey, String> =
            serde_json::from_str(table_json).map_err(|error| {
                HostError::malformed(format!("the string table is not JSON: {error}"))
            })?;

        self.strings.insert(locale, entries.into_iter().collect());
        Ok(())
    }

    /// Renders the host's dirty frames at preview scale.
    ///
    /// A scene that will not parse is not an error here — it comes back with
    /// no painted frames and the diagnostics saying why, so the preview keeps
    /// showing the last good picture instead of blanking mid-edit.
    pub fn preview(&mut self, request: &PreviewRequest) -> Result<Preview, HostError> {
        let surfaces: BTreeMap<usize, u32> = request.surfaces.iter().copied().collect();
        for frame in &request.frames {
            if !surfaces.contains_key(frame) {
                return Err(HostError::unknown_surface_for(*frame));
            }
        }

        let laid = match self.lay_out(&request.scene_json, &request.locale, &request.device) {
            Ok(laid) => laid,
            Err(diagnostics) => return Ok(Preview::nothing(request.seq, diagnostics)),
        };
        let (laid, mut diagnostics) = laid;
        let sheet = laid.sheet;
        self.within_sheet(&sheet, request.frames.iter().copied())?;

        let mut frames = Vec::new();
        for &index in &request.frames {
            let view = sheet.draw_list.frame_view(index);
            let rendered = raster::render(&view, request.scale, &self.faces.fonts, &self.assets);
            diagnostics.extend(attributed(rendered.diagnostics, index));
            if let Some(pixmap) = rendered.output {
                frames.push(PaintedFrame { frame: index, surface: surfaces[&index], pixmap });
            }
        }

        let painted = frames.iter().map(|frame| frame.frame).collect();
        Ok(Preview {
            frames,
            response: PreviewResponse {
                seq: request.seq,
                painted,
                diagnostics,
                bounds: keyed(sheet.bounds),
                outlines: keyed(sheet.outlines),
                computed: keyed(sheet.computed),
            },
        })
    }

    /// Renders one frame at 1× and encodes it the way the CLI does.
    pub fn export(&mut self, request: &ExportRequest) -> Result<ExportResponse, HostError> {
        let nothing = |diagnostics| ExportResponse {
            seq: request.seq,
            frame: request.frame,
            slug: String::new(),
            png: Vec::new(),
            thumbnail: None,
            declared: SizePx { w: 0, h: 0 },
            actual: SizePx { w: 0, h: 0 },
            diagnostics,
        };

        let laid = match self.lay_out(&request.scene_json, &request.locale, &request.device) {
            Ok(laid) => laid,
            Err(diagnostics) => return Ok(nothing(diagnostics)),
        };
        let (laid, mut diagnostics) = laid;
        let Laid { sheet, captions } = laid;
        self.within_sheet(&sheet, std::iter::once(request.frame))?;

        let view = sheet.draw_list.frame_view(request.frame);
        let rendered = raster::render(&view, EXPORT_SCALE, &self.faces.fonts, &self.assets);
        diagnostics.extend(attributed(rendered.diagnostics, request.frame));
        let Some(pixmap) = rendered.output else {
            return Ok(nothing(diagnostics));
        };

        let profile = ComplianceProfile::for_size(sheet.draw_list.sheet.frame);
        let encoded = encode::png(&pixmap, &profile);
        diagnostics.extend(attributed(encoded.diagnostics, request.frame));

        Ok(ExportResponse {
            seq: request.seq,
            frame: request.frame,
            slug: captions.get(request.frame).cloned().unwrap_or_default(),
            // While the pixmap is still in hand: it lives only inside this call,
            // and a second round trip to get a thumbnail would re-render the
            // frame to produce a smaller copy of what was just thrown away.
            thumbnail: request
                .contact_sheet
                .then(|| contact::thumbnail(&pixmap, &profile))
                .flatten(),
            declared: sheet.draw_list.sheet.frame,
            actual: SizePx { w: pixmap.width(), h: pixmap.height() },
            png: encoded.output.unwrap_or_default(),
            diagnostics,
        })
    }

    /// Everything the document can be asked without pixels — the same stages
    /// `marquee validate` runs, over every locale × device it declares.
    ///
    /// Layout is where `autoFit` overflow and §6.4 coverage misses become
    /// knowable, and it costs no pixels, so this runs the production path
    /// rather than a lighter checker that could drift from it.
    pub fn validate(&mut self, scene_json: &str) -> ValidateResponse {
        let parsed = self.document(scene_json);
        let mut diagnostics = parsed.diagnostics;

        if let Some(scene) = parsed.output {
            for (locale, device) in combinations(&scene) {
                let laid = self.lay_out_scene(&scene, &locale, &device);
                diagnostics.extend(laid.diagnostics);
            }
        }

        ValidateResponse { diagnostics }
    }

    /// The starting points the gallery lists (§12, Phase 7).
    ///
    /// The catalog is compiled in, exactly as the device one is, so this needs
    /// no upload and no round trip to the server.
    pub fn templates(&self) -> Vec<TemplateInfo> {
        TemplateCatalog::bundled()
            .all()
            .map(|template| TemplateInfo {
                id: template.id.to_string(),
                name: template.name.clone(),
                description: template.description.clone(),
                license: template.license.clone(),
                frames: template.frames(),
            })
            .collect()
    }

    /// One template wired to this project's screenshots, ready to commit.
    ///
    /// `current_scene_json` is what §8.5 requires: *"locked properties survive
    /// template swaps"*. Absent for a project with no document yet.
    pub fn apply_template(
        &self,
        id: &str,
        screenshots: &[AssetRef],
        current_scene_json: Option<&str>,
    ) -> Result<AppliedResponse, HostError> {
        let catalog = TemplateCatalog::bundled();
        // Parsed rather than passed through: an id is a value object here, so
        // "not a usable id" and "no such template" are one refusal from the
        // host's point of view and both are the host asking wrongly.
        let template = TemplateId::new(id)
            .ok()
            .and_then(|id| catalog.get(&id))
            .ok_or_else(|| HostError::malformed(format!("no template called '{id}'")))?;

        // A document that will not parse is the host asking wrongly — it holds
        // the buffer this came from and has already validated it.
        let current = match current_scene_json {
            Some(json) => Some(
                parse_scene(json.as_bytes())
                    .output
                    .ok_or_else(|| HostError::malformed("the current scene cannot be parsed"))?
                    .0,
            ),
            None => None,
        };

        let applied = template.apply(screenshots, current.as_ref());
        let Some(applied) = applied.output else {
            return Err(HostError::malformed(format!("template '{id}' cannot be applied")));
        };

        Ok(AppliedResponse {
            scene_json: serde_json::to_string(&applied.scene)
                .map_err(|error| HostError::malformed(error.to_string()))?,
            locks_kept: applied.locks_kept,
            locks_dropped: applied.locks_dropped,
        })
    }

    /// A palette proposed from a screenshot the host has already uploaded.
    ///
    /// Reads the bitmap the preview path already decoded and cached; an asset
    /// that was never uploaded is reported rather than fetched, because this
    /// crate has no way to fetch one and §2's no-network rule says it should
    /// not grow one.
    pub fn suggest_palette(&mut self, asset: &AssetRef) -> Result<PaletteResponse, HostError> {
        let meta = self
            .assets
            .meta(asset)
            .output
            .ok_or_else(|| HostError::malformed(format!("'{asset}' has not been uploaded")))?;
        let bitmap = self
            .assets
            .pixels(meta.id)
            .output
            .ok_or_else(|| HostError::malformed(format!("'{asset}' could not be decoded")))?;

        let sample = marquee_scene::ColorSample::from(&analyze::analyze(&bitmap));
        Ok(PaletteResponse { suggestion: palette::suggest(&sample) })
    }

    /// The review page, from rows the host collected across its export run.
    ///
    /// Assembled here rather than in TypeScript for the reason §4.1 gives: a
    /// second implementation of the page is a second thing that can disagree
    /// with what the CLI writes, and this artifact exists to be compared.
    pub fn contact_sheet(&self, entries: &[contact::Entry]) -> String {
        contact::page(entries)
    }

    /// The schema `/api/schema` serves, for parity in the browser.
    pub fn schema(&self) -> String {
        serde_json::to_string(&Scene::json_schema()).expect("a schema serializes")
    }

    /// One path expanded to its concrete form — the fallback for slots layout
    /// never computed. The hot path reads `PreviewResponse.computed` instead.
    ///
    /// Failure is a `HostError` rather than diagnostics, unlike everything else
    /// here: this call produces one value or none, a drag about to start cannot
    /// proceed on a partial answer, and asking about a path the document does
    /// not have is the host asking wrongly.
    pub fn expand_at(&mut self, scene_json: &str, path: &str) -> Result<ExpandResponse, HostError> {
        let pointer = JsonPointer::new(path)
            .map_err(|_| HostError::malformed(format!("'{path}' is not a JSON Pointer")))?;

        let scene = self
            .document(scene_json)
            .output
            .ok_or_else(|| HostError::malformed("the scene cannot be parsed"))?;

        let expanded = Resolver::new(&self.catalog).expand_at(&scene, &pointer);
        let (value, provenance) = expanded.output.ok_or_else(|| {
            HostError::malformed(format!("'{path}' has no value that can be expanded"))
        })?;

        Ok(ExpandResponse { value, provenance })
    }

    /// Parse, then ask both questions the domain can answer without pixels.
    fn document(&self, scene_json: &str) -> Outcome<Scene> {
        let parsed = parse_scene(scene_json.as_bytes());
        let mut diagnostics = parsed.diagnostics;
        let Some((scene, _raw)) = parsed.output else {
            return Outcome::failed(diagnostics);
        };

        diagnostics.extend(scene.check_invariants(&self.catalog));
        diagnostics.extend(check_compliance(&scene, &self.catalog));

        Outcome::with(scene, diagnostics)
    }

    /// Parse and lay out, or report why neither happened.
    ///
    /// `Err` here is still a *document* failure — the caller turns it into an
    /// `Ok` response carrying diagnostics. Nothing about it reaches
    /// `HostError`.
    fn lay_out(
        &mut self,
        scene_json: &str,
        locale: &LocaleId,
        device: &DeviceId,
    ) -> Result<(Laid, Vec<Diagnostic>), Vec<Diagnostic>> {
        let parsed = self.document(scene_json);
        let mut diagnostics = parsed.diagnostics;
        let Some(scene) = parsed.output else {
            return Err(diagnostics);
        };

        let laid = self.lay_out_scene(&scene, locale, device);
        diagnostics.extend(laid.diagnostics);
        match laid.output {
            Some(laid) => Ok((laid, diagnostics)),
            None => Err(diagnostics),
        }
    }

    fn lay_out_scene(
        &mut self,
        scene: &Scene,
        locale: &LocaleId,
        device: &DeviceId,
    ) -> Outcome<Laid> {
        let mut diagnostics = self.provision(scene);
        let strings = self.strings.get(locale).cloned().unwrap_or_default();

        let resolved = Resolver::new(&self.catalog).resolve(scene, locale, device, &strings);
        diagnostics.extend(resolved.diagnostics);
        let Some(resolved) = resolved.output else {
            return Outcome::failed(diagnostics);
        };

        let captions = resolved
            .frames
            .iter()
            .map(|frame| {
                frame.caption.as_ref().and_then(|caption| caption.text.clone()).unwrap_or_default()
            })
            .collect();

        let sheet = layout::sheet(&resolved, &self.faces.fonts, &self.assets);
        diagnostics.extend(sheet.diagnostics);
        match sheet.output {
            Some(sheet) => Outcome::with(Laid { sheet, captions }, diagnostics),
            None => Outcome::failed(diagnostics),
        }
    }

    /// Provisions the faces this document asks for, reusing the held set when
    /// the request has not changed.
    fn provision(&mut self, scene: &Scene) -> Vec<Diagnostic> {
        let wanted = font_request(scene);
        if self.faces.request.as_ref() != Some(&wanted) {
            let loaded = self.provider.load(&wanted);
            self.faces = Provisioned {
                request: Some(wanted),
                fonts: loaded.output.unwrap_or_default(),
                diagnostics: loaded.diagnostics,
            };
        }

        // Cloned rather than moved: the same warnings must reach the host on a
        // cache hit, or a font problem disappears after the first preview.
        self.faces.diagnostics.clone()
    }

    /// A frame index the sheet does not have is the host asking wrongly — it
    /// knows the frame count, and rendering a neighbour instead would be worse
    /// than saying so.
    fn within_sheet(
        &self,
        sheet: &LaidOutSheet,
        frames: impl Iterator<Item = usize>,
    ) -> Result<(), HostError> {
        let count = sheet.draw_list.sheet.count;
        for index in frames {
            if index >= count {
                return Err(HostError::malformed(format!(
                    "frame {index} is outside a sheet of {count}"
                )));
            }
        }
        Ok(())
    }

    /// Drops what a path resolved to, so a re-drop is read rather than
    /// remembered.
    fn forget(&self, path: &str) {
        if let Ok(reference) = AssetRef::new(path) {
            self.assets.forget(&reference);
        }
    }
}

/// Whatever the finished pixels are handed to. In the browser it is the
/// `OffscreenCanvas` registry; on the host it is a test.
pub trait Painter {
    fn paint(&self, surface: u32, pixmap: &Pixmap) -> Result<(), HostError>;
}

/// Moves each rendered frame onto its surface and records what arrived.
///
/// A surface that will not take its frame does not discard the frames that
/// were taken, and does not discard the response either — `painted` is set to
/// what actually reached a surface, and the diagnostics from a render that
/// mostly worked still travel. Returns the first refusal so the caller can
/// decide: only a preview where *nothing* was painted is the host having
/// called us wrong.
///
/// Lives here rather than in the bindgen shim because it is a rule, and a rule
/// that only runs inside a browser is a rule nobody checks.
pub fn deliver(preview: &mut Preview, painter: &impl Painter) -> Option<HostError> {
    let mut refused = None;

    preview.response.painted.clear();
    for frame in &preview.frames {
        match painter.paint(frame.surface, &frame.pixmap) {
            Ok(()) => preview.response.painted.push(frame.frame),
            Err(error) => refused = refused.or(Some(error)),
        }
    }

    refused
}

impl Preview {
    fn nothing(seq: u32, diagnostics: Vec<Diagnostic>) -> Self {
        Self {
            frames: Vec::new(),
            response: PreviewResponse {
                seq,
                painted: Vec::new(),
                diagnostics,
                bounds: BTreeMap::new(),
                outlines: BTreeMap::new(),
                computed: BTreeMap::new(),
            },
        }
    }
}

/// Every locale × device the document declares, locale-major.
fn combinations(scene: &Scene) -> Vec<(LocaleId, DeviceId)> {
    let locales = if scene.output.locales.is_empty() {
        vec![LocaleId::new(DEFAULT_LOCALE).expect("the default tag is valid")]
    } else {
        scene.output.locales.clone()
    };

    locales
        .iter()
        .flat_map(|locale| {
            scene.output.devices.iter().map(move |device| (locale.clone(), device.clone()))
        })
        .collect()
}

/// Pointers become strings at the boundary: the host reads them as the JSON
/// Pointer text it navigates by.
fn keyed<T>(map: BTreeMap<JsonPointer, T>) -> BTreeMap<String, T> {
    map.into_iter().map(|(path, value)| (path.as_str().to_owned(), value)).collect()
}

/// Says which frame a rasterizer complaint came from.
///
/// A `FrameDrawList` holds no document path, so these arrive pathless. The
/// frame index goes in the message rather than the pointer — `/frames/2` would
/// address the document, and this is about a slice of a sheet.
fn attributed(diagnostics: Vec<Diagnostic>, frame: usize) -> Vec<Diagnostic> {
    diagnostics
        .into_iter()
        .map(|mut diagnostic| {
            diagnostic.message = format!("[frame {frame}] {}", diagnostic.message);
            diagnostic
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::HostErrorKind;
    use marquee_render::AssetId;
    use marquee_scene::{ConcreteValue, DiagnosticCode, Provenance, Severity};
    use std::io::Cursor;

    /// §3.2's preview scale. Every test that does not care about size uses it,
    /// so the suite pays a sixteenth of the pixels for the identical code path.
    const PREVIEW_SCALE: f32 = 0.25;

    const TWO_FRAMES: &str = r##"{
        "version": 1,
        "output": { "devices": ["iphone-6.9"] },
        "theme": { "palette": { "accent": "#5B8CFF" }, "fallbacks": ["Noto Sans"] },
        "frames": [
            { "caption": { "text": "One" },
              "device": { "source": "shots/en-US/01.png", "pose": "iso-left" } },
            { "caption": { "text": "Two" }, "device": { "source": "shots/en-US/02.png" } }
        ]
    }"##;

    /// Nothing posed, nothing rolled, nothing rotated — the common document,
    /// which must publish no corners at all.
    const UPRIGHT: &str = r##"{
        "version": 1,
        "output": { "devices": ["iphone-6.9"] },
        "theme": { "fallbacks": ["Noto Sans"] },
        "frames": [ { "caption": { "text": "One" }, "device": { "source": "shots/en-US/01.png" } } ]
    }"##;

    const LOCALIZED: &str = r#"{
        "version": 1,
        "output": { "devices": ["iphone-6.9"], "locales": ["de-DE"] },
        "theme": { "fallbacks": ["Noto Sans"] },
        "frames": [ { "caption": { "key": "caption.1" } } ]
    }"#;

    fn locale() -> LocaleId {
        LocaleId::new("en-US").expect("a valid tag")
    }

    fn device() -> DeviceId {
        DeviceId::new("iphone-6.9").expect("a device the catalog knows")
    }

    /// A real PNG, encoded here so the fixture is owned by the test rather than
    /// by a file that could be replaced without the test noticing.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba([90, 140, 255, 255]))
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("the fixture encodes");
        bytes
    }

    fn preview_of(scene_json: &str, frames: Vec<usize>) -> PreviewRequest {
        let surfaces = frames.iter().map(|&frame| (frame, frame as u32 + 10)).collect();
        PreviewRequest {
            scene_json: scene_json.to_owned(),
            scale: PREVIEW_SCALE,
            frames,
            device: device(),
            locale: locale(),
            surfaces,
            seq: 7,
        }
    }

    /// A session with the two screenshots `TWO_FRAMES` names already uploaded.
    fn loaded() -> MarqueeCore {
        let mut core = MarqueeCore::new();
        for name in ["01", "02"] {
            let bytes = png(320, 693);
            let hash = AssetId::of(&bytes).to_hex();
            core.put_asset(&format!("shots/en-US/{name}.png"), &hash, bytes.into())
                .expect("uploads");
        }
        core
    }

    #[test]
    fn the_bundled_templates_are_listed_without_an_upload() {
        let core = MarqueeCore::new();

        let listed = core.templates();

        assert!(!listed.is_empty(), "the gallery has to have something to show");
        // Walks the list rather than checking one: §13.5 is about every
        // template a user can pick, and a new one added without a licence is
        // exactly the entry a spot check misses.
        for template in &listed {
            assert_eq!(template.license, "CC0-1.0", "'{}' is not CC0", template.id);
            assert!(template.frames > 0, "'{}' has no cycle to repeat", template.id);
        }
    }

    #[test]
    fn applying_a_template_wires_the_projects_own_screenshots() {
        let core = loaded();
        let shots = [
            AssetRef::new("shots/en-US/01.png").expect("a path"),
            AssetRef::new("shots/en-US/02.png").expect("a path"),
        ];

        let applied = core.apply_template("aurora", &shots, None).expect("applies");

        let scene: serde_json::Value =
            serde_json::from_str(&applied.scene_json).expect("valid JSON");
        assert_eq!(scene["frames"].as_array().expect("frames").len(), 2);
        assert_eq!(scene["frames"][1]["device"]["source"], "shots/en-US/02.png");
    }

    #[test]
    fn applying_a_template_reports_the_locks_it_could_not_carry() {
        let core = loaded();
        let current = r##"{
            "version": 1,
            "meta": { "locks": ["/frames/4/caption/text"] },
            "output": { "devices": ["iphone-6.9"] },
            "frames": [
                { "caption": { "text": "0" }, "device": { "source": "shots/en-US/01.png" } },
                { "caption": { "text": "1" }, "device": { "source": "shots/en-US/01.png" } },
                { "caption": { "text": "2" }, "device": { "source": "shots/en-US/01.png" } },
                { "caption": { "text": "3" }, "device": { "source": "shots/en-US/01.png" } },
                { "caption": { "text": "4" }, "device": { "source": "shots/en-US/01.png" } }
            ]
        }"##;
        let shots = [AssetRef::new("shots/en-US/01.png").expect("a path")];

        let applied = core.apply_template("aurora", &shots, Some(current)).expect("applies");

        assert_eq!(applied.locks_dropped.len(), 1, "the host must be able to say what was lost");
    }

    #[test]
    fn applying_a_template_nobody_ships_is_the_host_calling_wrongly() {
        let core = MarqueeCore::new();

        let refused = core.apply_template("no-such-template", &[], None);

        assert!(refused.is_err(), "a picker can only offer what `templates` listed");
    }

    #[test]
    fn a_palette_is_proposed_from_an_uploaded_screenshot() {
        let mut core = loaded();
        let asset = AssetRef::new("shots/en-US/01.png").expect("a path");

        let proposed = core.suggest_palette(&asset).expect("the screenshot is uploaded");

        let suggestion = proposed.suggestion;
        assert!(
            marquee_scene::contrast_ratio(suggestion.text.color, suggestion.bg.color)
                >= marquee_scene::MIN_CONTRAST,
            "a proposed caption colour must be readable on the proposed background"
        );
    }

    #[test]
    fn a_palette_from_a_screenshot_nobody_uploaded_is_reported_not_fetched() {
        let mut core = MarqueeCore::new();
        let asset = AssetRef::new("shots/en-US/missing.png").expect("a path");

        let refused = core.suggest_palette(&asset);

        // §2: this crate never reaches the network, so the honest answer is to
        // say the bytes are not here rather than to go looking for them.
        assert!(refused.is_err());
    }

    #[test]
    fn an_export_carries_a_thumbnail_only_when_one_was_asked_for() {
        let mut core = loaded();
        let request = |contact_sheet| ExportRequest {
            scene_json: TWO_FRAMES.to_owned(),
            device: device(),
            locale: locale(),
            frame: 0,
            seq: 3,
            contact_sheet,
        };

        let without = core.export(&request(false)).expect("exports");
        let with = core.export(&request(true)).expect("exports");

        assert!(without.thumbnail.is_none(), "an export that was not asked must not pay for one");
        assert!(with.thumbnail.is_some_and(|bytes| !bytes.is_empty()));
    }

    #[test]
    fn an_export_reports_the_size_the_store_wanted_beside_the_one_it_produced() {
        let mut core = loaded();

        let exported = core
            .export(&ExportRequest {
                scene_json: TWO_FRAMES.to_owned(),
                device: device(),
                locale: locale(),
                frame: 0,
                seq: 3,
                contact_sheet: true,
            })
            .expect("exports");

        // An export is 1×, so these agree — and the host needs both to say so
        // on the page without a second catalog lookup.
        assert_eq!(exported.declared, exported.actual);
    }

    #[test]
    fn the_review_page_is_assembled_from_rows_the_host_collected() {
        let mut core = loaded();
        let exported = core
            .export(&ExportRequest {
                scene_json: TWO_FRAMES.to_owned(),
                device: device(),
                locale: locale(),
                frame: 0,
                seq: 3,
                contact_sheet: true,
            })
            .expect("exports");

        let page = core.contact_sheet(&[contact::Entry {
            locale: locale(),
            device: device(),
            index: exported.frame,
            caption: Some(exported.slug.clone()),
            declared: exported.declared,
            actual: exported.actual,
            severity: None,
            thumbnail: exported.thumbnail.expect("asked for"),
        }]);

        assert!(page.contains("data:image/png;base64,"));
        assert!(page.contains("1 frame across 1 set"));
    }

    #[test]
    fn a_preview_paints_the_frames_the_host_asked_for() {
        let mut core = loaded();

        let preview = core.preview(&preview_of(TWO_FRAMES, vec![0, 1])).expect("renders");

        assert_eq!(preview.response.painted, vec![0, 1]);
        assert_eq!(preview.response.seq, 7, "the host discards superseded responses by this");
    }

    #[test]
    fn a_preview_paints_only_the_dirty_frames() {
        let mut core = loaded();

        let preview = core.preview(&preview_of(TWO_FRAMES, vec![1])).expect("renders");

        assert_eq!(preview.response.painted, vec![1], "bounding work per call is what buys 60 fps");
        assert_eq!(preview.frames.len(), 1);
    }

    #[test]
    fn each_painted_frame_carries_the_surface_it_belongs_on() {
        let mut core = loaded();

        let preview = core.preview(&preview_of(TWO_FRAMES, vec![0, 1])).expect("renders");

        let surfaces: Vec<u32> = preview.frames.iter().map(|frame| frame.surface).collect();
        assert_eq!(surfaces, vec![10, 11]);
    }

    /// The Phase 2 editing path is an external file that is invalid for part of
    /// every save. A blank preview on each keystroke is what constraint #13
    /// exists to prevent.
    #[test]
    fn a_scene_that_will_not_parse_reports_rather_than_failing_the_call() {
        let mut core = loaded();

        let preview = core.preview(&preview_of("{ not json", vec![0])).expect("not a host error");

        assert!(preview.frames.is_empty(), "nothing is painted over the last good picture");
        assert!(
            preview.response.diagnostics.iter().any(|d| d.code == DiagnosticCode::MalformedJson)
        );
    }

    #[test]
    fn a_scene_that_is_json_but_not_a_scene_reports_rather_than_failing_the_call() {
        let mut core = loaded();

        let preview = core.preview(&preview_of(r#"{"version": 1}"#, vec![0])).expect("not fatal");

        assert!(preview.response.diagnostics.iter().any(|d| d.severity == Severity::Error));
    }

    #[test]
    fn a_frame_outside_the_sheet_is_the_host_calling_wrongly() {
        let mut core = loaded();

        let refused = core.preview(&preview_of(TWO_FRAMES, vec![9])).err().expect("is refused");

        assert_eq!(refused.kind, HostErrorKind::MalformedRequest);
    }

    #[test]
    fn a_frame_with_no_surface_bound_to_it_is_refused() {
        let mut core = loaded();
        let mut request = preview_of(TWO_FRAMES, vec![0, 1]);
        request.surfaces.retain(|(frame, _)| *frame == 0);

        let refused = core.preview(&request).err().expect("is refused");

        assert_eq!(refused.kind, HostErrorKind::UnknownSurface);
    }

    /// The main thread owns no bitmap and no layout, so hit-testing, snapping
    /// and §8.2's expansion-on-touch all read these off the response it was
    /// already awaiting.
    #[test]
    fn a_preview_carries_the_bounds_the_main_thread_hit_tests_against() {
        let mut core = loaded();

        let preview = core.preview(&preview_of(TWO_FRAMES, vec![0])).expect("renders");

        assert!(!preview.response.bounds.is_empty());
        assert!(
            preview.response.bounds.keys().all(|path| path.starts_with('/')),
            "the host navigates by JSON Pointer: {:?}",
            preview.response.bounds.keys().collect::<Vec<_>>()
        );
    }

    /// `TWO_FRAMES` poses its first device and leaves the second square-on, so
    /// this asserts both halves of the sparseness rule from one render.
    #[test]
    fn a_preview_carries_the_corners_of_whatever_is_turned() {
        let mut core = loaded();

        let preview = core.preview(&preview_of(TWO_FRAMES, vec![0])).expect("renders");

        let outlines = &preview.response.outlines;
        assert!(outlines.contains_key("/frames/0/device"), "the posed device is selectable");
        assert!(
            !outlines.contains_key("/frames/1/device"),
            "a square-on device has nothing a rectangle cannot say: {outlines:?}"
        );
        assert!(
            outlines.keys().all(|path| preview.response.bounds.contains_key(path)),
            "every consumer falls back to the rect, so a quad without one is unreachable"
        );
    }

    /// An absent field and "nothing here is turned" must not be the same value
    /// on the wire, or a stale worker reads as a flat document.
    #[test]
    fn a_preview_with_nothing_turned_still_carries_the_field() {
        let mut core = loaded();

        let preview = core.preview(&preview_of(UPRIGHT, vec![0])).expect("renders");

        assert!(preview.response.outlines.is_empty(), "the fixture turns nothing");
        let wire = serde_json::to_value(&preview.response).expect("the response serializes");
        assert_eq!(wire["outlines"], serde_json::json!({}), "empty, but said out loud");
    }

    #[test]
    fn a_preview_carries_the_values_layout_computed() {
        let mut core = loaded();

        let preview = core.preview(&preview_of(TWO_FRAMES, vec![0])).expect("renders");

        assert!(
            preview.response.computed.keys().all(|path| path.starts_with('/')),
            "§8.2's write-back addresses the document"
        );
    }

    #[test]
    fn a_missing_screenshot_draws_a_placeholder_and_says_so() {
        let mut core = MarqueeCore::new();

        let preview = core.preview(&preview_of(TWO_FRAMES, vec![0])).expect("still renders");

        assert_eq!(preview.response.painted, vec![0], "a shot not yet dropped still previews");
        assert!(
            preview.response.diagnostics.iter().any(|d| d.code == DiagnosticCode::MissingAsset)
        );
    }

    /// Flow J drops a *different* file on a slot that already has one. The
    /// asset memo is keyed by path, so without invalidation the frame keeps
    /// rendering the screenshot it was replaced with.
    #[test]
    fn re_dropping_a_file_on_a_slot_uses_the_new_bytes() {
        let mut core = loaded();
        core.preview(&preview_of(TWO_FRAMES, vec![0])).expect("renders once");

        let replacement = png(640, 1386);
        let hash = AssetId::of(&replacement).to_hex();
        core.put_asset("shots/en-US/01.png", &hash, replacement.clone().into())
            .expect("re-uploads");

        let preview = core.preview(&preview_of(TWO_FRAMES, vec![0])).expect("renders again");
        assert!(
            !preview.response.diagnostics.iter().any(|d| d.code == DiagnosticCode::MissingAsset),
            "the replacement is read, not the memo"
        );
        assert!(core.has_asset(&hash));
    }

    #[test]
    fn an_export_returns_png_bytes_rather_than_pixels() {
        let mut core = loaded();

        let exported = core
            .export(&ExportRequest {
                scene_json: TWO_FRAMES.to_owned(),
                device: device(),
                locale: locale(),
                frame: 0,
                seq: 3,
                contact_sheet: false,
            })
            .expect("exports");

        assert_eq!(&exported.png[..8], b"\x89PNG\r\n\x1a\n", "from encode::png, not a canvas");
        assert_eq!(exported.seq, 3);
        assert_eq!(exported.frame, 0);
    }

    /// The host names the file after this, and it is the one thing the host
    /// cannot work out for itself — the text may come from a string table or
    /// cascade from `defaults`.
    #[test]
    fn an_export_carries_the_resolved_caption_the_file_is_named_after() {
        let mut core = loaded();

        let exported = core
            .export(&ExportRequest {
                scene_json: TWO_FRAMES.to_owned(),
                device: device(),
                locale: locale(),
                frame: 1,
                seq: 3,
                contact_sheet: false,
            })
            .expect("exports");

        assert_eq!(exported.slug, "Two");
    }

    #[test]
    fn a_localized_caption_is_slugged_from_the_table_not_the_key() {
        let mut core = MarqueeCore::new();
        core.put_strings("de-DE", r#"{ "caption.1": "Jedes Wort" }"#).expect("takes the table");

        let exported = core
            .export(&ExportRequest {
                scene_json: LOCALIZED.to_owned(),
                device: device(),
                locale: LocaleId::new("de-DE").expect("a valid tag"),
                frame: 0,
                seq: 1,
                contact_sheet: false,
            })
            .expect("exports");

        assert_eq!(exported.slug, "Jedes Wort", "the key would name every file the same");
    }

    #[test]
    fn exporting_a_frame_the_sheet_does_not_have_is_refused() {
        let mut core = loaded();

        let refused = core
            .export(&ExportRequest {
                scene_json: TWO_FRAMES.to_owned(),
                device: device(),
                locale: locale(),
                frame: 9,
                seq: 3,
                contact_sheet: false,
            })
            .expect_err("is refused");

        assert_eq!(refused.kind, HostErrorKind::MalformedRequest);
    }

    #[test]
    fn validation_runs_the_production_path_and_reports_what_it_finds() {
        let mut core = MarqueeCore::new();

        let validated = core.validate(TWO_FRAMES);

        assert!(
            validated.diagnostics.iter().any(|d| d.code == DiagnosticCode::MissingAsset),
            "coverage and asset misses are only knowable after layout"
        );
    }

    #[test]
    fn validating_a_clean_document_reports_nothing_fatal() {
        let mut core = loaded();

        let validated = core.validate(TWO_FRAMES);

        assert!(
            !validated.diagnostics.iter().any(|d| d.severity == Severity::Error),
            "unexpected: {:?}",
            validated.diagnostics
        );
    }

    #[test]
    fn a_string_table_the_host_uploaded_is_what_a_key_resolves_against() {
        let mut core = MarqueeCore::new();
        core.put_strings("de-DE", r#"{ "caption.1": "Jedes Wort" }"#).expect("takes the table");

        let mut request = preview_of(LOCALIZED, vec![0]);
        request.locale = LocaleId::new("de-DE").expect("a valid tag");
        let preview = core.preview(&request).expect("renders");

        assert!(
            !preview
                .response
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::MissingStringKey),
            "unexpected: {:?}",
            preview.response.diagnostics
        );
    }

    #[test]
    fn a_key_with_no_table_behind_it_is_reported() {
        let mut core = MarqueeCore::new();

        let mut request = preview_of(LOCALIZED, vec![0]);
        request.locale = LocaleId::new("de-DE").expect("a valid tag");
        let preview = core.preview(&request).expect("renders");

        assert!(
            preview.response.diagnostics.iter().any(|d| d.code == DiagnosticCode::MissingStringKey)
        );
    }

    #[test]
    fn a_string_table_that_is_not_json_is_the_host_calling_wrongly() {
        let mut core = MarqueeCore::new();

        let refused = core.put_strings("de-DE", "{ not json").expect_err("is refused");

        assert_eq!(refused.kind, HostErrorKind::MalformedRequest);
    }

    #[test]
    fn a_locale_that_is_not_a_tag_is_refused() {
        let mut core = MarqueeCore::new();

        assert!(core.put_strings("", "{}").is_err());
    }

    #[test]
    fn the_schema_is_the_one_the_route_serves() {
        let core = MarqueeCore::new();

        let published: serde_json::Value =
            serde_json::from_str(&core.schema()).expect("emits JSON");

        assert_eq!(published, serde_json::to_value(Scene::json_schema()).expect("serializes"));
    }

    #[test]
    fn expanding_a_pose_preset_reports_the_preset_it_came_from() {
        let mut core = MarqueeCore::new();

        let expanded = core.expand_at(TWO_FRAMES, "/frames/0/device/pose").expect("expands");

        assert!(matches!(expanded.value, ConcreteValue::Angles(_)));
        assert_eq!(expanded.provenance, Provenance::Preset("iso-left".to_owned()));
    }

    #[test]
    fn expanding_a_token_reports_the_token_it_came_from() {
        let scene = r##"{
            "version": 1,
            "output": { "devices": ["iphone-6.9"] },
            "theme": { "palette": { "accent": "#5B8CFF" } },
            "frames": [ { "caption": { "text": "One", "color": "@accent" } } ]
        }"##;
        let mut core = MarqueeCore::new();

        let expanded = core.expand_at(scene, "/frames/0/caption/color").expect("expands");

        assert!(matches!(expanded.value, ConcreteValue::Color(_)));
    }

    #[test]
    fn expanding_a_path_the_document_does_not_have_is_the_host_calling_wrongly() {
        let mut core = MarqueeCore::new();

        let refused = core.expand_at(TWO_FRAMES, "/frames/9/device/pose").expect_err("is refused");

        assert_eq!(refused.kind, HostErrorKind::MalformedRequest);
    }

    #[test]
    fn expanding_something_that_is_not_a_pointer_is_refused() {
        let mut core = MarqueeCore::new();

        assert!(core.expand_at(TWO_FRAMES, "frames.0.device").is_err());
    }

    /// A cache hit used to return an empty diagnostic list, so a font the
    /// document names and nobody supplied was reported on the first preview and
    /// never again — the warning disappeared the moment the user touched
    /// anything.
    #[test]
    fn a_font_warning_survives_the_second_preview() {
        let scene = r#"{
            "version": 1,
            "output": { "devices": ["iphone-6.9"] },
            "theme": { "fonts": { "heading": { "family": "Inter", "weight": 700 } } },
            "frames": [ { "caption": { "text": "One", "font": "@heading" } } ]
        }"#;
        let mut core = MarqueeCore::new();

        let complained = |preview: &Preview| {
            preview.response.diagnostics.iter().any(|d| d.message.contains("Inter"))
        };
        let first = core.preview(&preview_of(scene, vec![0])).expect("renders");
        let second = core.preview(&preview_of(scene, vec![0])).expect("renders again");

        assert!(complained(&first));
        assert!(complained(&second), "a cache hit must not swallow what the miss reported");
    }

    /// Refuses whatever surface ids it was told to.
    struct FussySurfaces {
        refuse: Vec<u32>,
    }

    impl Painter for FussySurfaces {
        fn paint(&self, surface: u32, _pixmap: &Pixmap) -> Result<(), HostError> {
            if self.refuse.contains(&surface) {
                return Err(HostError::unknown_surface(surface));
            }
            Ok(())
        }
    }

    #[test]
    fn delivery_reports_the_frames_that_reached_a_surface() {
        let mut core = loaded();
        let mut preview = core.preview(&preview_of(TWO_FRAMES, vec![0, 1])).expect("renders");

        let refused = deliver(&mut preview, &FussySurfaces { refuse: Vec::new() });

        assert!(refused.is_none());
        assert_eq!(preview.response.painted, vec![0, 1]);
    }

    /// One surface refusing must not throw away the frames that were painted,
    /// nor the diagnostics from a render that mostly worked.
    #[test]
    fn one_refusing_surface_does_not_discard_the_frames_that_took_theirs() {
        let mut core = loaded();
        let mut preview = core.preview(&preview_of(TWO_FRAMES, vec![0, 1])).expect("renders");
        let complaints = preview.response.diagnostics.len();

        let refused = deliver(&mut preview, &FussySurfaces { refuse: vec![11] });

        assert!(refused.is_some(), "the caller still learns a surface refused");
        assert_eq!(preview.response.painted, vec![0], "painted means what it says");
        assert_eq!(preview.response.diagnostics.len(), complaints, "nothing leaked away");
    }

    #[test]
    fn a_preview_where_nothing_could_be_painted_reports_the_refusal() {
        let mut core = loaded();
        let mut preview = core.preview(&preview_of(TWO_FRAMES, vec![0, 1])).expect("renders");

        let refused = deliver(&mut preview, &FussySurfaces { refuse: vec![10, 11] });

        assert!(refused.is_some());
        assert!(preview.response.painted.is_empty(), "the host called us wrong");
    }

    #[test]
    fn a_preview_request_deserializes_from_what_the_worker_sends() {
        let sent = r#"{
            "scene_json": "{}", "scale": 0.25, "frames": [0, 1],
            "device": "iphone-6.9", "locale": "en-US",
            "surfaces": [[0, 10], [1, 11]], "seq": 4
        }"#;

        let request: PreviewRequest = serde_json::from_str(sent).expect("the protocol matches");

        assert_eq!(request.frames, vec![0, 1]);
        assert_eq!(request.surfaces, vec![(0, 10), (1, 11)]);
    }
}
