---
feature: assist
requirement_doc: docs/spec.md
created: 2026-08-04
status: complete
---

# Assist (Phase 6)

> Phase 6 — §9's AI assist. Exit criteria per spec §12: **"Faster starts, nothing load-bearing."**

Sibling designs, all complete and binding here:

- [[image-marquee]] — Phase 1. `Session`'s four ports, `apply_patch`'s merge-patch semantics, `Diagnostic`'s JSON Pointer contract (§9.2), `DeviceCatalog`, `FontSet::available` and the exit-code table are fixed inputs.
- [[editor-shell]] — Phase 2. `serve`'s route table and its `ServeState` choke point; §4.2 says the table is complete only as of this phase, because `/mcp` is the one route it is missing.
- [[inspector]] — Phase 3. `meta.locks` and `LockSet` already exist and `apply_patch` already honours them.
- [[depth]] — Phase 4, complete. [[scale]] — Phase 5, complete.

**No design blueprint.** This phase was implemented directly from `docs/spec.md` §9 and §4.2 under `code-forge`'s "without approved design" path, in a session with no reviewer available. Every decision that a Level 2–4 pass would have settled is logged below instead.

## Decisions Log

<!-- Add new at bottom. Never remove. -->

| Date | Decision | Reasoning | Alternatives Considered |
|------|----------|-----------|------------------------|
| 2026-08-04 | Three of the five items §12's Phase 6 row names — **locks**, **diff-apply** and the pointer-addressed **diagnostics** §9.2 needs — are recorded as already delivered rather than re-scoped | Verified in the source this session, as the learnings file now insists for every phase row: `meta.locks` is a `BTreeSet<JsonPointer>` on `Scene`, `LockSet::covers` is applied by `apply_patch`, `patch.rs` already accepts §7.1's `{"frame": n, "patch": {…}}` convenience form, and Phase 3's undo stack is the "one entry per Apply" §9.1 asks for. This is the fifth consecutive phase whose row was partly already true | Re-open all five per §12's literal row (a phase that looks twice its size, and a review that cannot tell new work from old) |
| 2026-08-04 | **§13.4 resolved — the MCP layer is hand-rolled JSON-RPC**, no `rmcp` | The surface actually needed is three methods (`initialize`, `tools/list`, `tools/call`) over a framing this workspace already has `serde_json` for, and both transports already exist here: `axum` for streamable HTTP, `std::io::stdin` for stdio. A moving crate would be pinned exactly like every other output-affecting dependency and then tracked forever for a protocol whose wire shape is a page long. The project has made this trade twice before — `cosmic-text` dropped for `rustybuzz` directly, and a specified algorithm implemented rather than pulled in | `rmcp` (schema types and transports maintained upstream; a young crate in the render-critical binary, and its transport assumptions are not this project's); an MCP layer in TypeScript beside the editor (a second language holding the schema, which §2's byte-identical rule spent Phase 2 avoiding) |
| 2026-08-04 | **stdout belongs to the protocol.** The MCP tools call `pipeline::Session` directly and never `verbs::*` | `marquee mcp` speaks JSON-RPC over stdin/stdout, so a single `println!` from a verb corrupts the stream — and every verb ends in `report::print`. The pipeline stages return `Outcome<T>` and print nothing, which is what makes them the reusable half. Diagnostics reach the caller as structured tool output instead, which is what §9.2's "errors with JSON Pointer paths" asks for anyway | Reuse the verbs and capture stdout (a global redirect around a call that also renders, in a process whose stdout is a protocol); a second `--json` mode on every verb (the verbs' job is exit codes and human output) |
| 2026-08-04 | `draft_scene` returns a **validated starting scene wired to the given screenshots**, not generated prose | Under MCP the caller *is* the model, so a server-side "description → scene" would be an LLM inside a tool the LLM is calling. What the model cannot do for itself is produce a document that is valid against this build's schema with this project's devices and screenshots already in place — so that is what the tool does, and the drafting stays where the intelligence is. The description is recorded in `meta` so the caller can see what it asked for | Call an LLM from the tool (a network dependency in the binary §2 keeps offline, and a second key to manage); omit the tool (§9.2's table names it, and the model then hand-writes a document against a schema it has to re-read every time) |
| 2026-08-04 | `list_templates` reports the **one** starting point this build has, rather than being omitted or stubbed | §12 puts the template gallery in Phase 7, so one is the honest count; a tool that 404s teaches the model the server is broken, and an omitted tool makes §9.2's table wrong. The same reasoning Phase 1 used for `fonts add` — ship the verb, tell the truth about what it can do | Omit until Phase 7 (§9.2's table is then not what the server serves); invent placeholder templates (fiction in a tool a model will act on) |

