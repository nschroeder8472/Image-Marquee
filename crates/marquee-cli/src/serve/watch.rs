//! The watcher, and the `/ws` socket it feeds.
//!
//! Phase 2's editing path is an external editor: §8.5's autosave-plus-watch is
//! what makes `scene.json` a first-class surface without an in-app drawer. That
//! makes the race between the two writers load-bearing rather than a detail,
//! and this module is where it is settled:
//!
//! * **Echo suppression by content hash.** The server writes revision R and
//!   remembers it; the filesystem event that follows carries R, and is
//!   suppressed. Comparing timestamps instead would be fooled by a debounce
//!   firing late and by editors that write a file twice.
//! * **A debounce, then a re-read.** An editor's save is often several events.
//!   Reading once, after they stop, means one broadcast per save.
//! * **A parse-fail retry.** Truncate-then-write editors leave the file empty
//!   for an instant. Broadcasting that would blank the editor's document for
//!   no reason, so an unparseable read is tried once more before it is either
//!   believed or dropped.
//!
//! The directory is watched, not the file. `write_atomic` replaces the document
//! by renaming over it, and a watch on the inode would follow the file that was
//! replaced.

use std::io;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use futures_util::SinkExt;
use futures_util::stream::StreamExt;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::serve::state::{SceneChanged, ServeState};

/// How long to wait after a failed parse before believing it.
///
/// One retry, not a loop: a document that is still invalid after this is a
/// document the author is editing, and the editor's own diagnostics are the
/// right place for that — not a suppressed notification.
const RETRY_AFTER: Duration = Duration::from_millis(60);

/// Watches the project for changes to the scene document.
///
/// The returned handle owns the watcher; dropping it stops the notifications.
pub fn spawn(state: Arc<ServeState>, debounce: Duration) -> io::Result<Watching> {
    let (events, changed) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event| {
        // A send failure means the reader thread is gone, which happens only
        // during shutdown. Nothing to report and nowhere to report it.
        let _ = events.send(event);
    })
    .map_err(io::Error::other)?;

    watcher.watch(&state.root, RecursiveMode::NonRecursive).map_err(io::Error::other)?;

    let worker = thread::spawn(move || debounced(&state, &changed, debounce));
    Ok(Watching { _watcher: watcher, _worker: worker })
}

/// Keeps the watcher alive for as long as the server runs.
pub struct Watching {
    _watcher: RecommendedWatcher,
    _worker: thread::JoinHandle<()>,
}

/// Coalesces a burst of filesystem events into one re-read.
fn debounced(
    state: &ServeState,
    events: &mpsc::Receiver<notify::Result<notify::Event>>,
    debounce: Duration,
) {
    while events.recv().is_ok() {
        // Drain whatever else arrives inside the window. An editor's save is
        // rarely one event, and re-reading per event would broadcast the same
        // document several times.
        while events.recv_timeout(debounce).is_ok() {}

        if let Some(change) = changed_document(state) {
            // No receivers is the normal case with no browser attached.
            let _ = state.changes.send(change);
        }
    }
}

/// The document as it now is, when that is news worth sending.
fn changed_document(state: &ServeState) -> Option<SceneChanged> {
    let (bytes, revision) = read_settled(state)?;

    if state.is_own_write(&revision) {
        return None;
    }

    Some(SceneChanged { revision, body: String::from_utf8(bytes).ok()? })
}

/// Reads the document, giving a truncate-then-write editor one chance to
/// finish.
fn read_settled(state: &ServeState) -> Option<(Vec<u8>, String)> {
    let parses = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).is_ok();

    match state.read_scene() {
        Ok((bytes, revision)) if parses(&bytes) => Some((bytes, revision)),
        _ => {
            thread::sleep(RETRY_AFTER);
            let (bytes, revision) = state.read_scene().ok()?;
            parses(&bytes).then_some((bytes, revision))
        }
    }
}

/// `/ws` — one notification per external change.
///
/// Not a domain event. There is one aggregate and nothing to be eventually
/// consistent with; this says "the file moved under you", which is
/// infrastructure.
pub async fn subscribe(State(state): State<Arc<ServeState>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| forward(socket, state))
}

async fn forward(socket: WebSocket, state: Arc<ServeState>) {
    let mut changes = state.changes.subscribe();
    let (mut sink, mut incoming) = socket.split();

    loop {
        tokio::select! {
            change = changes.recv() => {
                let Ok(change) = change else { break };
                let Ok(text) = serde_json::to_string(&change) else { continue };
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
            // The editor sends nothing; reading is how a closed socket is
            // noticed rather than written to forever.
            frame = incoming.next() => {
                if frame.is_none() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::testing::Project;
    use crate::serve::state::revision_of;

    fn state(project: &Project) -> Arc<ServeState> {
        Arc::new(ServeState::new(project.path(), "scene.json").expect("the directory exists"))
    }

    #[test]
    fn a_change_from_outside_is_news() {
        let project = Project::new("watch-external");
        project.write("scene.json", br#"{"version":1}"#);
        let state = state(&project);

        let change = changed_document(&state).expect("an external edit is broadcast");

        assert_eq!(change.revision, revision_of(br#"{"version":1}"#));
        assert!(change.body.contains("version"));
    }

    /// Without this the editor's own autosave bounces off the watcher and comes
    /// back as an external change, on every save.
    #[test]
    fn the_servers_own_write_is_not_news() {
        let project = Project::new("watch-echo");
        project.write("scene.json", b"{}");
        let state = state(&project);

        state.save_scene(&revision_of(b"{}"), br#"{"version":1}"#).expect("writes");

        assert!(changed_document(&state).is_none(), "an echo is suppressed");
    }

    /// A truncate-then-write editor leaves the file empty for an instant.
    /// Believing that would blank the editor's document.
    #[test]
    fn a_document_caught_mid_write_is_not_broadcast() {
        let project = Project::new("watch-partial");
        project.write("scene.json", b"");
        let state = state(&project);

        assert!(changed_document(&state).is_none(), "an unparseable read is not a change");
    }

    #[test]
    fn a_document_that_settles_after_the_retry_is_broadcast() {
        let project = Project::new("watch-settles");
        project.write("scene.json", b"{ half-written");
        let state = state(&project);

        // The retry re-reads, and by then the editor has finished.
        let settled = Arc::clone(&state);
        let writer = thread::spawn(move || {
            thread::sleep(RETRY_AFTER / 2);
            let path = settled.scene_path().expect("resolves");
            std::fs::write(path, br#"{"version":1}"#).expect("writable");
        });

        let change = changed_document(&state);
        writer.join().expect("the writer finishes");

        assert!(change.is_some(), "the second read is what a truncating editor needs");
    }
}
