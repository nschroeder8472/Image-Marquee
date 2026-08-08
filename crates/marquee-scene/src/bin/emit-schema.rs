//! `cargo run -p marquee-scene --bin emit-schema` — the schema, on stdout.
//!
//! Two roots, one command:
//!
//! * no argument — `Scene::json_schema()`, exactly what `/api/schema` serves.
//! * `--bundle` — `Scene` *and* `Diagnostic` under one root, for the editor's
//!   generated TypeScript. Both must reach TS, and generating them separately
//!   would emit the definitions they share (`JsonPointer`, `SizePx`) twice.
//!
//! Byte-stable because the workspace deliberately leaves `serde_json`'s
//! `preserve_order` off, so its map stays a `BTreeMap` and every run sorts keys
//! the same way. That stability is what lets CI assert regeneration is a no-op
//! (constraint #14).

use std::io::{self, Write};

use marquee_scene::{ConcreteValue, DeviceSpec, Diagnostic, Provenance, Quad, Rect, Scene};
use schemars::JsonSchema;

/// The bundle's root. A wrapper with no meaning of its own — it exists so one
/// `$defs` block covers every type that crosses to TypeScript, and the
/// interface it produces is an artifact nothing imports.
///
/// The six beyond `Scene` are what the boundaries carry: diagnostics on every
/// call, element bounds, the true corners of the turned ones and computed values
/// on a preview, the provenance an expansion reports, and the device catalog
/// `/api/project` publishes. None is reachable from `Scene` itself, and all of
/// them are schema types — so they are generated rather than hand-written, like
/// everything else that crosses.
#[derive(JsonSchema)]
#[allow(dead_code)]
struct GeneratedTypes {
    scene: Scene,
    diagnostic: Diagnostic,
    bounds: Rect,
    outline: Quad,
    computed: ConcreteValue,
    provenance: Provenance,
    device: DeviceSpec,
}

fn main() -> io::Result<()> {
    let bundled = std::env::args().any(|argument| argument == "--bundle");
    let mut out = io::stdout().lock();
    out.write_all(schema(bundled).as_bytes())?;
    out.write_all(b"\n")
}

/// The published schema as the text this command prints.
fn schema(bundled: bool) -> String {
    let schema = if bundled {
        schemars::schema_for!(GeneratedTypes)
    } else {
        Scene::json_schema()
    };
    serde_json::to_string_pretty(&schema).expect("a schema serializes")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emitted(bundled: bool) -> serde_json::Value {
        serde_json::from_str(&schema(bundled)).expect("the command emits JSON")
    }

    #[test]
    fn the_default_root_is_what_the_schema_route_serves() {
        let schema = emitted(false);

        assert!(schema["properties"].get("frames").is_some(), "the root is the Scene");
    }

    #[test]
    fn the_bundle_carries_both_roots_the_editor_needs() {
        let definitions = emitted(true);
        let definitions = &definitions["$defs"];

        assert!(definitions.get("Scene").is_some(), "the document");
        assert!(definitions.get("Diagnostic").is_some(), "what every response carries");
    }

    #[test]
    fn the_bundle_defines_a_shared_type_once() {
        let bundle = emitted(true);
        let pointers = bundle["$defs"]
            .as_object()
            .expect("definitions are an object")
            .keys()
            .filter(|name| name.as_str() == "JsonPointer")
            .count();

        assert_eq!(pointers, 1, "a type both roots reach must not be emitted twice");
    }

    #[test]
    fn two_runs_emit_identical_bytes() {
        assert_eq!(schema(true), schema(true), "CI asserts regeneration produces no diff");
    }
}
