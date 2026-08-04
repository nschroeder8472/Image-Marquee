//! The stages `render` and `validate` share.
//!
//! Flow D is Flow A minus its last two stages, and that is the whole
//! relationship: `validate` runs the production path up to the point where it
//! would cost pixels and stops. A separate lightweight checker would drift from
//! what actually ships, which is exactly what §5.5's "enforced, not advisory"
//! rules out.

use std::path::{Path, PathBuf};

use marquee_render::layout::{self, LaidOutSheet};
use marquee_render::ports::{FontProvider, font_request};
use marquee_render::{AssetCache, FontSet};
use marquee_scene::{
    DeviceCatalog, DeviceId, Diagnostic, DiagnosticCode, JsonPointer, LocaleId, Outcome, Resolver,
    Scene, SceneStore, ScenePath, check_compliance, parse_scene,
};

use crate::cli::ALL_DEVICES;
use crate::fs::{FsAssetSource, FsFontProvider, FsSceneStore};

/// What a project renders when it declares no locales.
///
/// §11 keeps strings in `strings/{locale}.json`, and a single-locale project
/// has no such directory at all — but the export path is `out/{locale}/…`, so
/// some tag has to name the directory. The most common one, announced rather
/// than assumed.
const DEFAULT_LOCALE: &str = "en-US";

/// How much decoded RGBA one `marquee` process retains.
///
/// Larger than the renderer's own default because this is one instance with a
/// native address space, not one of §3.3's N browser workers — and a `render`
/// walks the whole matrix through a single cache. Still bounded: a three-locale
/// project at two device classes decodes ~48 screenshots, and unbounded that is
/// most of a gigabyte held for the life of a command that only ever needs the
/// one frame it is drawing.
const DECODED_BUDGET: usize = 512 * 1024 * 1024;

/// One project, with its four ports open.
pub struct Session {
    pub root: PathBuf,
    pub store: FsSceneStore,
    pub assets: AssetCache<FsAssetSource>,
    pub fonts: FsFontProvider,
    pub catalog: DeviceCatalog,
}

impl Session {
    pub fn open(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        Self {
            store: FsSceneStore::new(&root),
            assets: AssetCache::with_budget(FsAssetSource::new(&root), DECODED_BUDGET),
            fonts: FsFontProvider::new(&root),
            catalog: DeviceCatalog::bundled(),
            root,
        }
    }

    /// Load, parse, and ask both questions the domain can answer without
    /// pixels: is the document coherent, and could a store accept what it
    /// describes.
    pub fn document(&self, path: &ScenePath) -> Outcome<Scene> {
        let loaded = self.store.load(path);
        let mut diagnostics = loaded.diagnostics;
        let Some(bytes) = loaded.output else {
            return Outcome::failed(diagnostics);
        };

        let parsed = parse_scene(&bytes);
        diagnostics.extend(parsed.diagnostics);
        let Some((scene, _raw)) = parsed.output else {
            return Outcome::failed(diagnostics);
        };

        diagnostics.extend(scene.check_invariants(&self.catalog));
        diagnostics.extend(check_compliance(&scene, &self.catalog));

        Outcome::with(scene, diagnostics)
    }

