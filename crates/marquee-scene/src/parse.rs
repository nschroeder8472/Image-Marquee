//! Parsing, and the unknown-key collector.
//!
//! Unknown keys are collected by walking the generated JSON Schema over the
//! untyped document *before* typed deserialization. The obvious alternative —
//! `#[serde(flatten)] extra: Map<String, Value>` on every struct — would need
//! that field on ~40 types and would be silently forgotten on the next one.
//! Walking the schema also reuses what `/api/schema` already publishes, and
//! yields path-accurate diagnostics for free.

use serde_json::{Map, Value};

use crate::diagnostics::{Diagnostic, DiagnosticCode, Outcome};
use crate::scene::Scene;
use crate::values::JsonPointer;

/// The document as written, before typing.
///
/// RFC 7386 merge patch is applied to this, never to `Scene`: `null` in a merge
/// patch means *delete this key*, and once typed, `Option<T>` cannot tell
/// "absent" from "explicitly null".
#[derive(Clone, Debug, PartialEq)]
pub struct RawScene(Value);

impl RawScene {
    pub fn new(value: Value) -> Self {
        Self(value)
    }

    pub fn as_value(&self) -> &Value {
        &self.0
    }

    pub fn into_value(self) -> Value {
        self.0
    }

    /// Pretty-printed with a trailing newline — what gets written back to
    /// `scene.json` when the editor autosaves.
    pub fn to_json(&self) -> String {
        let mut rendered = serde_json::to_string_pretty(&self.0).unwrap_or_default();
        rendered.push('\n');
        rendered
    }
}

/// Bytes to a typed `Scene`, keeping the untyped form alongside it.
///
/// Unknown keys are warnings and never stop the parse (constraint #13).
/// Malformed JSON and values that do not fit the schema do stop it — there is
/// nothing to degrade to.
pub fn parse_scene(raw: &[u8]) -> Outcome<(Scene, RawScene)> {
    let value: Value = match serde_json::from_slice(raw) {
        Ok(value) => value,
        Err(error) => {
            return Outcome::failed(vec![Diagnostic::error(
                root(),
                DiagnosticCode::MalformedJson,
                format!("document is not valid JSON: {error}"),
            )]);
        }
    };

    parse_value(value)
}

/// The same checks, starting from a document that is already parsed.
///
/// The patch path lands here: re-serializing a merged `Value` to a string only
/// to parse it straight back would be a full round trip for nothing.
pub fn parse_value(value: Value) -> Outcome<(Scene, RawScene)> {
    let mut diagnostics = collect_unknown_keys(&value);

    match serde_json::from_value::<Scene>(value.clone()) {
        Ok(scene) => Outcome::with((scene, RawScene(value)), diagnostics),
        Err(error) => {
            diagnostics.push(Diagnostic::error(
                root(),
                DiagnosticCode::InvalidValue,
                format!("document does not fit the schema: {error}"),
            ));
            Outcome::failed(diagnostics)
        }
    }
}

/// Every key in `document` that the published schema does not describe.
pub fn collect_unknown_keys(document: &Value) -> Vec<Diagnostic> {
    let schema = match serde_json::to_value(Scene::json_schema()) {
        Ok(schema) => schema,
        Err(_) => return Vec::new(),
    };
    let definitions = schema
        .get("$defs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut walker = SchemaWalker { definitions: &definitions, diagnostics: Vec::new() };
    walker.walk(&schema, document, &root());
    walker.diagnostics
}

fn root() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

/// Borrows the definition table rather than owning it — probing an alternative
/// spawns a walker per branch per node, and cloning ~45 schema definitions each
/// time turns validation into the most expensive thing the editor does on a
/// keystroke.
struct SchemaWalker<'a> {
    definitions: &'a Map<String, Value>,
    diagnostics: Vec<Diagnostic>,
}

