//! `marquee serve` — the file bridge the editor runs on (§4.2).
//!
//! **This module renders nothing.** §2.2 puts rendering on the client, so the
//! server hosts files and gets out of the way: it reads and writes the project
//! directory, hashes what it hands over, and tells the browser when something
//! changed underneath it. Every pixel is produced by `marquee-wasm` in a
//! worker.
//!
//! # The trust boundary
//!
//! `/api/*` is an unauthenticated read *and write* filesystem API, and the spec
//! rules out an account system — so scope plus loopback binding is the entire
//! protection. Two rules follow, and both are load-bearing:
//!
//! * The listener binds `127.0.0.1` unless `--host` says otherwise, and saying
//!   otherwise prints a warning.
//! * Every path-bearing request goes through [`crate::paths::resolve_in_root`].
//!   `POST /api/asset` and `POST /api/export` are where a mistake becomes
//!   arbitrary file write, so traversal has its own tests rather than only the
//!   happy path being covered.

mod api;
mod mcp;
mod state;
mod watch;

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, get_service, post};
use marquee_render::assets::MAX_ENCODED_BYTES;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

pub use state::ServeState;

/// Where the listener binds unless told otherwise.
const LOOPBACK: &str = "127.0.0.1:8787";

/// How long the watcher waits for a file to stop changing before re-reading it.
///
/// Long enough to coalesce an editor's write burst, short enough that a save in
/// another window feels immediate.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(80);

/// Where `npm run build` puts the editor, relative to wherever it was found.
const BUNDLE_DIR: &str = "editor/dist";

/// The single page every path the app owns resolves to.
const INDEX: &str = "index.html";

pub struct ServeConfig {
    pub root: PathBuf,
    pub bind: SocketAddr,
    pub watch_debounce: Duration,
    /// The document `/api/scene` reads and writes.
    pub scene: String,
}

impl ServeConfig {
    /// The defaults, for a project directory.
    pub fn new(root: impl Into<PathBuf>, scene: impl Into<String>) -> io::Result<Self> {
        Ok(Self {
            root: root.into(),
            bind: LOOPBACK.parse().map_err(io::Error::other)?,
            watch_debounce: WATCH_DEBOUNCE,
            scene: scene.into(),
        })
    }
}

/// Serves until interrupted.
pub async fn run(config: ServeConfig) -> io::Result<()> {
    let state = Arc::new(ServeState::new(&config.root, &config.scene)?);
    let watcher = watch::spawn(Arc::clone(&state), config.watch_debounce)?;

    let listener = tokio::net::TcpListener::bind(config.bind).await?;
    println!("marquee serve — http://{}", listener.local_addr()?);
    if !config.bind.ip().is_loopback() {
        eprintln!(
            "warning: bound to {} — /api/* is an unauthenticated read/write API for {}",
            config.bind.ip(),
            config.root.display()
        );
    }

    let served = axum::serve(listener, router(state))
        .with_graceful_shutdown(interrupted())
        .await;

    // Held until the server stops: dropping the watcher stops the file
    // notifications, and doing that early would make `/ws` go quiet while the
    // editor is still connected.
    drop(watcher);
    served
}

/// Every route, plus the two headers §3.3 wants set from day one.
pub fn router(state: Arc<ServeState>) -> Router {
    let api = Router::new()
        .route("/api/project", get(api::project))
        .route("/api/schema", get(api::schema))
        .route("/api/scene", get(api::get_scene).put(api::put_scene))
        .route("/api/assets", get(api::list_assets))
        .route("/api/asset/{*path}", get(api::get_asset))
        .route("/api/asset", post(api::post_asset).layer(DefaultBodyLimit::max(MAX_ENCODED_BYTES)))
        .route("/api/fonts", get(api::list_fonts))
        .route("/api/fonts/{face_id}", get(api::get_font))
        .route("/api/strings/{locale}", get(api::get_strings))
        .route(
            "/api/export",
            post(api::post_export).layer(DefaultBodyLimit::max(MAX_ENCODED_BYTES)),
        )
        .route(
            "/api/contact-sheet",
            post(api::post_contact_sheet).layer(DefaultBodyLimit::max(MAX_ENCODED_BYTES)),
        )
        .route("/mcp", post(mcp::post))
        .route("/ws", get(watch::subscribe))
        .with_state(state);

    api.fallback_service(bundle()).layer(cross_origin_isolation())
}

