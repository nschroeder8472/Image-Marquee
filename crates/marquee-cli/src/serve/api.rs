//! The `/api` file bridge.
//!
//! Every handler here is a trust boundary. Two rules hold across all of them,
//! and neither has an exception:
//!
//! * A path from a request reaches the filesystem only through
//!   [`ServeState::resolve`]. There is no second join anywhere in this file.
//! * A refusal is a status, not a partial write. `POST /api/asset` and
//!   `POST /api/export` create files, so a path they cannot contain is a 403
//!   before anything is opened.
//!
//! The two directions are deliberately asymmetric. **Writing** is narrowed
//! further than containment — an upload must carry an image extension, and an
//! export may only land under `out/`. **Reading** is containment and nothing
//! else: `GET /api/asset/{path}` serves any file inside the project root,
//! because the editor legitimately reads the document, the string tables and
//! the fonts, and a route-by-route allowlist would be a second place to forget
//! one. That makes the project root the read boundary, which is exactly why
//! `--host` prints a warning.
//!
//! Nothing here renders. Diagnostics, layout and pixels all belong to the WASM
//! driver in the worker (§2.2).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use marquee_render::fonts::FontSet;
use marquee_render::ports::{OutputSink, OutputTarget};
use marquee_render::AssetId;
use marquee_scene::{DeviceCatalog, DeviceId, DeviceSpec, LocaleId, Scene};
use serde::{Deserialize, Serialize};

use crate::fs::fonts::{FONTS_DIR, FsFontProvider, bundled_face};
// `OUT_DIR` and `CONTACT_SHEET` come from the sink rather than being spelled
// again here: `marquee render` writes the same two paths, and a third module
// naming them itself is how the browser's page would end up somewhere the CLI
// never looks.
use crate::fs::output::{CONTACT_SHEET, FsOutputSink, OUT_DIR};
use crate::serve::state::{Revision, Saved, ServeState, revision_of, write_atomic};

/// Where §10 puts screenshots.
const SHOTS_DIR: &str = "shots";

/// Where §11 puts translated captions.
const STRINGS_DIR: &str = "strings";

/// What counts as an asset the editor can list and upload.
const ASSET_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// A face never changes under its id — the id *is* a file name in a directory
/// the editor does not write. Anything that replaces it is a reload.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

type Shared = State<Arc<ServeState>>;

// ---------------------------------------------------------------- project ---

#[derive(Debug, Serialize)]
pub struct ProjectInfo {
    scene_path: String,
    devices: Vec<DeviceSpec>,
    font_index: Vec<FontFaceEntry>,
}

/// What the editor needs before it can ask for anything else.
pub async fn project(State(state): Shared) -> Json<ProjectInfo> {
    let catalog = DeviceCatalog::bundled();
    Json(ProjectInfo {
        scene_path: state.scene.clone(),
        devices: catalog.ids().filter_map(|id| catalog.get(id)).cloned().collect(),
        font_index: faces(&state),
    })
}

/// The same schema the WASM driver publishes, so the drawer's autocomplete
/// agrees with the thing that validates.
pub async fn schema() -> Json<serde_json::Value> {
    Json(serde_json::to_value(Scene::json_schema()).unwrap_or_default())
}

// ------------------------------------------------------------------ scene ---

#[derive(Debug, Serialize)]
pub struct SavedScene {
    revision: Revision,
}

pub async fn get_scene(State(state): Shared) -> Result<Response, ApiError> {
    let (bytes, revision) = state.read_scene().map_err(ApiError::from_io)?;
    Ok(tagged(bytes, &revision, "application/json"))
}

