//! §9.2's tool table, over the stages `render` and `validate` already use.
//!
//! Every tool here is a thin call onto `pipeline::Session`, **never onto
//! `verbs::*`** — the verbs end in `report::print`, and this process's stdout
//! is a JSON-RPC stream. That constraint is what makes the pipeline's
//! `Outcome<T>` stages the reusable half of the driver: they answer with
//! structured diagnostics, which is what §9.2's "errors with JSON Pointer
//! paths" wants anyway.
//!
//! Nothing in this module knows which transport called it.

use marquee_render::analyze;
use marquee_render::ports::{FontProvider, OutputSink, OutputTarget};
use marquee_render::{FontSet, encode, raster};
use marquee_scene::{
    AssetRef, ComplianceProfile, DeviceId, Diagnostic, JsonPointer, LocaleId, MergePatch,
    NamingScheme, RawScene, Scene, ScenePath, SceneStore, Severity, SizePx,
    apply_patch, parse_scene,
};
use serde_json::{Value, json};

use crate::fs::FsOutputSink;
use crate::mcp::protocol::{Failure, tool_result};
use crate::pipeline::{Laid, Session, attributed};

/// §3.2's preview scale, the same constant `render --preview` uses.
const PREVIEW_SCALE: f32 = 0.25;

/// One tool as `tools/list` describes it.
struct Tool {
    name: &'static str,
    description: &'static str,
    /// The JSON Schema a client validates arguments against before calling.
    schema: fn() -> Value,
}

/// §9.2's table, in its own order.
///
/// A list rather than a match arm per tool so that `tools/list` and `call`
/// cannot disagree about what exists — advertising a tool that dispatch does
/// not answer for is the shape of defect this workspace has already paid for
/// once, in `/api/fonts`.
const TOOLS: &[Tool] = &[
    Tool {
        name: "get_schema",
        description: "The scene JSON Schema, plus a compact cheat-sheet of every enum value.",
        schema: no_arguments,
    },
    Tool {
        name: "list_devices",
        description: "Device ids, screen dimensions and the exact sizes the store accepts.",
        schema: no_arguments,
    },
    Tool {
        name: "list_templates",
        description: "Named starting points a scene can be drafted from.",
        schema: no_arguments,
    },
    Tool {
        name: "list_fonts",
        description: "Families and weights this project can render with, and which draw colour.",
        schema: no_arguments,
    },
    Tool {
        name: "analyze_screenshot",
        description: "A screenshot's dimensions, dominant colours, light/dark and UI accent — \
                      so a draft can theme to the app instead of guessing.",
        schema: asset_argument,
    },
    Tool {
        name: "draft_scene",
        description: "A valid starting scene wired to the given screenshots, one frame each. \
                      Patch it with patch_scene to make it yours.",
        schema: draft_arguments,
    },
    Tool {
        name: "patch_scene",
        description: "RFC 7386 merge-patch an existing scene, honouring meta.locks. \
                      Accepts {\"frame\": n, \"patch\": {…}} for a single frame.",
        schema: patch_arguments,
    },
    Tool {
        name: "render",
        description: "Render to out/. With preview: true, renders nothing to disk and returns \
                      quarter-scale PNGs as base64 instead.",
        schema: render_arguments,
    },
    Tool {
        name: "validate",
        description: "Schema, compliance and font coverage. Diagnostics carry JSON Pointer paths.",
        schema: scene_argument,
    },
    Tool {
        name: "export",
        description: "Full-resolution render across every locale and device the document declares.",
        schema: scene_argument,
    },
];

fn no_arguments() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

fn scene_argument() -> Value {
    json!({
        "type": "object",
        "properties": {
            "scene": { "type": "string", "description": "Document path, default scene.json" },
        },
        "additionalProperties": false,
    })
}

fn asset_argument() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "Project-relative image path" },
        },
        "required": ["path"],
        "additionalProperties": false,
    })
}

fn draft_arguments() -> Value {
    json!({
        "type": "object",
        "properties": {
            "description": { "type": "string" },
            "screenshots": { "type": "array", "items": { "type": "string" } },
            "scene": { "type": "string", "description": "Where to write it, default scene.json" },
            "overwrite": {
                "type": "boolean",
                "description": "Replace an existing document. Refused without it.",
            },
        },
        "required": ["screenshots"],
        "additionalProperties": false,
    })
}

