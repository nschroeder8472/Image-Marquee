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

/// Pins a **gap between §11 and the code**, so it is visible rather than
/// discovered again later.
///
/// §11 says "screenshots resolve per-locale from `shots/{locale}/`", but an
/// `AssetRef` is a literal path and nothing substitutes the locale into it —
/// resolution localizes captions and nothing else. So a second locale re-uses
/// whatever paths the document literally names, and this test asserts that,
/// not the spec's sentence. Closing the gap is a domain-layer change and is
/// recorded as an open question.
#[test]
fn a_second_locale_reuses_the_asset_paths_the_document_literally_names() {
    let project = spec_project("e2e-locale");
    let session = Session::open(project.path());
    let args = RenderArgs { locales: vec!["de-DE".to_owned()], ..render_args("scene.json") };

    let exit = verbs::render::run(&session, &args);

    assert_eq!(exit, Exit::Clean);
    assert!(
        project.path().join("out/de-DE/iphone-6.9").is_dir(),
        "the export directory is per-locale even though the screenshots are not"
    );
}

#[test]
fn the_device_catalog_reads_out_without_a_project() {
    let project = Project::new("e2e-devices");
    let session = Session::open(project.path());

    assert_eq!(verbs::scaffold::devices(&session.catalog), Exit::Clean);
}
