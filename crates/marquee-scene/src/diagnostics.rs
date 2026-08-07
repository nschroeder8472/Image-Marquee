//! The pipeline's error model.
//!
//! Not `Result<T, Vec<Error>>`. Constraint #13 requires degrade-don't-refuse: a
//! partially broken document must still produce output alongside its
//! complaints, and warnings must not leak away at an early return. One ordered
//! `Vec<Diagnostic>` carrying severity, a JSON Pointer and a fix hint is what
//! the CLI turns into an exit code and the MCP layer turns into paths.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::values::{JsonPointer, SizePx};

/// The output of a pipeline stage together with everything it noticed.
///
/// `output` is `None` only when the stage could not produce anything at all.
/// An `output` alongside `Error` diagnostics is normal and intended — it is
/// what lets a broken draft still preview.
#[derive(Clone, Debug)]
pub struct Outcome<T> {
    pub output: Option<T>,
    pub diagnostics: Vec<Diagnostic>,
}

impl<T> Outcome<T> {
    /// A clean result.
    pub fn ok(output: T) -> Self {
        Self { output: Some(output), diagnostics: Vec::new() }
    }

    /// A result that carries complaints. Used for both warnings and the
    /// degraded-but-usable case.
    pub fn with(output: T, diagnostics: Vec<Diagnostic>) -> Self {
        Self { output: Some(output), diagnostics }
    }

    /// Nothing could be produced.
    pub fn failed(diagnostics: Vec<Diagnostic>) -> Self {
        Self { output: None, diagnostics }
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == Severity::Error)
    }

    /// Fills in the document path on diagnostics that were raised without one.
    ///
    /// Ports see bytes, not documents: an `AssetSource` knows a file is missing
    /// but not that it was named at `/frames/2/device/source`. The caller that
    /// does know stamps them, so §9.2's promise that every diagnostic carries a
    /// usable JSON Pointer survives a boundary the port cannot see across.
    /// Diagnostics that already name a path keep it.
    pub fn attributed_to(mut self, path: &JsonPointer) -> Self {
        for diagnostic in &mut self.diagnostics {
            if diagnostic.path.as_str().is_empty() {
                diagnostic.path = path.clone();
            }
        }
        self
    }

    /// Collapses to a `Result` for callers that must succeed or stop — chiefly
    /// the CLI, deciding an exit code. Any error demotes the whole outcome even
    /// when an output exists, because the caller asked for all-or-nothing.
    pub fn into_result(self) -> Result<T, Vec<Diagnostic>> {
        match self.output {
            Some(output) if !self.has_errors() => Ok(output),
            _ => Err(self.diagnostics),
        }
    }

}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Diagnostic {
    pub severity: Severity,
    /// Where in the document, e.g. `/frames/3/caption`. The MCP contract (§9.2)
    /// is built on these being accurate.
    pub path: JsonPointer,
    pub code: DiagnosticCode,
    pub message: String,
    /// A command or edit that would fix it, e.g. `marquee fonts add noto-sans-jp`.
    pub fix_hint: Option<String>,
}

impl Diagnostic {
    pub fn error(path: JsonPointer, code: DiagnosticCode, message: impl Into<String>) -> Self {
        Self { severity: Severity::Error, path, code, message: message.into(), fix_hint: None }
    }

    pub fn warning(path: JsonPointer, code: DiagnosticCode, message: impl Into<String>) -> Self {
        Self { severity: Severity::Warning, path, code, message: message.into(), fix_hint: None }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.fix_hint = Some(hint.into());
        self
    }
}