impl SchemaWalker<'_> {
    fn walk(&mut self, schema: &Value, value: &Value, at: &JsonPointer) {
        let Some(schema) = self.resolve(schema) else {
            return;
        };

        if let Some(branches) = alternatives(&schema) {
            self.walk_alternatives(branches, value, at);
            return;
        }

        match value {
            Value::Object(fields) => self.walk_object(&schema, fields, at),
            Value::Array(items) => self.walk_array(&schema, items, at),
            _ => {}
        }
    }

    /// Optional fields, untagged unions and tagged enums all arrive as
    /// `oneOf`/`anyOf`.
    ///
    /// Branches are filtered by applicability first. Without that, the
    /// `{"type": "null"}` arm that every `Option<T>` carries would win every
    /// contest — it describes nothing, so it never complains, and every nested
    /// unknown key would go unreported.
    ///
    /// Among the branches that could match, the one that complains least is the
    /// one the author meant; reporting every branch would flag correct
    /// documents against their siblings.
    fn walk_alternatives(&mut self, branches: &[Value], value: &Value, at: &JsonPointer) {
        let best = branches
            .iter()
            .filter(|branch| self.branch_applies(branch, value))
            .map(|branch| {
                let mut probe =
                    SchemaWalker { definitions: self.definitions, diagnostics: Vec::new() };
                probe.walk(branch, value, at);
                probe.diagnostics
            })
            .min_by_key(Vec::len);

        if let Some(complaints) = best {
            self.diagnostics.extend(complaints);
        }
    }

    /// Whether this branch could describe `value` at all.
    ///
    /// Two signals, both cheap: the declared JSON type, and any `const`-valued
    /// property — which is how a tagged enum's discriminator appears, making
    /// variant selection exact rather than a guess.
    fn branch_applies(&self, branch: &Value, value: &Value) -> bool {
        let Some(schema) = self.resolve(branch) else {
            return false;
        };

        if let Some(declared) = schema.get("type")
            && !type_matches(declared, value)
        {
            return false;
        }

        let (Some(properties), Some(fields)) =
            (schema.get("properties").and_then(Value::as_object), value.as_object())
        else {
            return true;
        };

        properties.iter().all(|(name, subschema)| match subschema.get("const") {
            Some(discriminator) => fields.get(name) == Some(discriminator),
            None => true,
        })
    }

    fn walk_object(&mut self, schema: &Value, fields: &Map<String, Value>, at: &JsonPointer) {
        let properties = schema.get("properties").and_then(Value::as_object);
        let additional = schema.get("additionalProperties");

        for (key, child) in fields {
            let child_path = at.child(key);

            if let Some(subschema) = properties.and_then(|props| props.get(key)) {
                self.walk(subschema, child, &child_path);
                continue;
            }

            match additional {
                // A map type: keys are free, values are described.
                Some(subschema) if subschema != &Value::Bool(false) => {
                    self.walk(subschema, child, &child_path);
                }
                // A struct: anything not in `properties` is unknown. Warn, keep
                // going — the draft still renders.
                _ if properties.is_some() => {
                    self.diagnostics.push(
                        Diagnostic::warning(
                            child_path,
                            DiagnosticCode::UnknownKey,
                            format!("'{key}' is not a property the schema defines"),
                        )
                        .with_hint("remove it, or check the spelling against /api/schema"),
                    );
                }
                // No `properties` at all: an opaque schema. Nothing to check.
                _ => {}
            }
        }
    }

    fn walk_array(&mut self, schema: &Value, items: &[Value], at: &JsonPointer) {
        let Some(subschema) = schema.get("items") else {
            return;
        };
        for (index, item) in items.iter().enumerate() {
            self.walk(subschema, item, &at.child(index.to_string()));
        }
    }

    /// Follows `$ref` into `$defs`. Returns `None` for a dangling reference,
    /// which means "cannot check this subtree" rather than "unknown key".
    fn resolve(&self, schema: &Value) -> Option<Value> {
        let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
            return Some(schema.clone());
        };
        let name = reference.strip_prefix("#/$defs/")?;
        self.definitions.get(name).cloned()
    }
}

/// Matches a schema's `type` keyword — a string, or an array of them — against
/// the JSON kind actually present.
fn type_matches(declared: &Value, value: &Value) -> bool {
    let names: Vec<&str> = match declared {
        Value::String(name) => vec![name.as_str()],
        Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
        _ => return true,
    };

    names.iter().any(|name| match *name {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    })
}

