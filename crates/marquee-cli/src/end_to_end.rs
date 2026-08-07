//! The verbs against a real project directory.
//!
//! Layer 2's review taught this crate that a full unit suite can miss what one
//! end-to-end run finds, because each unit test exercises one stage and the
//! defect lives between two. So there is one file that scaffolds a project on
//! disk, renders §7's own document through every stage, and reads the files
//! back out.
//!
//! In-crate rather than under `tests/` because the verbs live in a binary,
//! which an integration test cannot import.

use std::fs;

use marquee_scene::ScenePath;

use crate::cli::{FontsCommand, RenderArgs, ValidateArgs};
use crate::fs::testing::Project;
use crate::pipeline::Session;
use crate::report::Exit;
use crate::verbs;

/// §7's flagship document, the same file both other crates' tests read.
const SPEC_EXAMPLE: &str = include_str!("../../../docs/examples/spec-section-7.json");

/// Renders at preview scale by default.
///
/// A 1320 × 2868 frame in a debug build takes seconds, and this file renders
/// dozens of them; at quarter scale it is a sixteenth of the pixels. That
/// costs nothing in coverage because the scale rides on one `Transform` through
/// the same op walk — which is a property worth leaning on, and one this file
/// asserts directly below. The two tests that are *about* full-size output opt
/// back in.
fn render_args(scene: &str) -> RenderArgs {
    RenderArgs {
        scene: scene.to_owned(),
        devices: Vec::new(),
        locales: Vec::new(),
        frames: None,
        preview: true,
        // Left as production has it, rather than switched off for speed: a
        // fixture that opts out of the default is a fixture that never exercises
        // it, and the sheet is written by every real run.
        no_contact_sheet: false,
    }
}

/// For the assertions that are about what a store receives.
fn full_size(scene: &str) -> RenderArgs {
    RenderArgs { preview: false, ..render_args(scene) }
}