    /// Every locale × device pair this run covers (§11).
    ///
    /// Command-line arguments override the document, because that is what makes
    /// `--devices iphone-6.9` useful while iterating on one class.
    pub fn plan(&self, scene: &Scene, devices: &[String], locales: &[String]) -> Outcome<Plan> {
        let mut diagnostics = Vec::new();

        let chosen_devices = if devices.is_empty() {
            scene.output.devices.clone()
        } else if devices.iter().any(|name| name == ALL_DEVICES) {
            self.catalog.ids().cloned().collect()
        } else {
            named(devices, |name| DeviceId::new(name), "device", &mut diagnostics)
        };

        let chosen_locales: Vec<LocaleId> = if !locales.is_empty() {
            named(locales, |name| LocaleId::new(name), "locale", &mut diagnostics)
        } else if !scene.output.locales.is_empty() {
            scene.output.locales.clone()
        } else {
            diagnostics.push(
                Diagnostic::warning(
                    at("/output/locales"),
                    DiagnosticCode::MissingStringKey,
                    format!("no locales declared — rendering '{DEFAULT_LOCALE}' only"),
                )
                .with_hint("add output.locales to export more than one"),
            );
            vec![LocaleId::new(DEFAULT_LOCALE).expect("the default tag is valid")]
        };

        for id in &chosen_devices {
            if !self.catalog.contains(id) {
                diagnostics.push(
                    Diagnostic::error(
                        at("/output/devices"),
                        DiagnosticCode::UnknownDevice,
                        format!("'{id}' is not a device this build knows"),
                    )
                    .with_hint("run `marquee devices` for the catalog"),
                );
            }
        }

        // A plan with nothing in it is a failure, not a quiet success. This
        // verb exists to gate a release pipeline (§4.1), and a run that writes
        // no screenshots while reporting ok is how a stale set ships.
        if chosen_devices.is_empty() || chosen_locales.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    at("/output"),
                    DiagnosticCode::UnknownDevice,
                    "nothing to render — the run selected no devices or no locales".to_owned(),
                )
                .with_hint("check --devices and --locales, or the document's output block"),
            );
        }

        Outcome::with(Plan { locales: chosen_locales, devices: chosen_devices }, diagnostics)
    }

    /// Provisions the faces a document asks for, once for the whole run.
    ///
    /// Neither the request nor the answer varies by locale or device, so doing
    /// it per combination re-read and re-parsed every file in `fonts/` for each
    /// one — invisible for the bundled face, but a 16 MB CJK family across a
    /// twenty-combination matrix is 320 MB of pointless I/O.
    pub fn provision(&self, scene: &Scene) -> Outcome<FontSet> {
        self.fonts.load(&font_request(scene))
    }

    /// Resolve and lay out one locale × device combination against faces the
    /// caller has already provisioned.
    ///
    /// Stops exactly where `validate` stops. `render` takes the same result and
    /// carries it into `raster`.
    pub fn lay_out(
        &self,
        scene: &Scene,
        fonts: &FontSet,
        locale: &LocaleId,
        device: &DeviceId,
    ) -> Outcome<Laid> {
        let strings = self.store.read_strings(locale);
        let mut diagnostics = strings.diagnostics;
        let table = strings.output.unwrap_or_default();

        let resolved = Resolver::new(&self.catalog).resolve(scene, locale, device, &table);
        diagnostics.extend(resolved.diagnostics);
        let Some(resolved) = resolved.output else {
            return Outcome::failed(diagnostics);
        };

        let captions = resolved
            .frames
            .iter()
            .map(|frame| {
                frame
                    .caption
                    .as_ref()
                    .and_then(|caption| caption.text.clone())
                    .unwrap_or_default()
            })
            .collect();

        let sheet = layout::sheet(&resolved, fonts, &self.assets);
        diagnostics.extend(sheet.diagnostics);
        let Some(sheet) = sheet.output else {
            return Outcome::failed(diagnostics);
        };

        Outcome::with(Laid { sheet, captions }, diagnostics)
    }
}

/// What one run covers.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub locales: Vec<LocaleId>,
    pub devices: Vec<DeviceId>,
}

impl Plan {
    /// Every combination, locale-major so a run's output reads in the order
    /// `out/` lists it.
    pub fn combinations(&self) -> impl Iterator<Item = (&LocaleId, &DeviceId)> {
        self.locales.iter().flat_map(move |locale| {
            self.devices.iter().map(move |device| (locale, device))
        })
    }
}

/// A laid-out sheet, plus what the export path needs to name its files.
///
/// The faces are *not* here: one `FontSet` serves the whole run, and the caller
/// holds it so that layout and raster are guaranteed to measure and draw
/// against the same one — a set rebuilt between the two could resolve a cluster
/// to a different face.
pub struct Laid {
    pub sheet: LaidOutSheet,
    /// Each frame's resolved caption, which the export path names files after.
    /// Taken here rather than handing the driver a whole `ResolvedScene` — a
    /// file name is the only thing it needs from one.
    pub captions: Vec<String>,
}

fn at(path: &str) -> JsonPointer {
    JsonPointer::new(path).expect("a literal pointer is valid")
}

