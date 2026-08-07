//! `marquee render` — Flow A, the spine (§5.1).

use marquee_render::ports::{OutputSink, OutputTarget};
use marquee_render::{FontSet, contact, encode, raster};
use marquee_scene::{
    ComplianceProfile, Diagnostic, DiagnosticCode, JsonPointer, LocaleId, ScenePath, Severity,
    SizePx,
};

use crate::cli::RenderArgs;
use crate::fs::FsOutputSink;
use crate::paths::resolve_in_root;
use crate::pipeline::{Laid, Session, attributed};
use crate::report::{self, Exit};
use crate::fs;

/// §3.2's preview scale.
const PREVIEW_SCALE: f32 = 0.25;

pub fn run(session: &Session, args: &RenderArgs) -> Exit {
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

    let planned = session.plan(&scene, &args.devices, &args.locales);
    diagnostics.extend(planned.diagnostics);
    let Some(plan) = planned.output else {
        report::print(&diagnostics);
        return Exit::Rejected;
    };

    // Once for the whole run: the faces a document asks for do not vary by
    // locale or device.
    let provisioned = session.provision(&scene);
    diagnostics.extend(provisioned.diagnostics);
    let fonts = provisioned.output.unwrap_or_default();

    // Everything is laid out before anything is written.
    //
    // The blueprint leaves fatality to the driver, and this driver's output
    // goes to `fastlane deliver`: a set where one frame drew a placeholder
    // because its screenshot was missing is a set that gets uploaded looking
    // broken. Layout is where that becomes knowable and costs no pixels, so the
    // whole matrix is checked first and the run either writes all of it or none
    // of it. Holding the sheets costs an op list per combination; re-laying
    // them out after the check would report every diagnostic twice.
    let mut sheets = Vec::new();
    for (locale, device) in plan.combinations() {
        let laid = session.lay_out(&scene, &fonts, locale, device);
        // Kept per sheet as well as reported: the contact sheet marks a frame
        // by the worst thing said about it, and a diagnostic pooled with every
        // other combination's can no longer say which frame it was about.
        let notes = attributed(laid.diagnostics, locale, device);
        diagnostics.extend(notes.clone());
        if let Some(laid) = laid.output {
            sheets.push((locale, device, laid, notes));
        }
    }

    if Exit::of(&diagnostics) == Exit::Rejected {
        report::print(&diagnostics);
        eprintln!("{}", report::summarize(0, &diagnostics));
        return Exit::Rejected;
    }

    let sink = FsOutputSink::new(&session.root, scene.output.naming);
    let scale = if args.preview { PREVIEW_SCALE } else { 1.0 };
    let mut written = 0;
    let mut entries = Vec::new();

    for (locale, device, laid, notes) in &sheets {
        let produced = export(session, &sink, laid, &fonts, locale, device, args, scale, notes);
        diagnostics.extend(attributed(produced.diagnostics, locale, device));
        if let Some(exported) = produced.output {
            written += exported.written;
            entries.extend(exported.entries);
        }
    }

    if !args.no_contact_sheet && !entries.is_empty() {
        diagnostics.extend(write_contact_sheet(&session.root, &entries));
    }

    report::print(&diagnostics);
    eprintln!("{}", report::summarize(written, &diagnostics));
    Exit::of(&diagnostics)
}

/// What one sheet's export produced: files on disk, and rows for the review
/// page.
struct Exported {
    written: usize,
    entries: Vec<contact::Entry>,
}