/// The compiled editor, or a page explaining how to compile it.
///
/// A single-page app answers `index.html` for any path it owns, which is what
/// `ServeDir`'s fallback does. When no bundle is found — a fresh clone, or a
/// Rust-only checkout — the explanation page answers instead: a `serve` that
/// refuses to start until a JavaScript bundle exists is a worse failure than a
/// page naming the command to run.
///
/// Decided once, at startup. Building the bundle while the server runs needs a
/// restart, which is what the Vite dev server exists to make unnecessary.
fn bundle() -> MethodRouter {
    let Some(dist) = bundle_dir() else {
        return get(uncompiled);
    };

    get_service(ServeDir::new(&dist).fallback(ServeFile::new(dist.join(INDEX))))
}

/// Where the editor was built, searched next to the binary.
///
/// **Never inside the project directory.** The bundle ships with the tool, not
/// with the screenshots — and a project-relative lookup would let anything
/// dropped in a project folder serve its own JavaScript from a page that holds
/// unauthenticated `/api` access to that same folder.
///
/// Two candidates: beside the executable, which is how a release would be laid
/// out, and two levels up from it, which is where `target/release/marquee`
/// finds a repository checkout. A packaged build should embed the bundle
/// instead of looking for it at all.
fn bundle_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let beside = exe.parent()?;

    [beside.join(BUNDLE_DIR), beside.join("..").join("..").join(BUNDLE_DIR)]
        .into_iter()
        .find(|candidate| candidate.join(INDEX).is_file())
}

/// What a browser sees when the editor has not been built.
async fn uncompiled() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        concat!(
            "<!doctype html><meta charset=utf-8><title>marquee serve</title>",
            "<body style=\"font:16px/1.6 system-ui;max-width:34rem;margin:4rem auto\">",
            "<h1>The editor has not been built.</h1>",
            "<p>The API is running — this is only the page. From <code>editor/</code>:</p>",
            "<pre><code>npm install\nnpm run build:wasm\nnpm run build</code></pre>",
            "<p>Then reload.</p>",
        ),
    )
        .into_response()
}

/// COOP/COEP from day one (§3.3), even though nothing needs them yet.
///
/// They are free once the server is mandatory, and they keep the door open for
/// `SharedArrayBuffer` — so a future worker pool is a dependency change rather
/// than a re-architecture.
fn cross_origin_isolation() -> (
    SetResponseHeaderLayer<HeaderValue>,
    SetResponseHeaderLayer<HeaderValue>,
) {
    (
        SetResponseHeaderLayer::overriding(
            header::HeaderName::from_static("cross-origin-opener-policy"),
            HeaderValue::from_static("same-origin"),
        ),
        SetResponseHeaderLayer::overriding(
            header::HeaderName::from_static("cross-origin-embedder-policy"),
            HeaderValue::from_static("require-corp"),
        ),
    )
}

