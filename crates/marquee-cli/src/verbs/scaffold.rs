//! `marquee init`, `marquee devices`, `marquee fonts` — the three verbs that
//! answer a question rather than render anything.

use std::fs;
use std::path::Path;

use marquee_render::ports::FontProvider;
use marquee_scene::{DeviceCatalog, ScenePath};

use crate::cli::FontsCommand;
use crate::fonts::{Https, Provisioned, SubsetIndex, provision};
use crate::fs::fonts::FONTS_DIR;
use crate::pipeline::Session;
use crate::report::{self, Exit};

/// The document `init` writes: one frame, one device, enough to render.
///
/// Deliberately minimal. A scaffold full of commented-out options is a second
/// place the schema is documented, and it goes stale the first time §7 grows.
const STARTER_SCENE: &str = r##"{
  "version": 1,
  "output": {
    "devices": ["iphone-6.9"],
    "naming": "fastlane"
  },
  "theme": {
    "palette": { "bg": "#0B1020", "text": "#FFFFFF" },
    "fallbacks": ["Noto Sans"]
  },
  "sheet": {
    "background": { "type": "solid", "color": "@bg" }
  },
  "frames": [
    {
      "caption": { "text": "Say something true", "color": "@text" }
    }
  ]
}
"##;

/// The directories §10 expects a project to have.
const PROJECT_DIRS: [&str; 4] = ["shots", "strings", "assets", FONTS_DIR];

pub fn init(session: &Session, directory: Option<&Path>) -> Exit {
    let root = directory.unwrap_or(&session.root);

    if let Err(error) = fs::create_dir_all(root) {
        eprintln!("error: {} could not be created: {error}", root.display());
        return Exit::Failed;
    }

    for name in PROJECT_DIRS {
        if let Err(error) = fs::create_dir_all(root.join(name)) {
            eprintln!("error: {name}/ could not be created: {error}");
            return Exit::Failed;
        }
    }

    let scene = root.join(ScenePath::new("scene.json").expect("valid").as_str());
    if scene.exists() {
        eprintln!("warning: scene.json is already there — leaving it alone");
    } else if let Err(error) = fs::write(&scene, STARTER_SCENE) {
        eprintln!("error: scene.json could not be written: {error}");
        return Exit::Failed;
    }

    println!("Scaffolded {}", root.display());
    println!("  next: marquee render scene.json");
    Exit::Clean
}

/// `marquee devices` — the catalog, including what each class must measure to
/// be accepted (§5.5).
pub fn devices(catalog: &DeviceCatalog) -> Exit {
    for id in catalog.ids() {
        let Some(spec) = catalog.get(id) else {
            continue;
        };
        let sizes: Vec<String> = spec
            .store_sizes
            .iter()
            .map(|size| format!("{}x{}", size.w, size.h))
            .collect();

        // Rendered into a `String` first: the id newtype's `Display` writes
        // straight to the formatter, so a width on it is silently ignored.
        println!(
            "{:<14} {:<24} screen {}x{}  store {}",
            id.to_string(),
            spec.label,
            spec.screen.w,
            spec.screen.h,
            if sizes.is_empty() { "none".to_owned() } else { sizes.join(", ") },
        );
    }
    Exit::Clean
}

pub fn fonts(session: &Session, command: &FontsCommand) -> Exit {
    match command {
        FontsCommand::List => list(session),
        FontsCommand::Add { subset } => add(session, subset),
        FontsCommand::Coverage { scene } => coverage(session, scene),
    }
}

fn list(session: &Session) -> Exit {
    for face in session.fonts.available() {
        let style = if face.italic { "italic" } else { "upright" };
        let colour = match face.color {
            Some(kind) => format!("{kind:?}"),
            None => "outlines".to_owned(),
        };
        println!("{:<28} {:>4} {style:<8} {colour}", face.family.as_str(), face.weight);
    }
    Exit::Clean
}

/// §13.3, answered: the subset is fetched from a pinned release, verified
/// against the hash the index records, and written into the project's `fonts/`.
///
/// The face lands in the project rather than in a shared cache on purpose —
/// §6.3's point is that every machine rendering this document sees the same
/// faces, and a per-user cache is exactly the ambient state that breaks.
fn add(session: &Session, subset: &str) -> Exit {
    let index = SubsetIndex::bundled();
    let Some(wanted) = index.get(subset) else {
        eprintln!("error: '{subset}' is not a subset this build knows");
        eprintln!("  -> available:");
        for known in index.all() {
            eprintln!("     {:<18} {}", known.name, known.covers);
        }
        return Exit::Failed;
    };

    match provision(&session.root, wanted, &Https).into_result() {
        Ok(Provisioned::AlreadyPresent) => {
            println!("{} is already in {FONTS_DIR}/ and matches its recorded hash", wanted.file);
            Exit::Clean
        }
        Ok(Provisioned::Fetched { bytes }) => {
            println!("{} -> {FONTS_DIR}/{} ({bytes} bytes)", wanted.name, wanted.file);
            println!("  -> commit it with the project: §6.3's fonts travel with the document");
            Exit::Clean
        }
        Err(diagnostics) => {
            report::print(&diagnostics);
            Exit::Failed
        }
    }
}