fn patch_arguments() -> Value {
    json!({
        "type": "object",
        "properties": {
            "scene": { "type": "string" },
            "patch": { "type": "object" },
            "frame": { "type": "integer", "minimum": 0 },
        },
        "required": ["patch"],
        "additionalProperties": false,
    })
}

fn render_arguments() -> Value {
    json!({
        "type": "object",
        "properties": {
            "scene": { "type": "string" },
            "preview": { "type": "boolean" },
            "devices": { "type": "array", "items": { "type": "string" } },
            "locales": { "type": "array", "items": { "type": "string" } },
        },
        "additionalProperties": false,
    })
}

/// The `tools/list` payload.
pub fn catalog() -> Value {
    let tools: Vec<Value> = TOOLS
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": (tool.schema)(),
            })
        })
        .collect();
    json!({ "tools": tools })
}

/// Runs one tool against a project.
///
/// A `Failure` means the *call* was wrong — no such tool, arguments that are
/// not the shape the schema declares. A document that will not validate comes
/// back as `Ok` with `isError: true`, because the caller asked correctly and
/// the answer is bad news about the project.
pub fn call(session: &Session, name: &str, arguments: &Value) -> Result<Value, Failure> {
    if !TOOLS.iter().any(|tool| tool.name == name) {
        return Err(Failure::invalid_params(format!("no tool named '{name}'")));
    }

    match name {
        "get_schema" => Ok(tool_result(&schema(), false)),
        "list_devices" => Ok(tool_result(&devices(session), false)),
        "list_templates" => Ok(tool_result(&templates(), false)),
        "list_fonts" => Ok(tool_result(&fonts(session), false)),
        "analyze_screenshot" => analyze_screenshot(session, arguments),
        "draft_scene" => draft_scene(session, arguments),
        "patch_scene" => patch_scene(session, arguments),
        "render" => render(session, arguments, false),
        "export" => render(session, arguments, true),
        "validate" => validate(session, arguments),
        // Unreachable by the guard above, and deliberately not `unreachable!`:
        // this process is a server, and a tool added to `TOOLS` without an arm
        // here must answer rather than abort the transport.
        other => Err(Failure::internal(format!("'{other}' is listed but not implemented"))),
    }
}

// ------------------------------------------------------------------ tools ---

/// §9.2 asks for the schema *and* a cheat-sheet: a model that has to infer the
/// legal poses from a 4,000-line schema will guess, and a guessed enum value is
/// a document that fails validation for a reason the model cannot see.
fn schema() -> Value {
    json!({
        "schema": serde_json::to_value(Scene::json_schema()).unwrap_or(Value::Null),
        "cheat_sheet": cheat_sheet(),
    })
}