| 2026-08-04 | *Implementation, cross-component.* **Beyond the planned components:** `marquee-scene::patch` gains `restore_locked` and `LockSet::paths` | Found by the first end-to-end test that drove `patch_scene` the way §9.1 describes it. Locks were enforced by stripping keys out of the *patch*, which reaches a locked path only while the patch is an object all the way down to it — and RFC 7386 replaces an array wholesale, so a document patch carrying `frames: [...]` walked past every lock beneath `/frames`. That is the literal shape of §9.1's own example, "ask for a darker palette across the set". Latent since Phase 3 because the editor patches one path at a time and §7.1's `{"frame": n}` form targets the element; the MCP layer is the first caller that can spell the array form. Restoring locked paths from the base *after* the merge is the rule that holds for both shapes, and it states the guarantee directly | Reject array-bearing patches in the tool (leaves the domain defect in place for the next caller, and refuses the one patch shape §9.1 asks for); descend arrays in `strip_locked` (stripping a key from a replacement element does not preserve the old value — the array still replaces) |
| 2026-08-04 | *Implementation.* A parse failure and a shape failure are told apart: `-32700` for a body that is not JSON, `-32600` for JSON that is not a request | They send a client to different places — a serializer bug versus a disagreement about the envelope — and one code for both is the "two unsupported cases reporting identically" pattern this project has already been bitten by twice | One code for both (fewer branches, and a client debugging its own framing learns nothing) |
| 2026-08-04 | *Implementation.* `/mcp` opens a `Session` **per request** rather than holding one in `ServeState` | `serve` is built around the project changing underneath it — the watcher exists for that — and a `Session` caches decoded assets and the device catalog. A held one would answer `validate` against a document the editor had already replaced. The call also runs on `spawn_blocking`: the tools render, and a full export on the runtime's own thread would stall the `/ws` notifications the editor is waiting on | Hold one in `ServeState` (one cache, warm — and stale exactly when the editor is doing its job) |
| 2026-08-04 | *Implementation.* `the_phase_six_verbs_are_absent_rather_than_stubbed` was **replaced**, not extended | It asserted `marquee mcp` fails to parse, which was true only while §9.2 was unbuilt. A test written to pin a gap has to be replaced by the change that closes it — this is the second one this week, after §11's | Delete it (the verb then has no argument coverage at all) |

## Open Questions

1. **The `/data/config.json` BYOK panel (§9.1) is not built.** The draft panel is the half of §9 that needs a key, a provider choice and a network call from the editor — none of which the MCP half needs, and none of which can be exercised in a session with no key and no reviewer. The MCP server reaches the same document through the same `apply_patch`, so nothing is blocked on it.
2. **The Claude Skill (§9.3) is not written.** It is documentation plus a `render.sh` shim, and its `references/layouts.md` wants a rendered thumbnail per layout and pose — an asset-producing job better done once the template gallery (Phase 7) settles what the layouts are.
3. **`patch_scene` bypasses `serve`'s write lock.** The tools write through `FsSceneStore` directly, while `/api/scene` writes through `ServeState::save_scene`, which holds a mutex across the compare-and-write. Under `marquee serve`, an editor autosave and an MCP patch arriving together can therefore lose one of the two — the same shape Phase 2's review called critical for `/api/scene`, reachable again through a door that did not exist then. Not reachable from `marquee mcp` (a standalone process, no editor). The fix is to route the hosted tools through `ServeState` rather than the store, which changes what a tool is handed and wants a reviewer.
4. **`analyze_screenshot`'s accent detection is a histogram, not a UI-element detector.** §9.2 says "detected UI accent"; what it returns is the most saturated well-represented colour, which is the same answer for most app screenshots and an honest one for the rest.