/// Ctrl-C, and on Unix a terminated service as well.
async fn interrupted() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        // A service manager sends SIGTERM, never Ctrl-C. Without this the
        // shutdown is a kill, and the watcher thread and any in-flight write
        // stop wherever they happen to be.
        let Ok(mut terminated) = signal(SignalKind::terminate()) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminated.recv() => {}
        }
    }

    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;
    use crate::serve::state::revision_of;
    use axum::body::{Body, to_bytes};
    use axum::http::{HeaderMap, Request, StatusCode};
    use marquee_render::AssetId;
    use marquee_scene::Scene;
    use tower::ServiceExt;

    const SCENE: &[u8] = br#"{"version":1,"output":{"devices":["iphone-6.9"]},"frames":[{}]}"#;

    /// A 2×2 PNG. Encoded here so the fixture belongs to the test.
    fn png() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([90, 140, 255, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("the fixture encodes");
        bytes
    }

    fn served(project: &Project) -> Router {
        let state =
            Arc::new(ServeState::new(project.path(), "scene.json").expect("the directory exists"));
        router(state)
    }

    /// Drives the router directly — no socket, no port, no ordering between
    /// tests.
    async fn call(project: &Project, request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
        let response = served(project).oneshot(request).await.expect("the router answers");
        let status = response.status();
        let headers = response.headers().clone();
        let body = to_bytes(response.into_body(), usize::MAX).await.expect("a body");
        (status, headers, body.to_vec())
    }

    fn get(path: &str) -> Request<Body> {
        Request::builder().uri(path).body(Body::empty()).expect("a valid request")
    }


    /// A JSON-RPC body, the way an MCP client sends one.
    fn post_json(path: &str, body: &'static str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(path)
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .expect("a valid request")
    }

    fn revision_from(headers: &HeaderMap) -> String {
        headers
            .get(axum::http::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.trim_matches('"').to_owned())
            .expect("every document response carries its revision")
    }

    #[tokio::test]
    async fn the_document_comes_back_with_the_revision_that_identifies_it() {
        let project = Project::new("serve-get-scene");
        project.write("scene.json", SCENE);

        let (status, headers, body) = call(&project, get("/api/scene")).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, SCENE);
        assert_eq!(revision_from(&headers), revision_of(SCENE));
    }

    #[tokio::test]
    async fn a_project_with_no_document_yet_reports_it_missing() {
        let project = Project::new("serve-no-scene");

        let (status, _, _) = call(&project, get("/api/scene")).await;

        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_write_carrying_the_current_revision_lands() {
        let project = Project::new("serve-put-scene");
        project.write("scene.json", SCENE);
        let updated = br#"{"version":1,"output":{"devices":["ipad-13"]},"frames":[{}]}"#;

        let request = Request::builder()
            .method("PUT")
            .uri("/api/scene")
            .header("If-Match", format!("\"{}\"", revision_of(SCENE)))
            .body(Body::from(updated.to_vec()))
            .expect("a valid request");
        let (status, headers, _) = call(&project, request).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(revision_from(&headers), revision_of(updated));
        assert_eq!(
            std::fs::read(project.path().join("scene.json")).expect("readable"),
            updated,
            "the server is the sole writer"
        );
    }

    /// Phase 2 has no undo, so silently discarding either side is
    /// unrecoverable. The conflict prompt needs both revisions, and a second
    /// round trip to fetch the other one could race again.
    #[tokio::test]
    async fn a_write_against_a_stale_revision_conflicts_and_returns_the_current_document() {
        let project = Project::new("serve-put-stale");
        project.write("scene.json", SCENE);

        let request = Request::builder()
            .method("PUT")
            .uri("/api/scene")
            .header("If-Match", "\"0000000000000000000000000000000000000000000000000000000000000000\"")
            .body(Body::from("{}"))
            .expect("a valid request");
        let (status, headers, body) = call(&project, request).await;

        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body, SCENE, "the prompt shows what is on disk");
        assert_eq!(revision_from(&headers), revision_of(SCENE));
        assert_eq!(
            std::fs::read(project.path().join("scene.json")).expect("readable"),
            SCENE,
            "and nothing was overwritten"
        );
    }

    /// A PUT with no revision is an editor that never read the document.
    /// Letting it through is how work from another window disappears.
    #[tokio::test]
    async fn a_write_with_no_revision_at_all_is_refused() {
        let project = Project::new("serve-put-bare");
        project.write("scene.json", SCENE);

        let request = Request::builder()
            .method("PUT")
            .uri("/api/scene")
            .body(Body::from("{}"))
            .expect("a valid request");
        let (status, _, _) = call(&project, request).await;

        assert_eq!(status, StatusCode::PRECONDITION_REQUIRED);
    }

    #[tokio::test]
    async fn the_asset_index_is_hashes_rather_than_bytes() {
        let project = Project::new("serve-assets");
        let bytes = png();
        project.write("shots/en-US/01.png", &bytes);

        let (status, _, body) = call(&project, get("/api/assets")).await;

        assert_eq!(status, StatusCode::OK);
        let listed: Vec<serde_json::Value> = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(listed.len(), 1, "one screenshot was written");
        assert_eq!(listed[0]["path"], "shots/en-US/01.png", "as the document addresses it");
        assert_eq!(listed[0]["hash"], AssetId::of(&bytes).to_hex());
        assert_eq!(listed[0]["size"], bytes.len());
    }

    #[tokio::test]
    async fn an_asset_comes_back_as_the_bytes_that_were_written() {
        let project = Project::new("serve-asset-get");
        let bytes = png();
        project.write("shots/en-US/01.png", &bytes);

        let (status, _, body) = call(&project, get("/api/asset/shots/en-US/01.png")).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, bytes);
    }

    #[tokio::test]
    async fn a_dropped_screenshot_is_written_before_the_document_names_it() {
        let project = Project::new("serve-asset-post");
        let bytes = png();

        let request = Request::builder()
            .method("POST")
            .uri("/api/asset?path=shots/en-US/02.png")
            .body(Body::from(bytes.clone()))
            .expect("a valid request");
        let (status, _, body) = call(&project, request).await;

        assert_eq!(status, StatusCode::CREATED);
        let entry: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(entry["hash"], AssetId::of(&bytes).to_hex());
        assert_eq!(
            std::fs::read(project.path().join("shots/en-US/02.png")).expect("readable"),
            bytes
        );
    }

    // ---- containment. `/api/*` is unauthenticated, so these are the tests
    // that matter most in this file. Traversal gets its own cases on every
    // path-bearing route, not just the happy path.

    #[tokio::test]
    async fn reading_an_asset_outside_the_project_is_refused() {
        let project = Project::new("serve-asset-escape");

        let (status, _, _) = call(&project, get("/api/asset/../../../etc/passwd")).await;

        assert_eq!(status, StatusCode::FORBIDDEN, "refused by the choke point, not by chance");
    }

    /// The route a mistake turns into arbitrary file write.
    #[tokio::test]
    async fn writing_an_asset_outside_the_project_is_refused() {
        let project = Project::new("serve-post-escape");
        let outside = project.path().parent().expect("a parent").join("marquee-escaped.png");
        let _ = std::fs::remove_file(&outside);

        let request = Request::builder()
            .method("POST")
            .uri("/api/asset?path=../marquee-escaped.png")
            .body(Body::from(png()))
            .expect("a valid request");
        let (status, _, _) = call(&project, request).await;

        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!outside.exists(), "nothing was written outside the project");
    }

    /// A store screenshot is routinely larger than the framework's 2 MB
    /// default, so an upload path that never raised the limit would reject the
    /// only files it exists to accept. The ceiling is the renderer's own — the
    /// server refuses exactly what the decoder would.
    #[tokio::test]
    async fn a_screenshot_larger_than_the_frameworks_default_is_accepted() {
        let project = Project::new("serve-large-upload");
        let mut large = png();
        large.resize(3 * 1024 * 1024, 0);

        let request = Request::builder()
            .method("POST")
            .uri("/api/asset?path=shots/en-US/big.png")
            .body(Body::from(large.clone()))
            .expect("a valid request");
        let (status, _, _) = call(&project, request).await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(
            std::fs::read(project.path().join("shots/en-US/big.png")).expect("readable").len(),
            large.len()
        );
    }

    #[tokio::test]
    async fn an_upload_beyond_what_the_renderer_would_decode_is_refused() {
        let project = Project::new("serve-huge-upload");

        let request = Request::builder()
            .method("POST")
            .uri("/api/asset?path=shots/en-US/huge.png")
            .body(Body::from(vec![0u8; MAX_ENCODED_BYTES + 1]))
            .expect("a valid request");
        let (status, _, _) = call(&project, request).await;

        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert!(!project.path().join("shots/en-US/huge.png").exists());
    }

    #[tokio::test]
    async fn uploading_something_that_is_not_an_image_is_refused() {
        let project = Project::new("serve-post-executable");

        let request = Request::builder()
            .method("POST")
            .uri("/api/asset?path=shots/en-US/payload.exe")
            .body(Body::from("MZ"))
            .expect("a valid request");
        let (status, _, _) = call(&project, request).await;

        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!project.path().join("shots/en-US/payload.exe").exists());
    }

    #[tokio::test]
    async fn reading_a_font_outside_the_fonts_directory_is_refused() {
        let project = Project::new("serve-font-escape");

        let (status, _, _) = call(&project, get("/api/fonts/..%2f..%2fscene.json")).await;

        assert_eq!(status, StatusCode::FORBIDDEN, "refused by the choke point, not by chance");
    }

    // ---- the rest of the surface

    /// Written as a loop over the listing rather than against a face id: the
    /// browser fetches *everything* `/api/fonts` advertises, so a face that is
    /// listed and cannot be downloaded is a face the preview silently renders
    /// without — and the count in the test beside this one can be updated
    /// without noticing that the second entry was never fetched.
    #[tokio::test]
    async fn every_listed_face_can_be_downloaded() {
        let project = Project::new("serve-fonts-all");

        let (_, _, listed) = call(&project, get("/api/fonts")).await;
        let listed: Vec<serde_json::Value> = serde_json::from_slice(&listed).expect("JSON");
        assert!(!listed.is_empty(), "there is always at least the bundled sans");

        for face in &listed {
            let face_id = face["face_id"].as_str().expect("a face id");

            let (status, _, bytes) =
                call(&project, get(&format!("/api/fonts/{face_id}"))).await;

            assert_eq!(status, StatusCode::OK, "{face_id} is listed but not downloadable");
            assert_eq!(
                bytes.len() as u64,
                face["size"].as_u64().expect("a size"),
                "{face_id} served bytes that are not the face it was listed as"
            );
        }
    }

    #[tokio::test]
    async fn the_bundled_face_is_listed_and_downloadable() {
        let project = Project::new("serve-fonts");

        let (_, _, listed) = call(&project, get("/api/fonts")).await;
        let listed: Vec<serde_json::Value> = serde_json::from_slice(&listed).expect("JSON");
        assert_eq!(listed.len(), 2, "a project with no fonts/ has the two bundled faces");
        let face_id = listed[0]["face_id"].as_str().expect("a face id").to_owned();

        let (status, headers, bytes) =
            call(&project, get(&format!("/api/fonts/{face_id}"))).await;

        assert_eq!(listed[0]["family"], "Noto Sans");
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bytes, marquee_render::bundled::NOTO_SANS);
        assert!(
            headers
                .get(axum::http::header::CACHE_CONTROL)
                .is_some_and(|value| value.to_str().unwrap_or_default().contains("immutable")),
            "a face never changes under its id"
        );
    }

    #[tokio::test]
    async fn a_string_table_comes_back_as_it_is_on_disk() {
        let project = Project::new("serve-strings");
        project.write("strings/de-DE.json", br#"{"caption.1":"Jedes Wort"}"#);

        let (status, _, body) = call(&project, get("/api/strings/de-DE")).await;

        assert_eq!(status, StatusCode::OK);
        let table: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(table["caption.1"], "Jedes Wort");
    }

    /// A single-locale project has no `strings/` at all. Making the client
    /// branch on a 404 to learn something normal is a bug waiting in it.
    #[tokio::test]
    async fn a_project_with_no_strings_gets_an_empty_table() {
        let project = Project::new("serve-strings-absent");

        let (status, _, body) = call(&project, get("/api/strings/en-US")).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"{}");
    }

    #[tokio::test]
    async fn the_project_description_names_the_document_and_the_devices() {
        let project = Project::new("serve-project");
        project.write("scene.json", SCENE);

        let (status, _, body) = call(&project, get("/api/project")).await;

        assert_eq!(status, StatusCode::OK);
        let info: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(info["scene_path"], "scene.json");
        assert!(!info["devices"].as_array().expect("devices").is_empty());
        assert!(!info["font_index"].as_array().expect("fonts").is_empty());
    }

    #[tokio::test]
    async fn the_route_publishes_the_same_schema_the_driver_does() {
        let project = Project::new("serve-schema");

        let (status, _, body) = call(&project, get("/api/schema")).await;

        assert_eq!(status, StatusCode::OK);
        let served: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(served, serde_json::to_value(Scene::json_schema()).expect("serializes"));
    }

    #[tokio::test]
    async fn an_exported_frame_lands_where_fastlane_expects_it() {
        let project = Project::new("serve-export");
        project.write("scene.json", SCENE);

        let request = Request::builder()
            .method("POST")
            .uri("/api/export?locale=en-US&device=iphone-6.9&index=0&slug=Every+word")
            .body(Body::from(png()))
            .expect("a valid request");
        let (status, _, _) = call(&project, request).await;

        assert_eq!(status, StatusCode::NO_CONTENT);
        let written: Vec<_> = std::fs::read_dir(project.path().join("out/en-US/iphone-6.9"))
            .expect("§10's layout, produced by the same sink the CLI uses")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(written, vec!["1_every-word.png"], "fastlane's naming, one-based");
    }

    /// The second route where a path mistake becomes arbitrary file write. The
    /// locale and device become directory names, so they are the input to
    /// check.
    #[tokio::test]
    async fn an_export_aimed_outside_the_project_is_refused() {
        let project = Project::new("serve-export-escape");
        project.write("scene.json", SCENE);
        let outside = project.path().parent().expect("a parent").join("marquee-exported.png");
        let _ = std::fs::remove_file(&outside);

        let request = Request::builder()
            .method("POST")
            .uri("/api/export?locale=../..&device=iphone-6.9&index=0&slug=x")
            .body(Body::from(png()))
            .expect("a valid request");
        let (status, _, _) = call(&project, request).await;

        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!outside.exists(), "nothing was written outside the project");
    }

    /// §3.3 wants these from day one — free once the server is mandatory, and
    /// they keep a future worker pool a dependency change rather than a
    /// re-architecture.
    #[tokio::test]
    async fn every_response_is_cross_origin_isolated() {
        let project = Project::new("serve-coop");
        project.write("scene.json", SCENE);

        let (_, headers, _) = call(&project, get("/api/scene")).await;

        assert_eq!(headers["cross-origin-opener-policy"], "same-origin");
        assert_eq!(headers["cross-origin-embedder-policy"], "require-corp");
    }

    /// A Rust-only checkout is the normal state of this repository right now.
    /// The server has to start and say why the page is not there.
    #[tokio::test]
    async fn a_project_with_no_built_editor_is_told_how_to_build_it() {
        let project = Project::new("serve-unbuilt");

        let (status, headers, body) = call(&project, get("/")).await;

        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(headers["content-type"].to_str().expect("text").starts_with("text/html"));
        assert!(String::from_utf8_lossy(&body).contains("npm run build"));
    }

    #[test]
    fn the_listener_binds_loopback_unless_told_otherwise() {
        let project = Project::new("serve-bind");

        let config = ServeConfig::new(project.path(), "scene.json").expect("configures");

        assert!(config.bind.ip().is_loopback(), "/api/* is an unauthenticated write API");
    }

    /// §4.2's route table is complete only as of Phase 6, and this is the route
    /// that completes it. The same dispatch the stdio transport drives, so this
    /// asserts the wiring rather than the tools.
    #[tokio::test]
    async fn the_mcp_route_answers_a_tools_call() {
        let project = Project::new("serve-mcp");

        let (status, headers, body) = call(
            &project,
            post_json(
                "/mcp",
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_devices"}}"#,
            ),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert!(
            headers
                .get(axum::http::header::CONTENT_TYPE)
                .is_some_and(|value| value.to_str().unwrap_or_default().contains("json")),
            "a JSON-RPC client branches on this"
        );
        let answer: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(answer["id"], serde_json::json!(1));
        let text = answer["result"]["content"][0]["text"].as_str().expect("a text block");
        assert!(text.contains("iphone-6.9"), "{text}");
    }

    /// A notification has no reply, over HTTP as over stdio. Answering one
    /// leaves a client holding a response it cannot match to any call.
    #[tokio::test]
    async fn a_notification_over_http_is_accepted_with_no_body() {
        let project = Project::new("serve-mcp-notify");

        let (status, _, body) = call(
            &project,
            post_json("/mcp", r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
        )
        .await;

        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(body.is_empty(), "a notification has no reply");
    }

    /// A broken body must not take the file bridge down with it — the editor is
    /// on the same server.
    #[tokio::test]
    async fn a_malformed_mcp_body_is_answered_rather_than_dropped() {
        let project = Project::new("serve-mcp-broken");

        let (status, _, body) = call(&project, post_json("/mcp", "{ not json")).await;

        assert_eq!(status, StatusCode::OK, "JSON-RPC reports parse errors in-band");
        let answer: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(answer["error"]["code"], serde_json::json!(-32700));
    }
}