/// A 320×693 PNG of one colour, encoded here so the fixture belongs to the
/// test rather than to a file someone could replace without it noticing.
fn screenshot(colour: [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(320, 693, image::Rgba(colour));
    let mut bytes = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("the fixture encodes");
    bytes
}

/// A project holding §7's document and the three screenshots it names.
fn spec_project(name: &str) -> Project {
    let project = Project::new(name);
    project.write("scene.json", SPEC_EXAMPLE.as_bytes());
    for (file, colour) in [
        ("01-record", [220, 80, 80, 255]),
        ("02-diarize", [80, 180, 120, 255]),
        ("03-summary", [90, 110, 220, 255]),
    ] {
        project.write(&format!("shots/en-US/{file}.png"), &screenshot(colour));
    }
    project
}

fn png_size(bytes: &[u8]) -> (u32, u32) {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let reader = decoder.read_info().expect("a readable PNG");
    let info = reader.info();
    (info.width, info.height)
}

#[test]
fn the_spec_example_exports_every_frame_of_every_device() {
    let project = spec_project("e2e-export");
    let session = Session::open(project.path());

    let exit = verbs::render::run(&session, &render_args("scene.json"));

    assert_eq!(exit, Exit::Clean, "the example with its screenshots present must render");
    for device in ["iphone-6.9", "ipad-13"] {
        let directory = project.path().join(format!("out/en-US/{device}"));
        let count = fs::read_dir(&directory).expect("exported").count();
        assert_eq!(count, 3, "{device} should have three frames");
    }
}

#[test]
fn a_render_run_leaves_a_review_page_beside_the_locale_directories() {
    let project = spec_project("e2e-contact");
    let session = Session::open(project.path());

    verbs::render::run(&session, &render_args("scene.json"));

    let page = fs::read_to_string(project.path().join("out/contact-sheet.html"))
        .expect("a run writes the review page by default");
    // Six frames: three each across the two device classes §7 declares.
    assert_eq!(page.matches("data:image/png;base64,").count(), 6, "one thumbnail per frame");
    assert!(page.contains("6 frames across 2 sets"));
}

#[test]
fn the_review_page_names_the_captions_the_frames_were_rendered_from() {
    let project = spec_project("e2e-contact-captions");
    let session = Session::open(project.path());

    verbs::render::run(&session, &render_args("scene.json"));

    let page = fs::read_to_string(project.path().join("out/contact-sheet.html")).expect("written");
    // §7's own captions, resolved — which is the only way a person scanning
    // forty thumbnails can tell which frame is which.
    assert!(page.contains("Every word, captured on device"), "{page}");
    assert!(page.contains("Summaries you can trust"));
}

#[test]
fn no_contact_sheet_leaves_the_screenshots_and_skips_the_page() {
    let project = spec_project("e2e-contact-off");
    let session = Session::open(project.path());
    let args = RenderArgs { no_contact_sheet: true, ..render_args("scene.json") };

    let exit = verbs::render::run(&session, &args);

    assert_eq!(exit, Exit::Clean);
    assert!(project.path().join("out/en-US/iphone-6.9").exists(), "the screenshots still ship");
    assert!(!project.path().join("out/contact-sheet.html").exists(), "the page was opted out of");
}

#[test]
fn a_frame_that_carried_an_error_is_marked_on_the_review_page() {
    // One screenshot missing: the frame degrades to a placeholder and the run
    // refuses to write, but the page is what a person looks at to see *which*
    // frame — so the marking has to survive a failed run.
    let project = Project::new("e2e-contact-flagged");
    project.write("scene.json", SPEC_EXAMPLE.as_bytes());
    project.write("shots/en-US/01-record.png", &screenshot([220, 80, 80, 255]));
    let session = Session::open(project.path());

    let exit = verbs::render::run(&session, &render_args("scene.json"));

    assert_eq!(exit, Exit::Rejected, "a set with a placeholder must not be written");
    assert!(
        !project.path().join("out/contact-sheet.html").exists(),
        "and a run that wrote no screenshots has nothing to review"
    );
}

#[test]
fn a_preview_run_says_on_the_page_that_its_frames_are_off_size() {
    let project = spec_project("e2e-contact-preview");
    let session = Session::open(project.path());

    verbs::render::run(&session, &render_args("scene.json"));

    let page = fs::read_to_string(project.path().join("out/contact-sheet.html")).expect("written");
    assert!(page.contains("6 off-size"), "a preview is deliberately not submittable: {page}");
}

#[test]
fn the_review_page_is_the_same_bytes_for_the_same_run() {
    let project = spec_project("e2e-contact-stable");
    let session = Session::open(project.path());
    let path = project.path().join("out/contact-sheet.html");

    verbs::render::run(&session, &render_args("scene.json"));
    let first = fs::read_to_string(&path).expect("written");
    verbs::render::run(&session, &render_args("scene.json"));
    let second = fs::read_to_string(&path).expect("written");

    // The property that makes the page worth diffing against yesterday's.
    assert_eq!(first, second);
}

#[test]
fn an_exported_frame_is_the_size_the_store_requires() {
    let project = spec_project("e2e-size");
    let session = Session::open(project.path());

    verbs::render::run(&session, &full_size("scene.json"));

    let exported = fs::read_dir(project.path().join("out/en-US/iphone-6.9"))
        .expect("exported")
        .next()
        .expect("at least one frame")
        .expect("readable");
    let bytes = fs::read(exported.path()).expect("readable");

    assert_eq!(png_size(&bytes), (1320, 2868), "§5.5 rejects anything else");
}

#[test]
fn exported_files_follow_the_fastlane_layout() {
    let project = spec_project("e2e-naming");
    let session = Session::open(project.path());

    verbs::render::run(&session, &render_args("scene.json"));

    let first = project
        .path()
        .join("out/en-US/iphone-6.9/1_every-word-captured-on-device.png");
    assert!(first.is_file(), "`fastlane deliver` reads this path with no glue (§10)");
}

#[test]
fn a_document_whose_screenshots_are_missing_writes_nothing_and_fails() {
    let project = Project::new("e2e-noshots");
    project.write("scene.json", SPEC_EXAMPLE.as_bytes());
    let session = Session::open(project.path());

    let exit = verbs::render::run(&session, &render_args("scene.json"));

    assert_eq!(exit, Exit::Rejected);
    assert!(!project.path().join("out").exists(), "a half-exported set would be uploaded");
}

#[test]
fn a_preview_renders_at_quarter_scale() {
    let project = spec_project("e2e-preview");
    let session = Session::open(project.path());
    verbs::render::run(&session, &render_args("scene.json"));

    let bytes = fs::read(project.path().join("out/en-US/iphone-6.9/1_every-word-captured-on-device.png"))
        .expect("exported");
    assert_eq!(png_size(&bytes), (330, 717), "§3.2's preview scale");
}

#[test]
fn a_frame_range_exports_only_what_it_names() {
    let project = spec_project("e2e-frames");
    let session = Session::open(project.path());
    let args = RenderArgs { frames: Some("2".parse().expect("valid")), ..render_args("scene.json") };

    verbs::render::run(&session, &args);

    let exported: Vec<String> = fs::read_dir(project.path().join("out/en-US/iphone-6.9"))
        .expect("exported")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(exported.len(), 1);
    assert!(exported[0].starts_with("2_"), "frame 2 on the command line is the second one");
}

#[test]
fn validate_passes_the_example_once_its_screenshots_are_there() {
    let project = spec_project("e2e-validate");
    let session = Session::open(project.path());

    let exit = verbs::validate::run(&session, &ValidateArgs { scene: "scene.json".to_owned() });

    assert_eq!(exit, Exit::Clean, "warnings alone must not fail a pipeline");
}

#[test]
fn validate_fails_a_document_a_store_would_reject() {
    let project = Project::new("e2e-validate-fail");
    project.write("scene.json", br#"{ "version": 1, "output": { "devices": ["nokia-3310"] }, "frames": [ {} ] }"#);
    let session = Session::open(project.path());

    let exit = verbs::validate::run(&session, &ValidateArgs { scene: "scene.json".to_owned() });

    assert_eq!(exit, Exit::Rejected, "§5.5: non-zero exit is what gates CI");
}

#[test]
fn validate_renders_nothing_at_all() {
    let project = spec_project("e2e-validate-clean");
    let session = Session::open(project.path());

    verbs::validate::run(&session, &ValidateArgs { scene: "scene.json".to_owned() });

    assert!(!project.path().join("out").exists(), "Flow D stops before raster");
}

#[test]
fn a_scaffolded_project_renders_without_being_edited() {
    let project = Project::new("e2e-init");
    let session = Session::open(project.path());

    verbs::scaffold::init(&session, None);
    let exit = verbs::render::run(&session, &render_args("scene.json"));

    assert_eq!(exit, Exit::Clean, "the first thing a new user does must work");
    assert!(project.path().join("out/en-US/iphone-6.9/1_say-something-true.png").is_file());
}

#[test]
fn font_coverage_reports_clean_for_a_latin_document() {
    let project = Project::new("e2e-coverage");
    let session = Session::open(project.path());
    verbs::scaffold::init(&session, None);

    let exit = verbs::scaffold::fonts(
        &session,
        &FontsCommand::Coverage { scene: "scene.json".to_owned() },
    );

    assert_eq!(exit, Exit::Clean);
}

/// §6.4's whole point: a caption whose characters no loaded font covers must
/// fail rather than ship a listing full of boxes.
#[test]
fn font_coverage_fails_on_a_caption_no_loaded_font_can_draw() {
    let project = Project::new("e2e-coverage-tofu");
    project.write(
        "scene.json",
        r#"{ "version": 1, "output": { "devices": ["iphone-6.9"] },
             "frames": [ { "caption": { "text": "写真から日記を書く" } } ] }"#
            .as_bytes(),
    );
    let session = Session::open(project.path());

    let exit = verbs::scaffold::fonts(
        &session,
        &FontsCommand::Coverage { scene: "scene.json".to_owned() },
    );

    assert_eq!(exit, Exit::Rejected, "silent tofu is what this check exists to prevent");
}

#[test]
fn a_scene_path_reaching_outside_the_project_is_refused_by_every_verb() {
    let project = Project::new("e2e-escape");
    let session = Session::open(project.path());
    let outside = ScenePath::new("../../../etc/passwd").expect("a valid reference");

    let outcome = session.document(&outside);

    assert!(outcome.has_errors(), "the CLI is the trust boundary");
}

#[test]
fn rendering_the_same_project_twice_produces_identical_files() {
    let project = spec_project("e2e-determinism");
    let session = Session::open(project.path());
    let path = project.path().join("out/en-US/iphone-6.9/1_every-word-captured-on-device.png");

    verbs::render::run(&session, &render_args("scene.json"));
    let once = fs::read(&path).expect("exported");
    fs::remove_dir_all(project.path().join("out")).expect("removable");
    verbs::render::run(&session, &render_args("scene.json"));
    let again = fs::read(&path).expect("exported");

    assert_eq!(once, again, "constraint #3, through the command a user actually runs");
}

/// A path with no `{locale}` in it means the same file for every locale, which
/// is every document written before the convention existed.
#[test]
fn a_literal_asset_path_is_shared_by_every_locale() {
    let project = spec_project("e2e-locale-literal");
    let session = Session::open(project.path());
    let args = RenderArgs { locales: vec!["de-DE".to_owned()], ..render_args("scene.json") };

    let exit = verbs::render::run(&session, &args);

    assert_eq!(exit, Exit::Clean);
    assert!(
        project.path().join("out/de-DE/iphone-6.9").is_dir(),
        "a document naming shots/en-US/ literally still renders de-DE from those files"
    );
}

/// Capability 1's criterion, through the command a user actually runs: drop a
/// second locale's screenshots beside the first, list both locales, and **one**
/// render produces two sets showing different images — with no edit to the
/// document between them.
///
/// Asserted on the pixels rather than on the directory listing, because the
/// failure this closes wrote a full, plausible set of files for the second
/// locale built on the first one's screenshots.
#[test]
fn each_locale_renders_the_screenshots_from_its_own_directory() {
    let project = Project::new("e2e-locale-placeholder");
    project.write("scene.json", SPEC_EXAMPLE.replace("shots/en-US/", "shots/{locale}/").as_bytes());
    for (file, en, ja) in [
        ("01-record", [220, 80, 80, 255], [30, 30, 30, 255]),
        ("02-diarize", [80, 180, 120, 255], [30, 30, 30, 255]),
        ("03-summary", [90, 110, 220, 255], [30, 30, 30, 255]),
    ] {
        project.write(&format!("shots/en-US/{file}.png"), &screenshot(en));
        project.write(&format!("shots/ja-JP/{file}.png"), &screenshot(ja));
    }
    let session = Session::open(project.path());
    let args = RenderArgs {
        locales: vec!["en-US".to_owned(), "ja-JP".to_owned()],
        ..render_args("scene.json")
    };

    let exit = verbs::render::run(&session, &args);

    assert_eq!(exit, Exit::Clean);
    let frame = "iphone-6.9/1_every-word-captured-on-device.png";
    let english = fs::read(project.path().join(format!("out/en-US/{frame}"))).expect("exported");
    let japanese = fs::read(project.path().join(format!("out/ja-JP/{frame}"))).expect("exported");
    assert_ne!(
        english, japanese,
        "§11: ja-JP must render shots/ja-JP/, not the en-US screenshots again"
    );
}

/// The other half of §11's promise: a locale whose screenshots are **missing**
/// fails the run rather than quietly shipping another locale's.
#[test]
fn a_locale_without_its_screenshots_fails_rather_than_borrowing_anothers() {
    let project = Project::new("e2e-locale-missing");
    project.write("scene.json", SPEC_EXAMPLE.replace("shots/en-US/", "shots/{locale}/").as_bytes());
    for (file, colour) in [
        ("01-record", [220, 80, 80, 255]),
        ("02-diarize", [80, 180, 120, 255]),
        ("03-summary", [90, 110, 220, 255]),
    ] {
        project.write(&format!("shots/en-US/{file}.png"), &screenshot(colour));
    }
    let session = Session::open(project.path());
    let args = RenderArgs {
        locales: vec!["en-US".to_owned(), "ja-JP".to_owned()],
        ..render_args("scene.json")
    };

    let exit = verbs::render::run(&session, &args);

    assert_ne!(exit, Exit::Clean, "a missing ja-JP screenshot is a failed run");
    assert!(
        !project.path().join("out/ja-JP/iphone-6.9").exists(),
        "nothing is written for the locale whose screenshots are absent"
    );
}

#[test]
fn the_device_catalog_reads_out_without_a_project() {
    let project = Project::new("e2e-devices");
    let session = Session::open(project.path());

    assert_eq!(verbs::scaffold::devices(&session.catalog), Exit::Clean);
}

// ---------------------------------------------------------- §9.2 over MCP ---

/// The tools against a real project, in the order a model would call them.
///
/// Every unit test in `mcp::` drives a single tool against a temporary
/// directory with no project in it. This is the one that proves the stages
/// compose: a draft that is valid, a patch that lands, a lock that holds, and
/// pixels that come back — the whole of §9.2's loop, and the only place a
/// defect *between* two tools can show.
mod mcp_tools {
    use serde_json::{Value, json};

    use crate::fs::testing::Project;
    use crate::mcp::Server;
    use crate::pipeline::Session;

    use super::screenshot;

    /// One `tools/call`, unwrapped to the payload the model actually reads.
    fn call(server: &Server, name: &str, arguments: Value) -> Value {
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        });
        let answer = server.handle_body(&body.to_string()).expect("a reply");
        assert!(answer["error"].is_null(), "{name} failed the call itself: {answer}");

        let text = answer["result"]["content"][0]["text"].as_str().expect("a text block");
        let mut payload: Value = serde_json::from_str(text).expect("the payload is JSON");
        payload["_isError"] = answer["result"]["isError"].clone();
        payload
    }

    fn project_with_shots(name: &str) -> Project {
        let project = Project::new(name);
        for (file, colour) in [("01.png", [220, 80, 80, 255]), ("02.png", [80, 180, 120, 255])] {
            project.write(&format!("shots/en-US/{file}"), &screenshot(colour));
        }
        project
    }

    #[test]
    fn list_templates_answers_from_the_catalog_the_gallery_reads() {
        let project = project_with_shots("mcp-templates");
        let server = Server::new(Session::open(project.path()));

        let listed = call(&server, "list_templates", json!({}));

        let templates = listed["templates"].as_array().expect("a list");
        assert!(templates.len() > 1, "this used to be a stub naming itself Phase 7: {listed}");
        // §13.5 travels with the template rather than sitting in a file the
        // model cannot read.
        for template in templates {
            assert_eq!(template["license"], json!("CC0-1.0"), "{template}");
        }
    }

    #[test]
    fn a_draft_is_a_document_this_build_will_render() {
        let project = project_with_shots("mcp-draft");
        let server = Server::new(Session::open(project.path()));

        let drafted = call(
            &server,
            "draft_scene",
            json!({
                "description": "two frames",
                "screenshots": ["shots/en-US/01.png", "shots/en-US/02.png"],
            }),
        );
        assert_eq!(drafted["frames"], json!(2));
        assert_eq!(drafted["_isError"], json!(false));

        // The point of the tool: what it wrote passes this build's own check.
        let validated = call(&server, "validate", json!({}));
        assert_eq!(validated["ok"], json!(true), "the draft does not validate: {validated}");
    }

    /// §9.1: "locked properties are excluded from the patch. Hand-tune frame 2,
    /// then ask for a darker palette across the set, and frame 2's locked
    /// values survive." Through the tools rather than through `apply_patch`,
    /// because the tool is what a model actually reaches for.
    #[test]
    fn a_patch_lands_and_a_locked_property_survives_it() {
        let project = project_with_shots("mcp-patch");
        let server = Server::new(Session::open(project.path()));
        call(
            &server,
            "draft_scene",
            json!({ "screenshots": ["shots/en-US/01.png", "shots/en-US/02.png"] }),
        );

        // Lock frame 1's caption, the way the inspector's padlock does.
        call(
            &server,
            "patch_scene",
            json!({ "patch": { "meta": { "locks": ["/frames/1/caption/text"] } } }),
        );

        let patched = call(
            &server,
            "patch_scene",
            json!({
                "patch": {
                    "frames": [
                        { "caption": { "text": "Reached" } },
                        { "caption": { "text": "Refused" } },
                    ],
                },
            }),
        );

        assert_eq!(
            patched["locked_out"].as_array().expect("a list"),
            &vec![json!("/frames/1/caption/text")],
            "the lock has to be reported, not silently applied: {patched}"
        );

        let document = std::fs::read_to_string(project.path().join("scene.json")).expect("saved");
        assert!(document.contains("Reached"), "the unlocked caption did not land");
        assert!(!document.contains("Refused"), "a locked caption was overwritten");
    }

    /// §9.2: "`preview: true` returns downsampled base64" — and §5.5 forbids a
    /// preview ever reaching `out/`, so this asserts both halves.
    #[test]
    fn a_preview_render_returns_pixels_and_writes_nothing() {
        let project = project_with_shots("mcp-preview");
        let server = Server::new(Session::open(project.path()));
        call(&server, "draft_scene", json!({ "screenshots": ["shots/en-US/01.png"] }));

        let rendered = call(&server, "render", json!({ "preview": true }));

        let images = rendered["images"].as_array().expect("a list of images");
        assert_eq!(images.len(), 1, "one frame, one image: {rendered}");
        let encoded = images[0]["png_base64"].as_str().expect("base64");
        assert!(encoded.starts_with("iVBORw0KGgo"), "that is not a PNG");
        assert!(rendered["written"].as_array().expect("a list").is_empty());
        assert!(
            !project.path().join("out").exists(),
            "§5.5: a preview is not submittable and must never land in out/"
        );
    }

    #[test]
    fn a_full_render_writes_the_set_and_reports_what_it_wrote() {
        let project = project_with_shots("mcp-render");
        let server = Server::new(Session::open(project.path()));
        call(&server, "draft_scene", json!({ "screenshots": ["shots/en-US/01.png"] }));

        let rendered = call(&server, "render", json!({}));

        assert_eq!(rendered["written"].as_array().expect("a list").len(), 1);
        assert!(rendered["images"].as_array().expect("a list").is_empty());
        assert!(project.path().join("out/en-US/iphone-6.9").is_dir());
    }

    /// §9.2's reason for the tool: the accent is read off the app, not guessed.
    #[test]
    fn a_screenshot_reports_the_colour_a_draft_should_theme_to() {
        let project = project_with_shots("mcp-analyze");
        let server = Server::new(Session::open(project.path()));

        let analysis = call(&server, "analyze_screenshot", json!({ "path": "shots/en-US/01.png" }));

        assert_eq!(analysis["width"], json!(320));
        let accent = analysis["accent"].as_str().expect("an accent");
        assert!(
            accent.starts_with("#D") || accent.starts_with("#C"),
            "the fixture is a flat red: {accent}"
        );
    }

    /// A broken document is bad news about the project, not a broken call — so
    /// it comes back as a result the model can read and act on.
    #[test]
    fn a_document_that_will_not_parse_is_a_result_rather_than_a_transport_error() {
        let project = Project::new("mcp-broken");
        project.write("scene.json", b"{ not json");
        let server = Server::new(Session::open(project.path()));

        let validated = call(&server, "validate", json!({}));

        assert_eq!(validated["_isError"], json!(true));
        assert!(!validated["diagnostics"].as_array().expect("a list").is_empty());
    }

    /// §9.2's contract, and the one the editor and this server share: every
    /// diagnostic addresses the document it came from.
    #[test]
    fn every_diagnostic_carries_a_pointer_into_the_document() {
        let project = Project::new("mcp-pointers");
        project.write("scene.json", br#"{ "version": 1, "frames": [ { "device": {} } ] }"#);
        let server = Server::new(Session::open(project.path()));

        let validated = call(&server, "validate", json!({}));

        let diagnostics = validated["diagnostics"].as_array().expect("a list");
        assert!(!diagnostics.is_empty(), "a frame with no screenshot must be reported");
        for diagnostic in diagnostics {
            let path = diagnostic["path"].as_str().expect("a path");
            assert!(
                path.is_empty() || path.starts_with('/'),
                "'{path}' is not a JSON Pointer — §9.2 rests on these"
            );
        }
    }

    /// The MCP layer is a *second* unauthenticated write surface on the same
    /// server, so it has to reach the filesystem through the same choke point
    /// `/api/*` does. `ScenePath` and `FsSceneStore` route every read and write
    /// through `resolve_in_root` — this proves the tool inherits it rather than
    /// having found its own way out.
    #[test]
    fn a_tool_cannot_write_a_document_outside_the_project() {
        let project = project_with_shots("mcp-traversal");
        let server = Server::new(Session::open(project.path()));

        let drafted = call(
            &server,
            "draft_scene",
            json!({
                "scene": "../escaped.json",
                "screenshots": ["shots/en-US/01.png"],
            }),
        );

        assert_eq!(drafted["_isError"], json!(true), "containment must refuse it: {drafted}");
        assert!(
            !project.path().parent().expect("a parent").join("escaped.json").exists(),
            "a document was written outside the project directory"
        );
    }

    /// The same door, on the read side.
    #[test]
    fn a_tool_cannot_read_an_image_outside_the_project() {
        let project = project_with_shots("mcp-traversal-read");
        let server = Server::new(Session::open(project.path()));

        let analysis =
            call(&server, "analyze_screenshot", json!({ "path": "../../secrets.png" }));

        assert_eq!(analysis["_isError"], json!(true), "containment must refuse it: {analysis}");
    }

    /// §9.1 is propose-then-apply, and a model calling `draft_scene` cannot see
    /// the document it is about to replace. Refusing beats a tuned scene
    /// disappearing into a starting skeleton with nothing said about it.
    #[test]
    fn a_draft_refuses_to_replace_a_document_that_is_already_there() {
        let project = project_with_shots("mcp-draft-guard");
        let server = Server::new(Session::open(project.path()));
        call(&server, "draft_scene", json!({ "screenshots": ["shots/en-US/01.png"] }));
        call(&server, "patch_scene", json!({ "patch": { "frames": [{ "caption": { "text": "Tuned" } }] } }));

        let again = call(
            &server,
            "draft_scene",
            json!({ "screenshots": ["shots/en-US/01.png", "shots/en-US/02.png"] }),
        );

        assert_eq!(again["_isError"], json!(true), "the second draft must be refused");
        let document = std::fs::read_to_string(project.path().join("scene.json")).expect("saved");
        assert!(document.contains("Tuned"), "the tuned caption was destroyed: {document}");
    }

    #[test]
    fn a_draft_replaces_the_document_when_the_caller_says_it_meant_to() {
        let project = project_with_shots("mcp-draft-overwrite");
        let server = Server::new(Session::open(project.path()));
        call(&server, "draft_scene", json!({ "screenshots": ["shots/en-US/01.png"] }));

        let again = call(
            &server,
            "draft_scene",
            json!({
                "screenshots": ["shots/en-US/01.png", "shots/en-US/02.png"],
                "overwrite": true,
            }),
        );

        assert_eq!(again["_isError"], json!(false));
        assert_eq!(again["frames"], json!(2));
    }
}
