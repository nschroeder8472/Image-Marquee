//! The stdio transport (§4.2): one JSON object per line, in and out.
//!
//! §4.2 names this as the transport that "cannot be expressed as an HTTP
//! endpoint" — Claude Desktop launches a server as a subprocess and speaks to
//! its stdin and stdout. So **stdout belongs to the protocol**: every
//! diagnostic this process has to say goes to stderr, and the tools call
//! `pipeline` rather than `verbs` precisely because the verbs print.
//!
//! Split so the loop itself is testable: [`serve`] takes any reader and writer,
//! and only [`run`] reaches for the real ones.

use std::io::{BufRead, BufReader, Read, Write};

use crate::mcp::Server;
use crate::pipeline::Session;
use crate::report::Exit;

/// `marquee mcp` — serve this project over stdin/stdout until the client closes.
pub fn run(session: Session) -> Exit {
    let server = Server::new(session);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();

    match serve(&server, stdin.lock(), &mut stdout.lock()) {
        Ok(()) => Exit::Clean,
        Err(error) => {
            // stderr, not stdout: the stream this failed on is the protocol's.
            eprintln!("mcp: {error}");
            Exit::Failed
        }
    }
}

/// Reads requests until end of input, writing one response line each.
///
/// A blank line is skipped rather than answered — clients differ on whether
/// they terminate the last message, and a blank line is not a malformed
/// request. A request that will not parse *is* answered, because the client is
/// waiting on it.
pub fn serve(
    server: &Server,
    input: impl Read,
    output: &mut impl Write,
) -> std::io::Result<()> {
    for line in BufReader::new(input).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Some(answer) = server.handle_body(&line) else {
            // A notification. Nothing goes back, and the loop keeps reading.
            continue;
        };
        writeln!(output, "{answer}")?;
        // Flushed per message: a client is blocked on this reply, and a
        // buffered stdout would hold it until the buffer filled or the process
        // exited — which for a long-lived server is never.
        output.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn exchange(input: &str) -> Vec<Value> {
        let server = Server::new(Session::open(std::env::temp_dir()));
        let mut output = Vec::new();

        serve(&server, input.as_bytes(), &mut output).expect("the loop runs to end of input");

        String::from_utf8(output)
            .expect("UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("each line is one JSON object"))
            .collect()
    }

    #[test]
    fn each_request_gets_exactly_one_line_of_response() {
        let answers = exchange(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
        ));

        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0]["id"], json!(1));
        assert_eq!(answers[1]["id"], json!(2));
    }

    /// The handshake a real client actually sends: initialize, then a
    /// notification it must not be answered for, then work.
    #[test]
    fn the_notification_in_a_real_handshake_produces_no_line() {
        let answers = exchange(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
            "\n",
        ));

        assert_eq!(answers.len(), 2, "the notification must not be answered");
        assert_eq!(answers[1]["id"], json!(2));
    }

    #[test]
    fn a_blank_line_is_skipped_rather_than_answered() {
        let answers = exchange("\n\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n");

        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0]["id"], json!(9));
    }

    /// A client waiting on a reply must not be left waiting because it sent
    /// something broken — and the loop must keep going afterwards.
    #[test]
    fn a_malformed_line_is_answered_and_the_loop_continues() {
        let answers = exchange("not json at all\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n");

        assert_eq!(answers.len(), 2);
        assert!(answers[0]["error"].is_object());
        assert_eq!(answers[1]["id"], json!(2));
    }

    /// One object per line, both directions: a response spanning two lines
    /// cannot be read back by a line-oriented client.
    #[test]
    fn a_response_never_spans_more_than_one_line() {
        let server = Server::new(Session::open(std::env::temp_dir()));
        let mut output = Vec::new();

        serve(
            &server,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.as_bytes(),
            &mut output,
        )
        .expect("runs");

        let text = String::from_utf8(output).expect("UTF-8");
        assert_eq!(text.lines().count(), 1, "the tool catalog is a lot of JSON on one line");
    }
}
