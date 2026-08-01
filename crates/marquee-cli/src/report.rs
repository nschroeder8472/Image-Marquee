//! Diagnostics as a preflight report, and as an exit code.
//!
//! §5.5 requires `validate` to fail a release pipeline, so the exit code is a
//! contract and not a detail: CI reads it, and a warning must never fail a
//! build that would otherwise pass.

use std::process::ExitCode;

use marquee_scene::{Diagnostic, Severity};

/// What the shell sees.
///
/// `2` is left to `clap`, which uses it for a misused command line, so the
/// three meanings never collide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// Nothing wrong, or warnings only.
    Clean,
    /// The document has errors. `validate` and `render` both use this.
    Rejected,
    /// The command could not run at all — an unreadable project directory.
    Failed,
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> Self {
        match exit {
            Exit::Clean => ExitCode::SUCCESS,
            Exit::Rejected => ExitCode::from(1),
            Exit::Failed => ExitCode::from(3),
        }
    }
}

impl Exit {
    /// The verdict a set of diagnostics implies. Warnings report and pass.
    pub fn of(diagnostics: &[Diagnostic]) -> Self {
        if diagnostics.iter().any(|d| d.severity == Severity::Error) {
            Self::Rejected
        } else {
            Self::Clean
        }
    }
}

/// Prints every diagnostic, errors last so the closest thing to the prompt is
/// the thing that failed the run.
///
/// Goes to stderr because stdout belongs to the verbs' own output — `devices`
/// and `fonts list` are meant to be pipeable.
pub fn print(diagnostics: &[Diagnostic]) {
    let (errors, warnings): (Vec<_>, Vec<_>) =
        diagnostics.iter().partition(|d| d.severity == Severity::Error);

    for diagnostic in warnings.into_iter().chain(errors) {
        eprintln!("{}", one(diagnostic));
    }
}

/// One diagnostic, in the shape §6.4 sketches: what and where, then the fix.
fn one(diagnostic: &Diagnostic) -> String {
    let label = match diagnostic.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let at = match diagnostic.path.as_str() {
        "" => String::new(),
        path => format!(" {path}"),
    };

    let mut text = format!("{label}{at}: {}", diagnostic.message);
    if let Some(hint) = &diagnostic.fix_hint {
        text.push_str(&format!("\n  -> {hint}"));
    }
    text
}

/// The closing line of a run: what was produced, and what was noticed.
pub fn summarize(produced: usize, diagnostics: &[Diagnostic]) -> String {
    let errors = diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = diagnostics.len() - errors;

    format!(
        "{produced} image{} written, {errors} error{}, {warnings} warning{}",
        plural(produced),
        plural(errors),
        plural(warnings)
    )
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use marquee_scene::{DiagnosticCode, JsonPointer};

    fn at(path: &str) -> JsonPointer {
        JsonPointer::new(path).expect("a valid pointer")
    }

    fn an_error() -> Diagnostic {
        Diagnostic::error(at("/frames/0"), DiagnosticCode::UnknownDevice, "no such device")
            .with_hint("run `marquee devices`")
    }

    fn a_warning() -> Diagnostic {
        Diagnostic::warning(at("/meta"), DiagnosticCode::UnknownKey, "unknown key `autor`")
    }

    #[test]
    fn a_clean_run_exits_zero() {
        assert_eq!(Exit::of(&[]), Exit::Clean);
    }

    #[test]
    fn warnings_alone_do_not_fail_a_build() {
        assert_eq!(Exit::of(&[a_warning()]), Exit::Clean, "§5.5 fails on errors, not on notes");
    }

    #[test]
    fn any_error_rejects_the_run() {
        assert_eq!(Exit::of(&[a_warning(), an_error()]), Exit::Rejected);
    }

    #[test]
    fn a_rejection_is_a_non_zero_code_ci_can_gate_on() {
        assert_ne!(ExitCode::from(Exit::Rejected), ExitCode::SUCCESS);
    }

    #[test]
    fn a_diagnostic_names_where_it_happened_and_how_to_fix_it() {
        let text = one(&an_error());

        assert!(text.starts_with("error /frames/0: no such device"));
        assert!(text.contains("-> run `marquee devices`"));
    }

    #[test]
    fn a_diagnostic_with_no_document_path_still_reads() {
        let pathless =
            Diagnostic::error(at(""), DiagnosticCode::MissingAsset, "shots/01.png is missing");

        assert_eq!(one(&pathless), "error: shots/01.png is missing");
    }

    #[test]
    fn the_summary_counts_each_severity_separately() {
        let summary = summarize(6, &[a_warning(), an_error(), a_warning()]);

        assert_eq!(summary, "6 images written, 1 error, 2 warnings");
    }

    #[test]
    fn the_summary_reads_correctly_for_one_of_each() {
        assert_eq!(summarize(1, &[an_error()]), "1 image written, 1 error, 0 warnings");
    }
}