/// The write path, and the whole reason revisions exist.
///
/// `If-Match` is required rather than optional: a PUT with no revision is an
/// editor that has not read the document, and letting it through is how work
/// from another window disappears. A mismatch returns 409 **with the current
/// body**, because the conflict prompt has to show both sides and a second
/// round trip could race again.
pub async fn put_scene(
    State(state): Shared,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let expected = headers
        .get(header::IF_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(trimmed_etag)
        .ok_or(ApiError::PreconditionRequired)?;

    // Compare and write are one operation inside the state, not two calls here
    // — two requests carrying the same revision would otherwise both find it
    // current and both write.
    match state.save_scene(&expected, &body).map_err(ApiError::from_io)? {
        Saved::Conflict { current, revision } => Ok(conflict(current, &revision)),
        Saved::Written(revision) => {
            let mut response = Json(SavedScene { revision: revision.clone() }).into_response();
            response.headers_mut().insert(header::ETAG, etag(&revision));
            Ok(response)
        }
    }
}

fn conflict(current: Vec<u8>, revision: &str) -> Response {
    let mut response = tagged(current, revision, "application/json");
    *response.status_mut() = StatusCode::CONFLICT;
    response
}

// ----------------------------------------------------------------- assets ---

#[derive(Debug, Serialize)]
pub struct AssetEntry {
    path: String,
    size: u64,
    /// `blake3`, the same function the renderer identifies assets by — which is
    /// what lets a reload fetch only what the worker does not already hold.
    hash: String,
}

#[derive(Debug, Deserialize)]
pub struct AssetUpload {
    path: String,
}

/// Hashing every screenshot is real I/O over real megabytes, so it happens on
/// a blocking thread rather than on a runtime worker — this is the first route
/// a cold start calls, and stalling the runtime there delays everything behind
/// it.
pub async fn list_assets(State(state): Shared) -> Json<Vec<AssetEntry>> {
    let Ok(root) = state.resolve(SHOTS_DIR) else {
        return Json(Vec::new());
    };

    let project = state.root.clone();
    let listed = tokio::task::spawn_blocking(move || walk_assets(&root, &project))
        .await
        .unwrap_or_default();
    Json(listed)
}

pub async fn get_asset(
    State(state): Shared,
    UrlPath(path): UrlPath<String>,
) -> Result<Response, ApiError> {
    let resolved = state.resolve(&path).map_err(ApiError::forbidden)?;
    let bytes = fs::read(&resolved).map_err(ApiError::from_io)?;
    let revision = revision_of(&bytes);
    Ok(tagged(bytes, &revision, "application/octet-stream"))
}

/// Writes a dropped screenshot, before the scene document mentions it.
///
/// Flow J writes the file first on purpose: `scene.json` on disk must never
/// point at something that is not there, and the editor's autosave can fire at
/// any moment after the reference is set.
pub async fn post_asset(
    State(state): Shared,
    Query(upload): Query<AssetUpload>,
    body: Bytes,
) -> Result<Response, ApiError> {
    if !is_asset(Path::new(&upload.path)) {
        return Err(ApiError::Forbidden(format!(
            "'{}' is not one of {ASSET_EXTENSIONS:?}",
            upload.path
        )));
    }

    let resolved = state.resolve(&upload.path).map_err(ApiError::forbidden)?;
    write_atomic(&resolved, &body).map_err(ApiError::from_io)?;

    let entry = AssetEntry {
        path: upload.path,
        size: body.len() as u64,
        hash: AssetId::of(&body).to_hex(),
    };
    Ok((StatusCode::CREATED, Json(entry)).into_response())
}

// ------------------------------------------------------------------ fonts ---

#[derive(Debug, Serialize)]
pub struct FontFaceEntry {
    face_id: String,
    family: String,
    weight: u16,
    italic: bool,
    size: u64,
}

pub async fn list_fonts(State(state): Shared) -> Json<Vec<FontFaceEntry>> {
    Json(faces(&state))
}

/// The bytes behind one face id.
///
/// A bundled face is compiled in and has no file; everything else is a name in
/// `fonts/`, and goes through the same containment check as any other path.
/// Which ids are bundled is asked of `bundled_face` rather than spelled here,
/// so this cannot answer for fewer faces than `/api/fonts` advertises.
pub async fn get_font(
    State(state): Shared,
    UrlPath(face_id): UrlPath<String>,
) -> Result<Response, ApiError> {
    let bytes = if let Some(bundled) = bundled_face(&face_id) {
        bundled.to_vec()
    } else {
        let resolved =
            state.resolve(&format!("{FONTS_DIR}/{face_id}")).map_err(ApiError::forbidden)?;
        fs::read(&resolved).map_err(ApiError::from_io)?
    };

    Ok((
        [(header::CONTENT_TYPE, "font/ttf"), (header::CACHE_CONTROL, IMMUTABLE)],
        bytes,
    )
        .into_response())
}

// ---------------------------------------------------------------- strings ---

/// `strings/{locale}.json`, as it is on disk.
///
/// A project with no `strings/` gets an empty table rather than a 404: a
/// single-locale project has no such directory at all, and a client that has to
/// branch on 404 to learn something normal is a client with a bug waiting in
/// it. A caption naming a key no table defines is reported by resolution, at
/// the slot that named it.
pub async fn get_strings(
    State(state): Shared,
    UrlPath(locale): UrlPath<String>,
) -> Result<Response, ApiError> {
    let locale = LocaleId::new(&locale)
        .map_err(|_| ApiError::Forbidden(format!("'{locale}' is not a BCP 47 tag")))?;

    let resolved =
        state.resolve(&format!("{STRINGS_DIR}/{locale}.json")).map_err(ApiError::forbidden)?;
    let bytes = fs::read(&resolved).unwrap_or_else(|_| b"{}".to_vec());

    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

// ----------------------------------------------------------------- export ---

#[derive(Debug, Deserialize)]
pub struct ExportTarget {
    locale: String,
    device: String,
    index: usize,
    #[serde(default)]
    slug: String,
}

/// Writes one exported frame where `fastlane deliver` expects it.
///
/// The naming scheme is read from the document rather than taken from the
/// request: it decides a directory layout, and a client that could name its own
/// would be able to write outside the one `out/` shape the CLI produces.
pub async fn post_export(
    State(state): Shared,
    Query(target): Query<ExportTarget>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let locale = LocaleId::new(&target.locale)
        .map_err(|_| ApiError::Forbidden(format!("'{}' is not a BCP 47 tag", target.locale)))?;
    let device = DeviceId::new(&target.device)
        .map_err(|_| ApiError::Forbidden(format!("'{}' is not a device id", target.device)))?;

    // Containment is decided here, at the choke point, before the sink is
    // asked to do anything. Otherwise every failure the sink reports — a full
    // disk, a read-only `out/` — comes back as "not yours to reach", which is
    // both wrong and the least actionable thing to tell someone.
    let directory = format!("{OUT_DIR}/{locale}/{device}");
    state.resolve(&directory).map_err(ApiError::forbidden)?;

    let sink = FsOutputSink::new(&state.root, naming_of(&state));
    let written = sink.write(
        &OutputTarget { locale, device, index: target.index, slug: target.slug },
        &body,
    );

    match written.output {
        Some(()) => Ok(StatusCode::NO_CONTENT),
        None => Err(ApiError::Internal(
            written
                .diagnostics
                .first()
                .map(|diagnostic| diagnostic.message.clone())
                .unwrap_or_else(|| "the frame could not be written".to_owned()),
        )),
    }
}

/// Writes the browser's review page where the CLI writes its own.
///
/// A route of its own rather than a shape of `/api/export`: that one runs the
/// document's naming scheme to decide a directory, and the sheet belongs at the
/// output root, above every locale. The body is HTML the WASM session built, so
/// this writes bytes and decides nothing about them — the same division as
/// every other write here.
pub async fn post_contact_sheet(State(state): Shared, body: Bytes) -> Result<StatusCode, ApiError> {
    let relative = format!("{OUT_DIR}/{CONTACT_SHEET}");
    let path = state.resolve(&relative).map_err(ApiError::forbidden)?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| ApiError::Internal(error.to_string()))?;
    }
    fs::write(&path, &body).map_err(|error| ApiError::Internal(error.to_string()))?;

    Ok(StatusCode::NO_CONTENT)
}

