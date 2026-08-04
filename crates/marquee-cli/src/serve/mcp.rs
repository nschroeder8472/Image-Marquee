//! `/mcp` — §4.2's streamable HTTP transport for the §9.2 tools.
//!
//! The same [`Server`] the stdio transport drives, reached over one POST per
//! request. §4.2 lists this route beside `/api/*` and `/ws`, and its table has
//! been "complete only as of Phase 6" since Phase 2 wrote that note.
//!
//! A `Session` is opened per request rather than held in `ServeState`. That is
//! deliberate: `serve`'s whole design is that the project on disk can change
//! under it — the watcher exists for exactly that — and a session caches
//! decoded assets and the device catalog. A held one would answer `validate`
//! against a document the editor had already replaced.

use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::mcp::Server;
use crate::pipeline::Session;
use std::sync::Arc;

use crate::serve::ServeState;

type Shared = State<Arc<ServeState>>;

/// One JSON-RPC request in, one response out.
///
/// A notification gets `202 Accepted` with no body, which is what the
/// streamable-HTTP transport specifies for a message that has no reply — and
/// the HTTP-shaped version of the same rule the stdio loop follows by writing
/// nothing.
pub async fn post(State(state): Shared, body: String) -> Response {
    let server = Server::new(Session::open(&state.root));

    // The tools render, which is CPU-bound and long: a full export on the
    // runtime's own thread would stall every other request the editor has in
    // flight, including the `/ws` notifications it is waiting on.
    let answered = tokio::task::spawn_blocking(move || {
        server.handle_body(&body).map(|answer| answer.to_string())
    })
    .await;

    match answered {
        Ok(Some(answer)) => {
            ([(header::CONTENT_TYPE, "application/json")], answer).into_response()
        }
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        // The blocking task panicked. Reported rather than propagated: this is
        // a server, and one bad call must not take the editor's file bridge
        // down with it.
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            [(header::CONTENT_TYPE, "application/json")],
            crate::mcp::protocol::malformed(format!("the tool call did not complete: {error}"))
                .to_string(),
        )
            .into_response(),
    }
}