/// Slices, rasterizes, encodes and writes every wanted frame of one sheet.
#[allow(clippy::too_many_arguments)]
fn export(
    session: &Session,
    sink: &FsOutputSink,
    laid: &Laid,
    fonts: &FontSet,
    locale: &LocaleId,
    device: &marquee_scene::DeviceId,
    args: &RenderArgs,
    scale: f32,
    notes: &[Diagnostic],
) -> marquee_scene::Outcome<Exported> {
    let mut diagnostics = Vec::new();
    let mut exported = Exported { written: 0, entries: Vec::new() };
    let frame = laid.sheet.draw_list.sheet.frame;
    let profile = ComplianceProfile::for_size(expected(frame, scale));

    for index in 0..laid.sheet.draw_list.sheet.count {
        if args.frames.as_ref().is_some_and(|wanted| !wanted.wants(index)) {
            continue;
        }

        let view = laid.sheet.draw_list.frame_view(index);
        let rendered = raster::render(&view, scale, fonts, &session.assets);
        let mut said = rendered.diagnostics;
        let Some(pixmap) = rendered.output else {
            diagnostics.extend(said);
            continue;
        };

        let encoded = encode::png(&pixmap, &profile);
        said.extend(encoded.diagnostics);
        let Some(bytes) = encoded.output else {
            diagnostics.extend(said);
            continue;
        };

        let target = OutputTarget {
            locale: locale.clone(),
            device: device.clone(),
            index,
            slug: slug_of(laid, index),
        };
        let saved = sink.write(&target, &bytes);
        said.extend(saved.diagnostics);
        if saved.output.is_some() {
            exported.written += 1;
        }

        // From the pixmap already in hand. Laying the frame out again at a
        // smaller scale would be the same picture for the price of the whole
        // pipeline.
        if !args.no_contact_sheet && let Some(thumbnail) = contact::thumbnail(&pixmap, &profile) {
            exported.entries.push(contact::Entry {
                locale: locale.clone(),
                device: device.clone(),
                index,
                caption: Some(laid.captions.get(index).cloned().unwrap_or_default())
                    .filter(|caption| !caption.is_empty()),
                declared: frame,
                actual: SizePx { w: pixmap.width(), h: pixmap.height() },
                severity: worst(notes, &said, index),
                thumbnail,
            });
        }

        diagnostics.extend(said);
    }

    marquee_scene::Outcome::with(exported, diagnostics)
}

/// The worst thing said about one frame, from the sheet's layout diagnostics
/// and this frame's own raster and encode ones.
///
/// Layout diagnostics are filtered by pointer, which is what §9.2's promise
/// that every pointer navigates the document buys here: `/frames/2/...` is
/// frame 2's and nothing else's. The frame's own diagnostics carry no path —
/// a `FrameDrawList` holds none — so they all count.
fn worst(notes: &[Diagnostic], said: &[Diagnostic], index: usize) -> Option<Severity> {
    let prefix = format!("/frames/{index}");
    let about_this_frame = notes.iter().filter(|note| {
        note.path.as_str() == prefix
            || note.path.as_str().starts_with(&format!("{prefix}/"))
    });

    about_this_frame
        .chain(said)
        .map(|diagnostic| diagnostic.severity)
        .min_by_key(|severity| match severity {
            Severity::Error => 0,
            Severity::Warning => 1,
        })
}

/// Writes the review page beside the locale directories.
///
/// At the output root rather than inside a locale or device directory: it is
/// about the whole run, and `fastlane deliver` reads the per-locale trees.
fn write_contact_sheet(root: &std::path::Path, entries: &[contact::Entry]) -> Vec<Diagnostic> {
    let relative = format!("{}/{}", fs::output::OUT_DIR, fs::output::CONTACT_SHEET);
    let path = match resolve_in_root(root, &relative) {
        Ok(path) => path,
        Err(error) => return vec![sheet_failed(&error.to_string())],
    };

    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return vec![sheet_failed(&error.to_string())];
    }
    match std::fs::write(&path, contact::page(entries)) {
        Ok(()) => Vec::new(),
        Err(error) => vec![sheet_failed(&error.to_string())],
    }
}

fn sheet_failed(why: &str) -> Diagnostic {
    // A warning, not an error: the screenshots are written and submittable, and
    // failing a release pipeline over a review page nobody in CI reads would be
    // the wrong trade.
    Diagnostic::warning(
        JsonPointer::new(JsonPointer::ROOT).expect("valid"),
        DiagnosticCode::InvalidValue,
        format!("the contact sheet could not be written: {why}"),
    )
    .with_hint("the screenshots themselves were written; pass --no-contact-sheet to skip it")
}

/// The size the encoder must see. A preview is deliberately off-size, so its
/// profile expects what was actually rendered rather than what a store wants.
fn expected(frame: SizePx, scale: f32) -> SizePx {
    // Rounded rather than special-cased at 1.0: `raster::render` sizes its
    // pixmap the same way, and two places computing one number must not each
    // decide when the scale counts as neutral.
    SizePx {
        w: (frame.w as f32 * scale).round() as u32,
        h: (frame.h as f32 * scale).round() as u32,
    }
}

/// The caption a frame's file name is built from, where it has one.
fn slug_of(laid: &Laid, index: usize) -> String {
    laid.captions.get(index).cloned().unwrap_or_default()
}

fn bad_path(raw: &str) -> Diagnostic {
    Diagnostic::error(
        JsonPointer::new(JsonPointer::ROOT).expect("valid"),
        DiagnosticCode::InvalidValue,
        format!("'{raw}' is not a usable scene path"),
    )
    .with_hint("pass a path relative to the project directory, e.g. scene.json")
}