/// §6.4's coverage check on its own, without the rest of validation.
fn coverage(session: &Session, scene: &str) -> Exit {
    let Ok(path) = ScenePath::new(scene) else {
        eprintln!("error: '{scene}' is not a usable scene path");
        return Exit::Failed;
    };

    let document = session.document(&path);
    let Some(document_scene) = document.output else {
        report::print(&document.diagnostics);
        return Exit::Rejected;
    };

    let planned = session.plan(&document_scene, &[], &[]);
    let Some(plan) = planned.output else {
        report::print(&planned.diagnostics);
        return Exit::Rejected;
    };

    let fonts = session.provision(&document_scene).output.unwrap_or_default();
    let mut misses = Vec::new();
    for (locale, device) in plan.combinations() {
        let laid = session.lay_out(&document_scene, &fonts, locale, device);
        misses.extend(laid.diagnostics.into_iter().filter(|diagnostic| {
            matches!(diagnostic.code, marquee_scene::DiagnosticCode::GlyphCoverage { .. })
        }));
    }

    if misses.is_empty() {
        println!("every character in this scene has a glyph");
        return Exit::Clean;
    }

    report::print(&misses);
    Exit::of(&misses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;

    #[test]
    fn init_scaffolds_the_directories_section_10_expects() {
        let project = Project::new("init-dirs");
        let session = Session::open(project.path());

        let exit = init(&session, None);

        assert_eq!(exit, Exit::Clean);
        for name in PROJECT_DIRS {
            assert!(project.path().join(name).is_dir(), "{name}/ is missing");
        }
    }

    #[test]
    fn init_writes_a_scene_that_parses() {
        let project = Project::new("init-scene");
        let session = Session::open(project.path());

        init(&session, None);

        let bytes = fs::read(project.path().join("scene.json")).expect("written");
        let parsed = marquee_scene::parse_scene(&bytes);
        assert!(parsed.output.is_some(), "the scaffold must be a valid document");
        assert!(!parsed.has_errors(), "unexpected: {:?}", parsed.diagnostics);
    }

    /// The scaffold is the first thing a new project renders, so it has to
    /// survive the same checks a real document does.
    #[test]
    fn the_scaffolded_scene_validates_against_the_bundled_catalog() {
        let project = Project::new("init-valid");
        let session = Session::open(project.path());
        init(&session, None);

        let outcome = session.document(&ScenePath::new("scene.json").unwrap());

        assert!(!outcome.has_errors(), "unexpected: {:?}", outcome.diagnostics);
    }

    #[test]
    fn init_does_not_overwrite_an_existing_document() {
        let project = Project::new("init-existing");
        project.write("scene.json", b"{\"version\":1,\"mine\":true}");
        let session = Session::open(project.path());

        init(&session, None);

        let kept = fs::read(project.path().join("scene.json")).expect("still there");
        assert!(String::from_utf8_lossy(&kept).contains("mine"), "authored work is not scaffolding");
    }

    /// The verb no longer refuses on principle (§13.3 is answered), so what is
    /// left to check without a socket is that an unknown name is rejected
    /// before anything is opened.
    #[test]
    fn fonts_add_rejects_a_subset_it_has_never_heard_of() {
        let project = Project::new("fonts-add-unknown");
        let session = Session::open(project.path());

        let exit = add(&session, "noto-sans-klingon");

        assert_eq!(exit, Exit::Failed);
        assert!(
            !project.path().join(FONTS_DIR).exists(),
            "a name that is not in the index must not create anything"
        );
    }

    #[test]
    fn the_subset_section_6_4_tells_people_to_add_is_in_the_index() {
        assert!(
            SubsetIndex::bundled().get("noto-sans-jp").is_some(),
            "§6.4's hint has to lead somewhere"
        );
    }

    #[test]
    fn devices_lists_the_bundled_catalog() {
        assert_eq!(devices(&DeviceCatalog::bundled()), Exit::Clean);
    }
}