/// `Deserialize` as well as `Serialize`, unlike the rest of the diagnostic
/// types: a severity travels *back* across the WASM boundary on a contact-sheet
/// row, because the browser exports one frame per call and the host holds the
/// rows until the run ends. Nothing else here round-trips.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "code", rename_all = "kebab-case")]
pub enum DiagnosticCode {
    /// A key the schema does not define. Always a warning — models hallucinate
    /// plausible properties and the draft must still render (constraint #13).
    UnknownKey,
    /// The bytes are not JSON at all. No path is available, so this is always
    /// reported at the document root.
    MalformedJson,
    /// The document is JSON but a value does not fit the schema — a string
    /// where a number belongs, a missing required field. Distinct from
    /// `UnknownKey`, which degrades; this one stops the parse.
    InvalidValue,
    UnsupportedVersion,
    UnknownDevice,
    UnresolvedToken,
    MissingAsset,
    MissingStringKey,
    GlyphCoverage { codepoints: Vec<char> },
    DimensionMismatch { expected: SizePx, got: SizePx },
    /// A device declares no accepted store size, so nothing rendered for it can
    /// be checked against §5.5.
    MissingStoreSize,
    /// Two fields were set that mean the same thing, and one of them wins.
    /// Named rather than silent, because the loser is authored content.
    ConflictingFields { ignored: String, in_favour_of: String },
    /// The document asked for something this build does not draw yet — the §5.3
    /// 3D pose, which §12 places in Phase 4. Reported rather than ignored: the
    /// output differs from the document, and silence about that is how a
    /// screenshot ships looking wrong.
    UnsupportedFeature { feature: String },
    /// A number outside the range the schema declares for its slot (§8.3).
    ///
    /// A warning, not an error: the value still renders, and constraint #13
    /// says a draft degrades rather than refuses. What it must not do is render
    /// while the inspector shows a slider that could never have produced it.
    ValueOutOfRange { min: f64, max: f64 },
    FrameCountExceeded { count: usize },
    CaptionOverflow { lines_needed: u8, max_lines: u8, min_size_px: f32 },
    PatchRejectedByLock,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_root() -> JsonPointer {
        JsonPointer::new(JsonPointer::ROOT).unwrap()
    }

    fn an_error() -> Diagnostic {
        Diagnostic::error(at_root(), DiagnosticCode::UnknownDevice, "no such device")
    }

    fn a_warning() -> Diagnostic {
        Diagnostic::warning(at_root(), DiagnosticCode::UnknownKey, "unknown key")
    }

    #[test]
    fn an_outcome_carrying_only_warnings_has_no_errors() {
        let outcome = Outcome::with(7, vec![a_warning()]);

        assert!(!outcome.has_errors());
    }

    #[test]
    fn an_outcome_carrying_an_error_reports_it() {
        let outcome = Outcome::with(7, vec![a_warning(), an_error()]);

        assert!(outcome.has_errors());
    }

    #[test]
    fn warnings_survive_the_collapse_to_a_successful_result() {
        let outcome = Outcome::with(7, vec![a_warning()]);

        let result = outcome.into_result();

        assert_eq!(result, Ok(7));
    }

    #[test]
    fn an_output_alongside_an_error_still_collapses_to_a_failure() {
        let outcome = Outcome::with(7, vec![an_error()]);

        let result = outcome.into_result();

        assert!(result.is_err(), "an all-or-nothing caller must not receive degraded output");
    }

    #[test]
    fn attribution_gives_a_pathless_diagnostic_the_callers_path() {
        let outcome = Outcome::with(7, vec![an_error()]);

        let attributed = outcome.attributed_to(&JsonPointer::new("/frames/2/device/source").unwrap());

        assert_eq!(attributed.diagnostics[0].path.as_str(), "/frames/2/device/source");
    }

    #[test]
    fn attribution_leaves_a_diagnostic_that_already_names_a_path() {
        let precise = Diagnostic::error(
            JsonPointer::new("/theme/palette/accent").unwrap(),
            DiagnosticCode::UnresolvedToken,
            "no such token",
        );
        let outcome = Outcome::with(7, vec![precise]);

        let attributed = outcome.attributed_to(&JsonPointer::new("/frames/0").unwrap());

        assert_eq!(attributed.diagnostics[0].path.as_str(), "/theme/palette/accent");
    }

    #[test]
    fn a_failed_outcome_has_no_output() {
        let outcome: Outcome<u8> = Outcome::failed(vec![an_error()]);

        assert!(outcome.output.is_none());
    }
}
