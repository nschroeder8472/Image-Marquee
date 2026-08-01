//! `marquee render` — Flow A, the spine (§5.1).

use marquee_render::ports::{OutputSink, OutputTarget};
use marquee_render::{FontSet, encode, raster};
use marquee_scene::{
    ComplianceProfile, Diagnostic, DiagnosticCode, JsonPointer, LocaleId, ScenePath, SizePx,
};

use crate::cli::RenderArgs;
use crate::fs::FsOutputSink;
use crate::pipeline::{Laid, Session, attributed};
use crate::report::{self, Exit};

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
        diagnostics.extend(attributed(laid.diagnostics, locale, device));
        if let Some(laid) = laid.output {
            sheets.push((locale, device, laid));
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

    for (locale, device, laid) in &sheets {
        let produced = export(session, &sink, laid, &fonts, locale, device, args, scale);
        diagnostics.extend(attributed(produced.diagnostics, locale, device));
        written += produced.output.unwrap_or(0);
    }

    report::print(&diagnostics);
    eprintln!("{}", report::summarize(written, &diagnostics));
    Exit::of(&diagnostics)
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
) -> marquee_scene::Outcome<usize> {
    let mut diagnostics = Vec::new();
    let mut written = 0;
    let frame = laid.sheet.draw_list.sheet.frame;
    let profile = ComplianceProfile::for_size(expected(frame, scale));

    for index in 0..laid.sheet.draw_list.sheet.count {
        if args.frames.as_ref().is_some_and(|wanted| !wanted.wants(index)) {
            continue;
        }

        let view = laid.sheet.draw_list.frame_view(index);
        let rendered = raster::render(&view, scale, fonts, &session.assets);
        diagnostics.extend(rendered.diagnostics);
        let Some(pixmap) = rendered.output else {
            continue;
        };

        let encoded = encode::png(&pixmap, &profile);
        diagnostics.extend(encoded.diagnostics);
        let Some(bytes) = encoded.output else {
            continue;
        };

        let target = OutputTarget {
            locale: locale.clone(),
            device: device.clone(),
            index,
            slug: slug_of(laid, index),
        };
        let saved = sink.write(&target, &bytes);
        diagnostics.extend(saved.diagnostics);
        if saved.output.is_some() {
            written += 1;
        }
    }

    marquee_scene::Outcome::with(written, diagnostics)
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
