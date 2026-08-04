//! JSON-RPC 2.0 as much of it as MCP uses, hand-rolled (§13.4).
//!
//! Three methods carry the whole of §9.2 — `initialize`, `tools/list` and
//! `tools/call` — over a framing `serde_json` already gives us. That is the
//! measurement behind the decision not to take `rmcp`: the wire shape is this
//! file, and a pinned dependency for it would still have to be tracked.
//!
//! Nothing here knows what a tool *does*. It parses a request, names an error
//! the way the spec names it, and serializes what it is handed — so both
//! transports and every tool share one definition of the envelope.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The revision of MCP this server speaks.
///
/// Echoed from `initialize` rather than negotiated: a client asking for a
/// version this build does not implement is better off seeing what it actually
/// got than being told "yes" and meeting the difference at the first call.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// JSON-RPC's own codes, plus the one MCP adds for a tool that does not exist.
pub mod code {
    pub const PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL_ERROR: i32 = -32603;
}

/// One request off the wire.
///
/// `id` is absent for a notification, which is the whole difference that
/// matters here: a notification gets no response, and answering one is a
/// protocol violation that shows up as a client hanging on a reply it never
/// asked for.
#[derive(Debug, Deserialize)]
pub struct Request {
    pub method: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub id: Option<Value>,
}

impl Request {
    pub fn is_notification(&self) -> bool {
        self.id.is_none()
    }
}

/// What a method produced: a result, or a failure with a code the client can
/// branch on.
pub type Answer = Result<Value, Failure>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub code: i32,
    pub message: String,
}

impl Failure {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(code::INVALID_PARAMS, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(code::INTERNAL_ERROR, message)
    }

    pub fn no_such_method(method: &str) -> Self {
        Self::new(code::METHOD_NOT_FOUND, format!("no method named '{method}'"))
    }
}

/// A complete response object, ready to serialize.
///
/// `id` is carried through even when the request could not be parsed far
/// enough to have one — JSON-RPC says a response to an unidentifiable request
/// takes a null id, and a client matching replies to calls needs that slot
/// filled rather than missing.
pub fn response(id: Option<Value>, answer: Answer) -> Value {
    let id = id.unwrap_or(Value::Null);
    match answer {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(failure) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": failure.code, "message": failure.message },
        }),
    }
}

/// A body that is not JSON at all.
pub fn malformed(message: impl Into<String>) -> Value {
    response(None, Err(Failure::new(code::PARSE_ERROR, message)))
}

/// JSON that parsed and is not a request — a missing `method`, an `id` of the
/// wrong shape. Told apart from [`malformed`] because the two send a client to
/// different places: one is a serializer bug, the other is a shape disagreement
/// about the envelope.
pub fn not_a_request(message: impl Into<String>) -> Value {
    response(None, Err(Failure::new(code::INVALID_REQUEST, message)))
}

/// What `initialize` answers with.
pub fn server_info(name: &str, version: &str) -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        // Only tools. §9's scope line is explicit that this layer has no
        // runtime and no rendering role, and advertising resources or prompts
        // would promise surfaces that do not exist.
        "capabilities": { "tools": {} },
        "serverInfo": { "name": name, "version": version },
    })
}

/// A tool result in MCP's own shape.
///
/// Structured payloads travel as pretty-printed JSON inside a text block, which
/// is what every current client renders and what a model reads most reliably.
/// `is_error` is the protocol's way of saying "the tool ran and the answer is
/// bad news" — distinct from a JSON-RPC error, which means the call itself was
/// wrong. A document that fails validation is the first, not the second.
pub fn tool_result(payload: &Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(payload)
        .unwrap_or_else(|error| format!("{{\"error\":\"unserializable result: {error}\"}}"));
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error,
    })
}

/// The `name` and `arguments` out of a `tools/call`.
pub fn call_params(params: &Value) -> Result<(&str, &Value), Failure> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::invalid_params("'name' is required and must be a string"))?;
    // An absent `arguments` is a call with no arguments, not a malformed one —
    // half the tools here take none, and clients differ on whether they send
    // the empty object.
    let arguments = params.get("arguments").unwrap_or(&Value::Null);
    Ok((name, arguments))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> Request {
        serde_json::from_str(body).expect("a request")
    }

    #[test]
    fn a_request_without_an_id_is_a_notification() {
        assert!(parse(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_notification());
    }

    #[test]
    fn a_request_with_an_id_expects_an_answer() {
        assert!(!parse(r#"{"jsonrpc":"2.0","method":"tools/list","id":1}"#).is_notification());
    }

    /// A client matches replies to calls by id, so the id has to survive a
    /// failure — the case where it matters most.
    #[test]
    fn a_failure_carries_the_id_it_was_asked_under() {
        let answer = response(Some(json!(7)), Err(Failure::no_such_method("nope")));

        assert_eq!(answer["id"], json!(7));
        assert_eq!(answer["error"]["code"], json!(code::METHOD_NOT_FOUND));
    }

    /// JSON-RPC's own rule for a request too broken to have an id.
    #[test]
    fn an_unparseable_body_answers_under_a_null_id() {
        let answer = malformed("not JSON");

        assert_eq!(answer["id"], Value::Null);
        assert_eq!(answer["error"]["code"], json!(code::PARSE_ERROR));
    }

    #[test]
    fn json_that_is_not_a_request_is_told_apart_from_json_that_will_not_parse() {
        assert_eq!(malformed("x")["error"]["code"], json!(code::PARSE_ERROR));
        assert_eq!(not_a_request("x")["error"]["code"], json!(code::INVALID_REQUEST));
    }

    #[test]
    fn a_call_may_omit_its_arguments_entirely() {
        let params = json!({ "name": "list_devices" });
        let (name, arguments) = call_params(&params).expect("parses");

        assert_eq!(name, "list_devices");
        assert_eq!(arguments, &Value::Null);
    }

    #[test]
    fn a_call_without_a_name_is_invalid_params_not_a_panic() {
        let failure = call_params(&json!({ "arguments": {} })).expect_err("no name");

        assert_eq!(failure.code, code::INVALID_PARAMS);
    }

    /// A failed validation is a *result*, not a transport error — the client
    /// asked correctly and the answer is that the document is broken.
    #[test]
    fn a_tool_that_reports_bad_news_is_still_a_successful_call() {
        let result = tool_result(&json!({ "diagnostics": ["nope"] }), true);

        assert_eq!(result["isError"], json!(true));
        assert!(result["content"][0]["text"].as_str().expect("text").contains("nope"));
    }

    #[test]
    fn initialize_advertises_tools_and_nothing_it_does_not_have() {
        let info = server_info("marquee", "0.1.0");

        assert_eq!(info["protocolVersion"], json!(PROTOCOL_VERSION));
        assert!(info["capabilities"].get("tools").is_some());
        assert!(info["capabilities"].get("resources").is_none(), "§9 has no resource surface");
    }
}
