//! §9.2's MCP server: the same tools over two transports (§4.2).
//!
//! `marquee mcp` speaks stdio, which is the transport Claude Desktop launches
//! a server as a subprocess for; `serve` exposes the same dispatch at `/mcp`.
//! Both call [`Server::handle`] and neither knows the other exists — which is
//! what keeps §4.2's route table and §4.1's verb table describing one server
//! rather than two that drifted.

pub mod protocol;
pub mod stdio;
pub mod tools;

use serde_json::Value;

use crate::pipeline::Session;
use protocol::{Answer, Failure, Request, call_params, response, server_info};

/// The name and version a client sees in `initialize`.
const SERVER_NAME: &str = "marquee";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// One project, answering MCP calls against it.
pub struct Server {
    session: Session,
}

impl Server {
    pub fn new(session: Session) -> Self {
        Self { session }
    }

    /// Answers one request, or returns `None` for a notification.
    ///
    /// `None` rather than an empty response object: JSON-RPC forbids replying
    /// to a notification, and a client that sees one has a reply it cannot
    /// match to any call it made.
    pub fn handle(&self, request: &Request) -> Option<Value> {
        if request.is_notification() {
            return None;
        }
        Some(response(request.id.clone(), self.answer(&request.method, &request.params)))
    }

    fn answer(&self, method: &str, params: &Value) -> Answer {
        match method {
            "initialize" => Ok(server_info(SERVER_NAME, SERVER_VERSION)),
            "ping" => Ok(serde_json::json!({})),
            "tools/list" => Ok(tools::catalog()),
            "tools/call" => {
                let (name, arguments) = call_params(params)?;
                tools::call(&self.session, name, arguments)
            }
            other => Err(Failure::no_such_method(other)),
        }
    }

    /// Parses a body and answers it, which is the whole of the HTTP transport
    /// and most of the stdio one.
    pub fn handle_body(&self, body: &str) -> Option<Value> {
        // Parsed in two steps so the two failures stay distinguishable: a body
        // that is not JSON is a parse error, and JSON that is not a request
        // object is an invalid request. Both get an answer even though no id
        // can be recovered from either — a client that sent something broken is
        // otherwise left waiting on a reply that will never come.
        let value = match serde_json::from_str::<Value>(body) {
            Ok(value) => value,
            Err(error) => return Some(protocol::malformed(error.to_string())),
        };
        match serde_json::from_value::<Request>(value) {
            Ok(request) => self.handle(&request),
            Err(error) => Some(protocol::not_a_request(error.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn server() -> Server {
        Server::new(Session::open(std::env::temp_dir()))
    }

    fn ask(body: Value) -> Option<Value> {
        server().handle_body(&body.to_string())
    }

    #[test]
    fn initialize_answers_with_the_protocol_version_and_the_server_name() {
        let answer = ask(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
            .expect("a reply");

        assert_eq!(answer["result"]["protocolVersion"], json!(protocol::PROTOCOL_VERSION));
        assert_eq!(answer["result"]["serverInfo"]["name"], json!(SERVER_NAME));
    }

    /// §9.2's table, reachable. A client lists before it calls, and a tool
    /// missing here is a tool no model will ever use.
    #[test]
    fn tools_list_carries_every_tool_section_9_2_names() {
        let answer =
            ask(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).expect("a reply");

        let listed: Vec<String> = answer["result"]["tools"]
            .as_array()
            .expect("a list")
            .iter()
            .map(|tool| tool["name"].as_str().expect("a name").to_owned())
            .collect();

        for named in [
            "get_schema",
            "list_devices",
            "list_templates",
            "list_fonts",
            "analyze_screenshot",
            "draft_scene",
            "patch_scene",
            "render",
            "validate",
            "export",
        ] {
            assert!(listed.contains(&named.to_owned()), "§9.2 names {named}; the server does not");
        }
    }

    /// Answering a notification is a protocol violation, and the symptom is a
    /// client stuck matching a reply to a call it never made.
    #[test]
    fn a_notification_is_not_answered_at_all() {
        assert!(
            ask(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none()
        );
    }

    #[test]
    fn an_unknown_method_is_reported_rather_than_ignored() {
        let answer =
            ask(json!({ "jsonrpc": "2.0", "id": 3, "method": "sorcery" })).expect("a reply");

        assert_eq!(answer["error"]["code"], json!(protocol::code::METHOD_NOT_FOUND));
    }

    #[test]
    fn a_malformed_body_still_gets_an_answer() {
        let answer = server().handle_body("{ not json").expect("a reply");

        assert_eq!(answer["error"]["code"], json!(protocol::code::PARSE_ERROR));
    }

    /// Well-formed JSON that is not a request object — the shape a buggy client
    /// sends, and the one worth telling apart from a broken serializer.
    #[test]
    fn valid_json_that_is_not_a_request_is_an_invalid_request() {
        let answer = server().handle_body(r#"{"jsonrpc":"2.0","id":1}"#).expect("a reply");

        assert_eq!(answer["error"]["code"], json!(protocol::code::INVALID_REQUEST));
    }

    #[test]
    fn calling_a_tool_that_does_not_exist_fails_the_call_rather_than_the_transport() {
        let answer = ask(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "make_coffee" },
        }))
        .expect("a reply");

        assert_eq!(answer["error"]["code"], json!(protocol::code::INVALID_PARAMS));
    }

    /// A tool that needs no project answers without one, which is what makes
    /// `get_schema` and `list_devices` usable before `init` has ever run.
    #[test]
    fn a_project_independent_tool_answers_against_an_empty_directory() {
        let answer = ask(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "list_devices" },
        }))
        .expect("a reply");

        let text = answer["result"]["content"][0]["text"].as_str().expect("text");
        assert!(text.contains("iphone-6.9"), "the bundled catalog is always available: {text}");
        assert_eq!(answer["result"]["isError"], json!(false));
    }
}
