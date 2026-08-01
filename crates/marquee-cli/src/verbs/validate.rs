//! `marquee validate` — Flow D: the pipeline minus raster and encode.
//!
//! Runs every locale × device combination through layout and stops there.
//! Coverage misses and `autoFit` overflows are only knowable after layout, and
//! layout costs no pixels, so the check is exact rather than approximate — and
//! it is the production path, so it cannot drift from what ships.

use marquee_scene::{Diagnostic, DiagnosticCode, JsonPointer, ScenePath, Severity};

use crate::cli::ValidateArgs;
use crate::pipeline::{Session, attributed};
use crate::report::{self, Exit};

pub fn run(session: &Session, args: &ValidateArgs) -> Exit {
    let Ok(path) = ScenePath::new(&args.scene) else {
        report::print(&[bad_path(&args.scene)]);
        return Exit::Failed;
    };

    let document = session.document(&path);
    let mut diagnostics = document.diagnostics;
    let Some(scene) = document.output else {
        report::print(&diagnostics);
        return Exit::Rejected;
    };

    let planned = session.plan(&scene, &[], &[]);
    diagnostics.extend(planned.diagnostics);

    if let Some(plan) = planned.output {
        let provisioned = session.provision(&scene);
        diagnostics.extend(provisioned.diagnostics);
        let fonts = provisioned.output.unwrap_or_default();

        for (locale, device) in plan.combinations() {
            let laid = session.lay_out(&scene, &fonts, locale, device);
            diagnostics.extend(attributed(laid.diagnostics, locale, device));
        }
    }

    report::print(&diagnostics);
    let verdict = Exit::of(&diagnostics);
    eprintln!("{}", verdict_line(verdict, &diagnostics));
    verdict
}

/// `validate` writes nothing, so its closing line counts findings rather than
/// files — `report::summarize` is the render verb's shape and would read as
/// "0 images written" on a run that was never going to write any.
fn verdict_line(verdict: Exit, diagnostics: &[Diagnostic]) -> String {
    let errors = diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = diagnostics.len() - errors;

    match verdict {
        Exit::Clean if diagnostics.is_empty() => "ok — nothing to report".to_owned(),
        Exit::Clean => format!("ok — {warnings} warning(s), none fatal"),
        _ => format!("rejected — {errors} error(s), {warnings} warning(s)"),
    }
}

fn bad_path(raw: &str) -> Diagnostic {
    Diagnostic::error(
        JsonPointer::new(JsonPointer::ROOT).expect("valid"),
        DiagnosticCode::InvalidValue,
        format!("'{raw}' is not a usable scene path"),
    )
    .with_hint("pass a path relative to the project directory, e.g. scene.json")
}