fn devices(session: &Session) -> Value {
    let devices: Vec<Value> = session
        .catalog
        .ids()
        .filter_map(|id| session.catalog.get(id))
        .map(|spec| {
            json!({
                "id": spec.id.as_str(),
                "label": spec.label,
                "screen": { "w": spec.screen.w, "h": spec.screen.h },
                "accepts": spec.store_sizes.iter().map(|size| json!({ "w": size.w, "h": size.h }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "devices": devices })
}

/// One starting point, honestly counted.
///
/// §12 puts the template gallery in Phase 7. Reporting the one that exists
/// beats a stub that 404s — a model told the server is broken stops using it.
fn templates() -> Value {
    json!({
        "templates": [{
            "name": "starter",
            "description": "The three-frame scaffold `marquee init` writes: \
                            caption-top, caption-bottom, hero-crop.",
            "frames": 3,
        }],
        "note": "The template gallery is Phase 7. This build ships one starting point.",
    })
}

fn fonts(session: &Session) -> Value {
    let faces: Vec<Value> = session
        .fonts
        .available()
        .into_iter()
        .map(|info| {
            json!({
                "family": info.family.as_str(),
                "weight": info.weight,
                "italic": info.italic,
                "colour": info.color.map(|kind| format!("{kind:?}")),
            })
        })
        .collect();
    json!({ "fonts": faces })
}

fn analyze_screenshot(session: &Session, arguments: &Value) -> Result<Value, Failure> {
    let path = string_at(arguments, "path")
        .ok_or_else(|| Failure::invalid_params("'path' is required"))?;
    let asset = AssetRef::new(path)
        .map_err(|_| Failure::invalid_params(format!("'{path}' is not a usable asset path")))?;

    let meta = session.assets.meta(&asset);
    let Some(meta) = meta.output else {
        return Ok(reported(json!({ "path": path }), &meta.diagnostics));
    };
    let pixels = session.assets.pixels(meta.id);
    let Some(bitmap) = pixels.output else {
        return Ok(reported(json!({ "path": path }), &pixels.diagnostics));
    };

    let analysis = analyze(&bitmap);
    Ok(tool_result(
        &json!({
            "path": path,
            "width": analysis.width,
            "height": analysis.height,
            "dark": analysis.dark,
            "luminance": analysis.luminance,
            "dominant": analysis.dominant.iter().map(hex).collect::<Vec<_>>(),
            "accent": analysis.accent.as_ref().map(hex),
        }),
        false,
    ))
}

/// A valid document wired to the caller's screenshots — the part a model cannot
/// do for itself, because only this build knows what its own schema accepts.
///
/// The *drafting* stays with the caller: under MCP the caller is the model, so
/// generating prose here would put a second model inside a tool the first one
/// is holding. See this phase's context doc.
fn draft_scene(session: &Session, arguments: &Value) -> Result<Value, Failure> {
    let screenshots = arguments
        .get("screenshots")
        .and_then(Value::as_array)
        .ok_or_else(|| Failure::invalid_params("'screenshots' must be an array of paths"))?;
    if screenshots.is_empty() {
        return Err(Failure::invalid_params("'screenshots' must name at least one image"));
    }

    let frames: Vec<Value> = screenshots
        .iter()
        .enumerate()
        .map(|(index, shot)| {
            let source = shot.as_str().unwrap_or_default();
            json!({
                // Alternating, per §9.3's own heuristic: never more than two
                // consecutive identical layouts.
                "layout": if index % 2 == 0 { "caption-top" } else { "caption-bottom" },
                "caption": { "text": format!("Frame {}", index + 1) },
                "device": { "source": source },
            })
        })
        .collect();

    let mut document = json!({
        "version": 1,
        "output": { "devices": ["iphone-6.9"] },
        "frames": frames,
    });
    if let Some(description) = string_at(arguments, "description") {
        document["meta"] = json!({ "description": description });
    }

    let path = scene_path(arguments)?;

    // A draft must never silently replace a tuned document. §9.1's whole shape
    // is propose-then-apply, and this tool is driven by a model that cannot see
    // what it is about to destroy — so an existing document is refused rather
    // than overwritten, and the caller has to say it meant it.
    if arguments.get("overwrite").and_then(Value::as_bool) != Some(true)
        && session.store.load(&path).output.is_some()
    {
        return Ok(reported(
            json!({
                "scene": path.as_str(),
                "hint": "a document is already there — patch_scene it,                          or pass overwrite: true to start over",
            }),
            &[],
        ));
    }

    let parsed = parse_scene(&serde_json::to_vec(&document).unwrap_or_default());
    let Some((scene, _)) = parsed.output else {
        // A draft this build cannot parse is this build's bug, not the
        // caller's — so it is an internal failure rather than bad arguments.
        return Ok(reported(json!({ "scene": path.as_str() }), &parsed.diagnostics));
    };

    let saved = session.store.save(&path, &RawScene::new(document.clone()));
    if saved.output.is_none() {
        return Ok(reported(json!({ "scene": path.as_str() }), &saved.diagnostics));
    }

    Ok(tool_result(
        &json!({
            "scene": path.as_str(),
            "frames": scene.frames.len(),
            "document": document,
            "next": "Patch it with patch_scene — captions, poses, palette. \
                     analyze_screenshot gives you the app's own accent colour.",
        }),
        false,
    ))
}

fn patch_scene(session: &Session, arguments: &Value) -> Result<Value, Failure> {
    let payload = arguments
        .get("patch")
        .cloned()
        .ok_or_else(|| Failure::invalid_params("'patch' is required"))?;
    let path = scene_path(arguments)?;

    let loaded = session.store.load(&path);
    let Some(bytes) = loaded.output else {
        return Ok(reported(json!({ "scene": path.as_str() }), &loaded.diagnostics));
    };
    let parsed = parse_scene(&bytes);
    let Some((scene, raw)) = parsed.output else {
        return Ok(reported(json!({ "scene": path.as_str() }), &parsed.diagnostics));
    };

    let patch = match arguments.get("frame").and_then(Value::as_u64) {
        Some(frame) => MergePatch::Frame { frame: frame as usize, patch: payload },
        None => MergePatch::Document(payload),
    };

    let applied = apply_patch(&raw, &patch, &scene.locks(), &session.catalog);
    let Some(result) = applied.output else {
        return Ok(reported(json!({ "scene": path.as_str() }), &applied.diagnostics));
    };

    let saved = session.store.save(&path, &result.raw);
    if saved.output.is_none() {
        return Ok(reported(json!({ "scene": path.as_str() }), &saved.diagnostics));
    }

    Ok(tool_result(
        &json!({
            "scene": path.as_str(),
            "frames": result.scene.frames.len(),
            // §9.1: "locked properties are excluded from the patch". Silently
            // dropping them would leave the caller believing it applied
            // something it did not.
            "locked_out": result.stripped.iter().map(JsonPointer::as_str).collect::<Vec<_>>(),
            "diagnostics": diagnostics_of(&applied.diagnostics),
        }),
        false,
    ))
}

fn validate(session: &Session, arguments: &Value) -> Result<Value, Failure> {
    let path = scene_path(arguments)?;
    let (laid, diagnostics) = lay_out_everything(session, &path, &[], &[]);
    let failed = laid.is_none() || has_errors(&diagnostics);

    Ok(tool_result(
        &json!({
            "scene": path.as_str(),
            "ok": !failed,
            "diagnostics": diagnostics_of(&diagnostics),
        }),
        failed,
    ))
}

/// `render` and `export` are one function: §9.2 describes the same pipeline at
/// two scales, and two copies would be two places for the compliance profile to
/// be chosen differently.
fn render(session: &Session, arguments: &Value, full_matrix: bool) -> Result<Value, Failure> {
    let path = scene_path(arguments)?;
    let preview = !full_matrix && arguments.get("preview").and_then(Value::as_bool) == Some(true);
    let devices = strings_at(arguments, "devices");
    let locales = strings_at(arguments, "locales");

    let (sheets, mut diagnostics) = lay_out_everything(session, &path, &devices, &locales);
    let Some(sheets) = sheets else {
        return Ok(reported(json!({ "scene": path.as_str() }), &diagnostics));
    };
    if has_errors(&diagnostics) {
        return Ok(reported(json!({ "scene": path.as_str() }), &diagnostics));
    }

    let scale = if preview { PREVIEW_SCALE } else { 1.0 };
    let sink = (!preview).then(|| FsOutputSink::new(&session.root, sheets.naming));
    let mut written = Vec::new();
    let mut images = Vec::new();

    for (locale, device, laid) in &sheets.laid {
        let frame = laid.sheet.draw_list.sheet.frame;
        let profile = ComplianceProfile::for_size(scaled(frame, scale));

        for index in 0..laid.sheet.draw_list.sheet.count {
            let view = laid.sheet.draw_list.frame_view(index);
            let rendered = raster::render(&view, scale, &sheets.fonts, &session.assets);
            diagnostics.extend(attributed(rendered.diagnostics, locale, device));
            let Some(pixmap) = rendered.output else { continue };

            let encoded = encode::png(&pixmap, &profile);
            diagnostics.extend(attributed(encoded.diagnostics, locale, device));
            let Some(bytes) = encoded.output else { continue };

            let slug = laid.captions.get(index).cloned().unwrap_or_default();
            match &sink {
                Some(sink) => {
                    let target = OutputTarget {
                        locale: locale.clone(),
                        device: device.clone(),
                        index,
                        slug,
                    };
                    let saved = sink.write(&target, &bytes);
                    diagnostics.extend(attributed(saved.diagnostics, locale, device));
                    if saved.output.is_some() {
                        // The target, not a path: where a file lands is the
                        // sink's rule (§10's fastlane layout), and repeating it
                        // here would be a second copy to drift from.
                        written.push(json!({
                            "locale": locale.as_str(),
                            "device": device.as_str(),
                            "frame": index,
                        }));
                    }
                }
                // §9.2: `preview: true` returns base64 rather than writing. A
                // preview is deliberately off-size and §5.5 forbids shipping
                // one, so it must not be able to land in `out/` at all.
                None => images.push(json!({
                    "locale": locale.as_str(),
                    "device": device.as_str(),
                    "frame": index,
                    "png_base64": base64(&bytes),
                })),
            }
        }
    }

    Ok(tool_result(
        &json!({
            "scene": path.as_str(),
            "preview": preview,
            "written": written,
            "images": images,
            "diagnostics": diagnostics_of(&diagnostics),
        }),
        has_errors(&diagnostics),
    ))
}

// ---------------------------------------------------------------- shared ---

/// Everything `validate` checks and `render` needs, in one pass.
///
/// The same stages in the same order as `verbs::render`, because §5.5's
/// "enforced, not advisory" rests on the two agreeing — a second lighter check
/// here would drift from what actually ships.
struct Sheets {
    laid: Vec<(LocaleId, DeviceId, Laid)>,
    /// **One set for the whole run.** `Laid` deliberately does not carry its
    /// faces: layout and raster must measure and draw against the same
    /// `FontSet`, because a set rebuilt between the two could resolve a cluster
    /// to a different face. Phase 1's review also measured the per-combination
    /// version at 320 MB of pointless work for a CJK project.
    fonts: FontSet,
    naming: NamingScheme,
}

fn lay_out_everything(
    session: &Session,
    path: &ScenePath,
    devices: &[String],
    locales: &[String],
) -> (Option<Sheets>, Vec<Diagnostic>) {
    let document = session.document(path);
    let mut diagnostics = document.diagnostics;
    let Some(scene) = document.output else {
        return (None, diagnostics);
    };

    let planned = session.plan(&scene, devices, locales);
    diagnostics.extend(planned.diagnostics);
    let Some(plan) = planned.output else {
        return (None, diagnostics);
    };

    let provisioned = session.provision(&scene);
    diagnostics.extend(provisioned.diagnostics);
    let fonts = provisioned.output.unwrap_or_default();

    let mut laid = Vec::new();
    for (locale, device) in plan.combinations() {
        let sheet = session.lay_out(&scene, &fonts, locale, device);
        diagnostics.extend(attributed(sheet.diagnostics, locale, device));
        if let Some(sheet) = sheet.output {
            laid.push((locale.clone(), device.clone(), sheet));
        }
    }

    (Some(Sheets { laid, fonts, naming: scene.output.naming }), diagnostics)
}

fn scene_path(arguments: &Value) -> Result<ScenePath, Failure> {
    let named = string_at(arguments, "scene").unwrap_or("scene.json");
    ScenePath::new(named)
        .map_err(|_| Failure::invalid_params(format!("'{named}' is not a usable document path")))
}

fn string_at<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments.get(key).and_then(Value::as_str)
}

fn strings_at(arguments: &Value, key: &str) -> Vec<String> {
    arguments
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items.iter().filter_map(Value::as_str).map(str::to_owned).collect()
        })
        .unwrap_or_default()
}

/// A tool that ran and has bad news, with the diagnostics that say why.
fn reported(context: Value, diagnostics: &[Diagnostic]) -> Value {
    let mut payload = context;
    payload["diagnostics"] = diagnostics_of(diagnostics);
    payload["ok"] = json!(false);
    tool_result(&payload, true)
}

/// §9.2's contract: every diagnostic carries a JSON Pointer into the document.
fn diagnostics_of(diagnostics: &[Diagnostic]) -> Value {
    json!(
        diagnostics
            .iter()
            .map(|diagnostic| json!({
                "severity": format!("{:?}", diagnostic.severity).to_lowercase(),
                "path": diagnostic.path.as_str(),
                "message": diagnostic.message,
                "hint": diagnostic.fix_hint,
            }))
            .collect::<Vec<_>>()
    )
}

fn hex(colour: &marquee_scene::Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", colour.r, colour.g, colour.b)
}

/// Any error at all in a batch of diagnostics.
fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(|diagnostic| diagnostic.severity == Severity::Error)
}

