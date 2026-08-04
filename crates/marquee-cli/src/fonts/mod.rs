//! Font provisioning: the only outbound network path in the workspace (§13.3).
//!
//! It lives in the driver, never in `marquee-render`, so §2's "the app must
//! never require a network call to render or export" stays a structural fact
//! rather than a rule to remember. `render`, `validate` and `serve` cannot
//! reach any of this: they would have to take a [`Fetch`], which is a visible
//! change to a signature.

pub mod index;
pub mod provision;

use std::time::Duration;

use marquee_scene::{Diagnostic, DiagnosticCode, JsonPointer, Outcome};

pub use index::SubsetIndex;
pub use provision::{Fetch, Provisioned, provision};

/// How long a single fetch may take before it is abandoned.
///
/// A CJK subset is ~10 MB, so this is generous — but unbounded would mean a
/// half-open connection hangs the command with nothing on screen.
const TIMEOUT: Duration = Duration::from_secs(120);

/// How much of a declared size is reserved before the first byte arrives.
///
/// The read itself is bounded by what the index declares (~17 MB at the top
/// end), but reserving that up front would make the declared number an
/// allocation. `read_to_end` grows past this on its own.
const PREALLOCATION_LIMIT: u64 = 1 << 20;

/// The real network, behind the [`Fetch`] seam.
pub struct Https;

impl Fetch for Https {
    fn get(&self, url: &str, max_bytes: u64) -> Outcome<Vec<u8>> {
        // The index is compiled in, so this cannot be user input — but a scheme
        // check is one line and it is what makes that a property of the code
        // rather than of the data.
        if !url.starts_with("https://") {
            return Outcome::failed(vec![failure(format!("'{url}' is not an HTTPS URL"))]);
        }

        // `https_only` covers redirects too, which the check above cannot: a
        // pinned URL that answers with a 301 to `http://` would otherwise be
        // followed in the clear. The hash makes substituted bytes useless, but
        // the scheme should hold on its own rather than lean on that.
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .https_only(true)
            .build()
            .into();

        let response = match agent.get(url).call() {
            Ok(response) => response,
            Err(error) => {
                return Outcome::failed(vec![
                    failure(format!("'{url}' could not be fetched: {error}"))
                        .with_hint("check the connection, or supply the face by hand in fonts/"),
                ]);
            }
        };

        // Bounded before the read rather than checked after it: the size is the
        // allocation, and a response that keeps coming is the failure this
        // guards against. One extra byte is enough to tell "too long" from
        // "exactly the length we expected".
        let mut body = response.into_body();
        let mut reader = std::io::Read::take(body.as_reader(), max_bytes + 1);
        let mut bytes = Vec::with_capacity(max_bytes.min(PREALLOCATION_LIMIT) as usize);
        if let Err(error) = std::io::Read::read_to_end(&mut reader, &mut bytes) {
            return Outcome::failed(vec![failure(format!("'{url}' could not be read: {error}"))]);
        }

        if bytes.len() as u64 > max_bytes {
            return Outcome::failed(vec![
                failure(format!("'{url}' is longer than the {max_bytes} bytes the index records"))
                    .with_hint("the index and the release disagree; this build will not install it"),
            ]);
        }

        Outcome::ok(bytes)
    }
}

fn failure(message: String) -> Diagnostic {
    Diagnostic::error(rootless(), DiagnosticCode::InvalidValue, message)
}

fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The one rule in this boundary that provisioning's canned `Fetch` cannot
    /// reach, because it replaces the type the rule lives in. It refuses before
    /// a socket is opened, so it is testable without one.
    #[test]
    fn a_url_that_is_not_https_is_refused_before_anything_is_opened() {
        let outcome = Https.get("http://example.invalid/Face.ttf", 1024);

        assert!(outcome.output.is_none(), "cleartext is not a transport for a face");
        assert!(
            outcome.diagnostics.iter().any(|diagnostic| diagnostic.message.contains("HTTPS")),
            "the reason has to say what was wrong: {:?}",
            outcome.diagnostics
        );
    }

    #[test]
    fn a_scheme_that_is_not_http_at_all_is_refused_too() {
        assert!(Https.get("file:///etc/passwd", 1024).output.is_none());
    }
}