/// Parses command-line names into domain ids, reporting the ones that are not.
///
/// Silently dropping what will not parse is how `--devices ""` became a run
/// that rendered nothing and exited zero.
fn named<T, E>(
    raw: &[String],
    parse: impl Fn(&str) -> Result<T, E>,
    kind: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<T> {
    raw.iter()
        .filter_map(|name| match parse(name) {
            Ok(id) => Some(id),
            Err(_) => {
                diagnostics.push(
                    Diagnostic::error(
                        at("/output"),
                        DiagnosticCode::InvalidValue,
                        format!("'{name}' is not a usable {kind} name"),
                    )
                    .with_hint(format!("pass {kind} ids separated by commas")),
                );
                None
            }
        })
        .collect()
}

/// Says which combination a diagnostic came from, and fills in a document path
/// for the ones a port raised without one.
///
/// The combination goes in the **message**, not the pointer. `/output/en-US/…`
/// looks like a path and is not one — no such node exists — and §9.2's contract
/// is that every pointer addresses the document, because the MCP layer and the
/// editor both navigate by them. Layer 1's review caught this exact thing in
/// the device catalog; it grew back here because a new layer started producing
/// pointers and had not read that finding.
pub fn attributed(
    diagnostics: Vec<Diagnostic>,
    locale: &LocaleId,
    device: &DeviceId,
) -> Vec<Diagnostic> {
    Outcome::with((), diagnostics)
        .attributed_to(&at("/output"))
        .diagnostics
        .into_iter()
        .map(|mut diagnostic| {
            diagnostic.message = format!("[{locale} · {device}] {}", diagnostic.message);
            diagnostic
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;

    const MINIMAL: &[u8] = br#"{
        "version": 1,
        "output": { "devices": ["iphone-6.9"] },
        "theme": { "fonts": { "heading": { "family": "Inter", "weight": 700 } },
                   "fallbacks": ["Noto Sans", "Noto Color Emoji"] },
        "frames": [ { "caption": { "text": "Hello" } } ]
    }"#;

    fn scene_of(bytes: &[u8]) -> Scene {
        parse_scene(bytes).output.expect("the fixture parses").0
    }

    fn scene_path() -> ScenePath {
        ScenePath::new("scene.json").expect("valid")
    }

    #[test]
    fn a_document_that_holds_together_produces_no_complaints() {
        let project = Project::new("pipeline-clean");
        project.write("scene.json", MINIMAL);
        let session = Session::open(project.path());

        let outcome = session.document(&scene_path());

        assert!(outcome.output.is_some());
        assert!(!outcome.has_errors(), "unexpected: {:?}", outcome.diagnostics);
    }

    #[test]
    fn a_missing_document_reports_rather_than_panicking() {
        let project = Project::new("pipeline-absent");
        let session = Session::open(project.path());

        let outcome = session.document(&scene_path());

        assert!(outcome.output.is_none() && outcome.has_errors());
    }

    #[test]
    fn a_document_that_is_not_json_is_reported_as_such() {
        let project = Project::new("pipeline-garbage");
        project.write("scene.json", b"{ not json");
        let session = Session::open(project.path());

        let outcome = session.document(&scene_path());

        assert!(outcome.diagnostics.iter().any(|d| d.code == DiagnosticCode::MalformedJson));
    }

    #[test]
    fn the_plan_falls_back_to_the_documents_own_devices() {
        let project = Project::new("plan-devices");
        let session = Session::open(project.path());
        let scene = scene_of(MINIMAL);

        let plan = session.plan(&scene, &[], &[]).output.expect("plans");

        assert_eq!(plan.devices, vec![DeviceId::new("iphone-6.9").unwrap()]);
    }

    #[test]
    fn all_expands_to_every_device_the_catalog_knows() {
        let project = Project::new("plan-all");
        let session = Session::open(project.path());
        let scene = scene_of(MINIMAL);

        let plan = session.plan(&scene, &["all".to_owned()], &[]).output.expect("plans");

        assert_eq!(plan.devices.len(), session.catalog.ids().count());
    }

    #[test]
    fn a_device_the_catalog_does_not_know_is_an_error_before_anything_renders() {
        let project = Project::new("plan-unknown");
        let session = Session::open(project.path());
        let scene = scene_of(MINIMAL);

        let outcome = session.plan(&scene, &["nokia-3310".to_owned()], &[]);

        assert!(outcome.has_errors());
    }

    #[test]
    fn a_document_declaring_no_locales_renders_one_and_says_so() {
        let project = Project::new("plan-locales");
        let session = Session::open(project.path());
        let scene = scene_of(MINIMAL);

        let outcome = session.plan(&scene, &[], &[]);

        assert_eq!(outcome.output.expect("plans").locales.len(), 1);
        assert!(outcome.diagnostics.iter().any(|d| d.message.contains("no locales declared")));
    }

    #[test]
    fn combinations_cover_every_locale_against_every_device() {
        let plan = Plan {
            locales: vec![LocaleId::new("en-US").unwrap(), LocaleId::new("de-DE").unwrap()],
            devices: vec![DeviceId::new("iphone-6.9").unwrap(), DeviceId::new("ipad-13").unwrap()],
        };

        assert_eq!(plan.combinations().count(), 4, "§11 exports the whole matrix in one run");
    }

    #[test]
    fn laying_out_a_document_produces_a_sheet_and_the_faces_it_used() {
        let project = Project::new("pipeline-layout");
        project.write("scene.json", MINIMAL);
        let session = Session::open(project.path());
        let scene = scene_of(MINIMAL);

        let fonts = session.provision(&scene).output.expect("provisions");
        let laid = session
            .lay_out(
                &scene,
                &fonts,
                &LocaleId::new("en-US").unwrap(),
                &DeviceId::new("iphone-6.9").unwrap(),
            )
            .output
            .expect("lays out");

        assert_eq!(laid.sheet.draw_list.sheet.count, 1);
        assert!(!fonts.is_empty(), "the bundled face is always provisioned");
        assert_eq!(laid.captions, vec!["Hello".to_owned()], "the export names files after these");
    }
}