## Components and layer assignments

| # | Component | Where | Layer |
|---|---|---|---|
| 1 | **Screenshot analysis** | `crates/marquee-render/src/analyze.rs` (new) | Infrastructure |
| 2 | **JSON-RPC + MCP framing** | `crates/marquee-cli/src/mcp/protocol.rs` (new) | Infrastructure (driver) |
| 3 | **The tool table** | `crates/marquee-cli/src/mcp/tools.rs` (new) | Application (driver) |
| 4 | **stdio transport** | `crates/marquee-cli/src/mcp/stdio.rs` (new) | Presentation |
| 5 | **`/mcp` streamable HTTP** | `crates/marquee-cli/src/serve/mcp.rs` (new) | Presentation |

Dependency direction: 4 and 5 both call 3, which calls 2 and `pipeline::Session`; 1 is a pure function in the renderer that 3 calls through the session's asset cache. Neither transport knows the other exists, and neither knows what a tool does.

## Constraints

Spec §2/§3 constraints apply in full — see [[image-marquee]] `## Constraints`. The two this phase is defined by:

- **§2: never a network call to render or export.** The MCP server is a *driver*, like `serve`: it reads and writes the project and answers a caller. It makes no outbound call of its own, and the one place this phase could have taken a network dependency (`draft_scene`) is resolved above so that it does not.
- **§9's own scope line: "no runtime role, no rendering role."** Every tool is a thin call onto stages that already exist. Nothing in `marquee-render` learned about MCP.

## Key Files

| Path | Role |
|---|---|
| `docs/spec.md` | Canonical requirement doc — §4.2, §9, §12 |
| `.lattice/context/assist.md` | This context anchor doc |

### Written this phase

| Path | Component | Layer |
|---|---|---|
| `crates/marquee-render/src/analyze.rs` | ① dominant colours, luminance, accent — a pure function over a decoded `Bitmap` | Infrastructure |
| `crates/marquee-cli/src/mcp/protocol.rs` | ② JSON-RPC framing, MCP error codes, the tool-result shape | Infrastructure (driver) |
| `crates/marquee-cli/src/mcp/tools.rs` | ③ §9.2's ten tools over `pipeline::Session`, plus RFC 4648 base64 | Application (driver) |
| `crates/marquee-cli/src/mcp/mod.rs` | ③ `Server` — `initialize`, `tools/list`, `tools/call`, and the notification rule | Application (driver) |
| `crates/marquee-cli/src/mcp/stdio.rs` | ④ the line loop, testable over any reader and writer | Presentation |
| `crates/marquee-cli/src/serve/mcp.rs` | ⑤ `/mcp`, on `spawn_blocking`, completing §4.2's route table | Presentation |
| `crates/marquee-scene/src/patch.rs` | the lock restore, beyond the plan — see the Decisions Log | Domain |

## Verification

- **Suite**: 643 → 688 Rust green (45 new), clippy back to the three pre-existing `marquee-scene` warnings.
- **Cross-component**: the tools drive a real project end to end — draft, validate, patch under a lock, preview, full render — because every unit test above them uses an empty directory, and a defect between two tools can only show where they compose. The lock defect above is what that test found.
- **Trust boundary**: `/mcp` is a second unauthenticated write surface on the `serve` binary, so containment was proven rather than assumed — `draft_scene` with `../escaped.json` and `analyze_screenshot` with `../../secrets.png` are both refused, through the same `resolve_in_root` choke point `/api/*` uses.
- **The real binary**: `marquee mcp` driven with a three-message handshake writes exactly two lines, both parseable JSON-RPC, nothing on stderr, exit 0. stdout purity is the one property no unit test can prove, because the thing that would break it is a `println!` somewhere in the pipeline.