/// The document's own naming scheme, defaulted when it cannot be read — a
/// broken `scene.json` should not stop an export the editor already rendered.
fn naming_of(state: &ServeState) -> marquee_scene::NamingScheme {
    state
        .read_scene()
        .ok()
        .and_then(|(bytes, _)| serde_json::from_slice::<Scene>(&bytes).ok())
        .map(|scene| scene.output.naming)
        .unwrap_or_default()
}

// ----------------------------------------------------------------- shared ---

/// Every face this host can supply, with what the browser needs to choose
/// among them.
fn faces(state: &ServeState) -> Vec<FontFaceEntry> {
    let provider = FsFontProvider::new(&state.root);

    provider
        .sources()
        .0
        .into_iter()
        .filter_map(|face| {
            // Parsed one at a time: a face that will not parse is dropped from
            // the listing, and pooling them into one set would make the
            // surviving indices disagree with the ids.
            let mut set = FontSet::default();
            let id = set.add_face(Arc::clone(&face.bytes), 0).output?;
            let info = set.info(id);
            Some(FontFaceEntry {
                face_id: face.id,
                family: info.family.as_str().to_owned(),
                weight: info.weight,
                italic: info.italic,
                size: face.bytes.len() as u64,
            })
        })
        .collect()
}

/// Every asset under `shots/`, addressed the way the document addresses it.
fn walk_assets(directory: &Path, root: &Path) -> Vec<AssetEntry> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };

    let mut found = Vec::new();
    let mut paths: Vec<PathBuf> =
        entries.filter_map(Result::ok).map(|entry| entry.path()).collect();
    // Sorted so the listing is the same on every host, which is what makes an
    // upload index comparable between sessions.
    paths.sort();

    for path in paths {
        if path.is_dir() {
            found.extend(walk_assets(&path, root));
        } else if is_asset(&path)
            && let Ok(bytes) = fs::read(&path)
            && let Some(relative) = document_path(&path, root)
        {
            found.push(AssetEntry {
                path: relative,
                size: bytes.len() as u64,
                hash: AssetId::of(&bytes).to_hex(),
            });
        }
    }

    found
}