fn alternatives(schema: &Value) -> Option<&[Value]> {
    ["oneOf", "anyOf"]
        .iter()
        .find_map(|key| schema.get(*key).and_then(Value::as_array))
        .map(Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::SchemaVersion;

    const MINIMAL: &str = r#"{ "version": 1, "frames": [] }"#;

    fn unknown_key_paths(json: &str) -> Vec<String> {
        let document: Value = serde_json::from_str(json).expect("fixture should be valid JSON");
        collect_unknown_keys(&document)
            .iter()
            .map(|d| d.path.as_str().to_owned())
            .collect()
    }

    #[test]
    fn a_valid_document_parses_without_complaint() {
        let outcome = parse_scene(MINIMAL.as_bytes());

        assert!(outcome.diagnostics.is_empty());
        assert!(outcome.output.is_some());
    }

    #[test]
    fn the_typed_and_untyped_forms_describe_the_same_document() {
        let outcome = parse_scene(MINIMAL.as_bytes());

        let (scene, raw) = outcome.output.expect("a valid document yields both forms");
        assert_eq!(scene.version, SchemaVersion::CURRENT);
        assert_eq!(raw.as_value().get("version"), Some(&Value::from(1)));
    }

    #[test]
    fn malformed_json_stops_the_parse() {
        let outcome = parse_scene(b"{ not json");

        assert!(outcome.output.is_none());
        assert_eq!(outcome.diagnostics[0].code, DiagnosticCode::MalformedJson);
    }

    #[test]
    fn a_value_of_the_wrong_type_stops_the_parse() {
        let outcome = parse_scene(br#"{ "version": "one", "frames": [] }"#);

        assert!(outcome.output.is_none());
        assert!(outcome.has_errors());
    }

    #[test]
    fn a_missing_required_field_stops_the_parse() {
        let outcome = parse_scene(br#"{ "frames": [] }"#);

        assert!(outcome.output.is_none());
    }

    #[test]
    fn an_unknown_root_key_warns_but_still_produces_a_scene() {
        let outcome = parse_scene(br#"{ "version": 1, "frames": [], "vibe": "energetic" }"#);

        assert!(outcome.output.is_some(), "the draft must still render");
        assert!(!outcome.has_errors());
        assert_eq!(outcome.diagnostics[0].code, DiagnosticCode::UnknownKey);
    }

    #[test]
    fn an_unknown_key_is_reported_at_its_own_path() {
        let paths = unknown_key_paths(
            r#"{ "version": 1, "frames": [ { "caption": { "vibe": "energetic" } } ] }"#,
        );

        assert_eq!(paths, vec!["/frames/0/caption/vibe"]);
    }

    #[test]
    fn palette_keys_are_free_because_the_schema_describes_a_map() {
        let paths = unknown_key_paths(
            r##"{ "version": 1, "frames": [],
                  "theme": { "palette": { "anythingTheAuthorLikes": "#FFFFFF" } } }"##,
        );

        assert!(paths.is_empty(), "map keys are data, not schema violations: {paths:?}");
    }

    #[test]
    fn a_tagged_variant_is_checked_against_the_branch_it_names() {
        let paths = unknown_key_paths(
            r#"{ "version": 1, "frames": [],
                 "sheet": { "background": { "type": "solid", "color": "@bg", "radius": 4 } } }"#,
        );

        assert_eq!(paths, vec!["/sheet/background/radius"]);
    }

    #[test]
    fn a_correct_tagged_variant_produces_no_complaints_from_the_other_branches() {
        let paths = unknown_key_paths(
            r#"{ "version": 1, "frames": [],
                 "sheet": { "background": { "type": "solid", "color": "@bg" } } }"#,
        );

        assert!(paths.is_empty(), "sibling variants must not be reported: {paths:?}");
    }

    #[test]
    fn parsing_an_already_parsed_document_runs_the_same_checks() {
        let document: Value =
            serde_json::from_str(r#"{ "version": 1, "frames": [], "vibe": "energetic" }"#).unwrap();

        let outcome = parse_value(document);

        assert!(outcome.output.is_some());
        assert_eq!(outcome.diagnostics[0].code, DiagnosticCode::UnknownKey);
    }

    #[test]
    fn the_raw_form_round_trips_to_pretty_json_with_a_trailing_newline() {
        let raw = RawScene::new(serde_json::json!({ "version": 1 }));

        let rendered = raw.to_json();

        assert!(rendered.ends_with("}\n"));
    }
}