/// The compact enum listing §9.2 asks for beside the schema.
///
/// Read out of the schema rather than written here: a hand-kept list is a
/// second source of truth for exactly the values a model will guess wrong, and
/// it stops matching the day someone adds a pose.
fn cheat_sheet() -> Value {
    fn walk(value: &Value, at: &str, found: &mut serde_json::Map<String, Value>) {
        if let Value::Object(fields) = value {
            if let Some(Value::Array(variants)) = fields.get("enum") {
                found.insert(at.to_owned(), Value::Array(variants.clone()));
            }
            for (key, child) in fields {
                walk(child, &format!("{at}/{key}"), found);
            }
        } else if let Value::Array(items) = value {
            for (index, item) in items.iter().enumerate() {
                walk(item, &format!("{at}/{index}"), found);
            }
        }
    }

    let schema = serde_json::to_value(Scene::json_schema()).unwrap_or(Value::Null);
    let mut found = serde_json::Map::new();
    walk(&schema, "", &mut found);
    Value::Object(found)
}

fn scaled(frame: SizePx, scale: f32) -> SizePx {
    SizePx {
        w: (frame.w as f32 * scale).round() as u32,
        h: (frame.h as f32 * scale).round() as u32,
    }
}

/// RFC 4648 base64, standard alphabet with padding.
///
/// Twenty lines against a dependency in a binary that pins every crate
/// exactly — and the algorithm is published, which a crate's implementation is
/// not. The same trade this workspace made for its PRNG.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let triple = chunk.iter().enumerate().fold(0u32, |acc, (index, byte)| {
            acc | (*byte as u32) << (16 - 8 * index)
        });
        for slot in 0..4 {
            if slot <= chunk.len() {
                let index = (triple >> (18 - 6 * slot)) & 0x3F;
                encoded.push(ALPHABET[index as usize] as char);
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checked against RFC 4648's own test vectors, including both padding
    /// lengths — the two cases a hand-rolled encoder gets wrong.
    #[test]
    fn base64_matches_the_rfc_4648_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    /// High bytes are what a PNG is made of, and a sign error here would only
    /// show up as an image a client cannot decode.
    #[test]
    fn base64_survives_bytes_with_the_top_bit_set() {
        assert_eq!(base64(&[0xFF, 0xFE, 0xFD]), "//79");
        assert_eq!(base64(&[0x89, b'P', b'N', b'G']), "iVBORw==");
    }

    /// `tools/list` and `call` reading one table is the point of `TOOLS`.
    #[test]
    fn every_advertised_tool_is_one_that_dispatch_answers_for() {
        let listed = catalog();
        let names: Vec<&str> = listed["tools"]
            .as_array()
            .expect("a list")
            .iter()
            .map(|tool| tool["name"].as_str().expect("a name"))
            .collect();

        assert_eq!(names.len(), TOOLS.len());
        for name in names {
            let session = Session::open(std::env::temp_dir());
            // Dispatch must not answer "no tool named…" for anything listed.
            // Whether the *call* then succeeds depends on the project, which is
            // not what this asserts.
            if let Err(failure) = call(&session, name, &json!({})) {
                assert!(
                    !failure.message.contains("no tool named"),
                    "{name} is listed but unknown to dispatch"
                );
            }
        }
    }

    #[test]
    fn a_tool_that_does_not_exist_is_invalid_params() {
        let session = Session::open(std::env::temp_dir());

        let failure = call(&session, "make_coffee", &json!({})).expect_err("no such tool");

        assert!(failure.message.contains("make_coffee"));
    }

    #[test]
    fn every_tool_declares_an_object_schema_a_client_can_validate_against() {
        for tool in TOOLS {
            let schema = (tool.schema)();
            assert_eq!(schema["type"], json!("object"), "{} has no object schema", tool.name);
        }
    }
}