/// A filesystem path as the document spells it: project-relative, forward
/// slashes on every platform.
fn document_path(path: &Path, root: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    Some(relative.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
}

fn is_asset(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| ASSET_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()))
}

/// Bytes plus the revision that identifies them.
fn tagged(bytes: Vec<u8>, revision: &str, content_type: &'static str) -> Response {
    let mut response = ([(header::CONTENT_TYPE, content_type)], bytes).into_response();
    response.headers_mut().insert(header::ETAG, etag(revision));
    response
}

/// An `ETag` is a quoted string; `If-Match` arrives the same way. Comparing
/// them raw is how a revision silently never matches.
fn etag(revision: &str) -> header::HeaderValue {
    header::HeaderValue::from_str(&format!("\"{revision}\""))
        .unwrap_or_else(|_| header::HeaderValue::from_static("\"\""))
}

fn trimmed_etag(value: &str) -> String {
    value.trim().trim_matches('"').to_owned()
}

/// What a handler refuses with.
///
/// Deliberately few: this API reads and writes files, so the interesting
/// answers are "not yours to reach", "not there", and "you did not say which
/// revision you had".
#[derive(Debug)]
pub enum ApiError {
    Forbidden(String),
    NotFound(String),
    PreconditionRequired,
    Internal(String),
}

impl ApiError {
    fn forbidden(error: crate::paths::PathError) -> Self {
        Self::Forbidden(error.to_string())
    }

    fn from_io(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::NotFound(error.to_string()),
            _ => Self::Internal(error.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Forbidden(message) => (StatusCode::FORBIDDEN, message),
            Self::NotFound(message) => (StatusCode::NOT_FOUND, message),
            Self::PreconditionRequired => (
                StatusCode::PRECONDITION_REQUIRED,
                "If-Match is required — read the document before writing it".to_owned(),
            ),
            Self::Internal(message) => (StatusCode::INTERNAL_SERVER_ERROR, message),
        };

        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}
