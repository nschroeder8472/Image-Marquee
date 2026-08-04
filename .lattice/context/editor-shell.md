---
feature: editor-shell
requirement_doc: docs/spec.md
created: 2026-07-29
status: approved
---

# Editor Shell (Phase 2)

> Phase 2 — wasm-bindgen boundary, asset content-hash upload, dedicated preview worker, Svelte 5 shell with filmstrip and drag-drop, `axum serve` with COOP/COEP. Exit criteria per spec §12: "a working tool for someone willing to accept defaults."

Sibling design: [[image-marquee]] — Phase 1 (Core) plus the complete §7 schema, approved 2026-07-29. **Its Level 4 contracts are the interface this phase implements.** Ports `AssetSource`, `FontProvider`, `SceneStore`, `OutputSink`, and the `Resolver` → `layout` → `frame_view` → `raster` → `encode` pipeline are fixed inputs here, not open design questions.

## Decisions Log

<!-- Add new at bottom. Never remove. -->

| Date | Decision | Reasoning | Alternatives Considered |
|------|----------|-----------|------------------------|
| 2026-07-29 | Preview pixels never cross to the main thread: the worker owns an `OffscreenCanvas` per visible surface via `transferControlToOffscreen`, transferred once at startup | Fastest path to the 60 fps bar — no per-frame transfer and no main-thread paint work at all. Export is unaffected because it returns PNG bytes rather than pixels, so the two paths do not conflict. Consequence: the worker also owns surface sizing, so device-class and frame-count changes need an explicit `resizeSurface` message | Transfer finished pixel buffers back as transferable `ArrayBuffer`s (§3.3's literal wording, uniform return shape for preview and export — but a transfer plus a main-thread `putImageData` on every frame) |
| 2026-07-29 | Autosave/watcher race resolved by: server as sole writer, ETag revision = `blake3` of file bytes, `If-Match` on PUT with 409 on mismatch, watcher echo-suppression by content hash, atomic temp+rename write, parse-fail retry | Hash-based echo suppression is robust against debounce timing and against editors that write twice; timestamp comparison is not. Atomic rename stops the watcher observing a partial file. The retry covers truncate-then-write editors that momentarily leave the file empty | Timestamp-based echo suppression (fragile under debounce); editor-authoritative writes with no revision check (silently clobbers external edits); server lock held while the editor has the file open (breaks capability 4's premise that an external editor is first-class) |
| 2026-07-29 | Conflict (409, or external change while dirty) prompts the user to reload or overwrite, showing both revisions | Phase 2 has no undo (§12 places it in Phase 3), so silently discarding either side is unrecoverable. The same surface is what the Phase 3 drawer will need anyway | Disk always wins with a toast (cheapest, but silent data loss with no undo to recover from); memory always wins (destroys work from the external editor, which capability 4 makes this phase's primary editing surface) |
| 2026-07-29 | PNG encoding for export happens inside WASM via Phase 1's `encode::png`, never `canvas.toBlob` | A canvas encode produces a different file than the CLI's, failing capability 5's byte-identical criterion, and bypasses the alpha-flatten and sRGB guarantees §5.5 requires | `canvas.toBlob('image/png')` (no WASM encode path needed, but output diverges from the CLI and drops compliance guarantees) |
| 2026-07-29 | Preview coalescing: at most one in-flight request plus one pending, new requests replace pending (latest-wins, never queue). Dirty tracking is frame-level | A running WASM call cannot be preempted — no threads, no cancellation — so responsiveness must come from bounding work per call rather than interrupting. Frame-level granularity is what a filmstrip-only edit surface can actually exploit; §8.6's within-frame regions wait for the inspector | Queue all requests (unbounded lag under drag); debounce input instead of coalescing (adds latency to every edit); within-frame dirty regions now (no Phase 2 edit surface produces sub-frame changes) |
| 2026-07-29 | `/api/assets` returns `{ path, size, hash }` — hashes, not bytes; the server computes `blake3` with the same function `AssetId` uses | Lets a reload fetch only what the worker does not already have, which is what makes §8.6's upload-once real across sessions rather than only within one | Return bytes for every asset on project load (re-ships every screenshot on refresh); have the client hash bytes it has already fetched (requires fetching first, defeating the purpose) |
| 2026-07-29 | Raw JSON drawer (§8.1) deferred to Phase 3; the external-file watcher is Phase 2's editing path | §12 scopes Phase 2 to shell + drag-drop + preview + filmstrip and puts editing controls in Phase 3. §8.5's autosave-plus-watch already makes an external editor a first-class editing surface, so the drawer is not needed to make Phase 2 usable. The drawer also wants undo/redo beside it, which §12 places in Phase 3 — shipping it earlier means an unrecoverable bad paste | Drawer ships in Phase 2 with bidirectional sync (drags undo/redo into Phase 2 with it); read-only drawer in Phase 2 (cheap and useful, but adds a surface with no editing payoff) |
| 2026-07-29 | `HostError` is reserved for host-level misuse (malformed request, unknown surface id, poisoned state); scene problems always return `Ok` with diagnostics | Constraint #13 requires degrade-don't-refuse, and Phase 2's whole editing path is an external file that is briefly invalid mid-write. If a bad scene came back as `Err`, the preview would blank instead of showing the last good frame plus a diagnostic | Return `Err` for any scene that fails validation (simpler branch, but the preview goes blank every time the watched file is momentarily inconsistent) |
| 2026-07-29 | `PutSceneResult` is a discriminated union with a `conflict` variant, not a thrown error | A 409 is an expected outcome of normal use — the conflict prompt is a feature. Routing it through the failure channel invites a `catch` that swallows it | Throw on non-2xx and catch 409 specifically (conflict handling ends up in an error path, easy to lose in a refactor) |
| 2026-07-29 | `serve` binds `127.0.0.1` by default; `--host` required to expose, with a printed warning. `resolve_in_root` is the single path-validation choke point | `/api/*` is an unauthenticated read/write filesystem API and the spec rules out accounts, so scope plus loopback binding is the entire protection. `POST /api/asset` and `POST /api/export` turn a path-validation mistake into arbitrary file write | Bind `0.0.0.0` by default for homelab convenience (exposes write access to the project directory to the whole network); per-handler path validation (a second join is the bug) |
| 2026-07-29 | Generated TS types are checked in and CI-verified to regenerate as a no-op | Without the check, the generated file becomes hand-maintained the first time someone patches it directly — recreating the parallel implementation the TS/Rust boundary rule forbids | Generate at build time without checking in (worse editor/IDE experience, and no guard against local edits); hand-write the types (drift on every schema change) |
| 2026-07-29 | No domain model in TypeScript. TS types are generated from `schemars` output; TS may make structural edits (array ops, key set/delete) but never derives values — defaults cascade, token resolution, preset expansion, `autoFit`, and all validation cross into WASM | Two implementations of resolution would drift, and the drift would surface as preview-vs-export pixel differences — precisely the failure §3.1 chose Rust to eliminate. Same reasoning §2.3 uses to refuse a parallel API for the AI | Hand-written TS interfaces mirroring the schema (drift on every schema change); TS-side fast-path resolution for preview responsiveness (a second implementation by another name) |
| 2026-07-29 | Bundled fonts: main thread reads `theme.fallbacks`, fetches those faces from `/api/fonts`, and uploads bytes into each worker instance | Keeps one explicit decision point for what the font set *is*, which is what makes determinism auditable, and matches the `FontProvider` port's "host supplies bytes" shape. HTTP cache dedupes across reloads; §3.3 already accepts per-worker font copies | Embed fonts in the wasm module via `include_bytes!` (Noto Color Emoji alone is ~10 MB, and `/data/fonts` + `marquee fonts add` would still need a second delivery path); each worker fetches `/api/fonts` itself (less transfer, but distributes the font-set decision across N workers) |
| 2026-07-29 | axum server is a module in `marquee-cli` (`marquee-cli::serve`), not its own crate | One caller, one implementation, and §4.1 makes it the same binary either way — a crate boundary buys nothing yet. Extract in Phase 6 if `/mcp` and the stdio `mcp` verb genuinely need shared handlers | Separate `marquee-server` crate now (anticipates Phase 6 and keeps axum/tower/notify out of the CLI module tree, but adds a boundary with one consumer) |
| 2026-07-29 | Phase 2 exports sequentially at 1× in a single worker; the worker pool stays in Phase 5 | Makes "a working tool" literally true — compliant PNGs without leaving the browser — while reusing `raster` + `encode` with zero pool orchestration. Phase 5 then adds parallelism to a path that already exists rather than building the path and the parallelism together | No browser export, CLI only (smallest scope, but the browser tool cannot finish the job it was opened for); full worker-pool export now (pulls Phase 5's hardest work forward, and the pool has no second consumer until localization exists) |
| 2026-07-29 | Design approved at Level 4. Status set to `approved` — ready for implementation. Requirement-spec drift check complete; 6 overrides and 2 scope notes written to `docs/spec.md` `## Links` | L1–L4 all persisted, every L3 flow maps to at least one contract, and no Phase 1 contract needed changing to support this phase | — |
| 2026-07-31 | **Amended by the Phase 3 design** ([[inspector]]), per that doc's constraint #5. `PreviewResponse` gains `bounds` and `computed`; `MarqueeSession` gains `expand_at` + `ExpandResponse` | The inspector hit-tests, snaps and draws handles on the main thread, which owns no bitmap and no layout — and computing any of it in TS is the parallel implementation the L2 boundary rule forbids. Riding both maps back on a response the editor already awaits costs no extra round-trip, and is what lets §8.2 expansion-on-touch start a drag without an async stall | A `hit_test(point)` round-trip per mousemove (queues behind an unpreemptable render call — the coalescing that protects 60 fps is what makes it arrive late) |
| 2026-08-01 | *Implementation, components 1–3.* `emit-schema` publishes two roots: bare is `Scene::json_schema()` for `/api/schema`, `--bundle` adds `Diagnostic`, `Rect`, `ConcreteValue` and `Provenance` under one `$defs` for the generated TypeScript | L4 requires `Diagnostic` in `generated.ts`, and it is not reachable from `Scene`'s schema. Compiling the roots separately emits the definitions they share (`JsonPointer`, `SizePx`) twice and TypeScript rejects the redeclaration. The wrapper is generation-only — the published route is unchanged | Hand-write `Diagnostic` in TS (the parallel implementation the L2 boundary rule forbids); a second generated file per root (duplicate definitions, or a hand-maintained exclusion list to avoid them) |
| 2026-08-01 | *Implementation.* The type generator rewrites `{ $ref, description }` to `{ description, allOf: [{ $ref }] }` before compiling | `schemars` puts a field's doc comment beside its `$ref`. `json-schema-to-typescript` cannot name a node carrying keywords the definition lacks, so it cloned whole interfaces as `FrameSpec1`, `Inset1`, `Inset2`. Moving the reference under `allOf` keeps the doc as JSDoc and reuses the named type | Delete the Rust doc comments the generator trips on (the tail wagging the dog); accept the numbered clones (three duplicated interfaces, and `FrameSpec1` is the canonical one — the confusing half) |
| 2026-08-01 | *Implementation, component 2.* `MarqueeSession` splits into a plain-Rust `MarqueeCore` and a `cfg(target_arch = "wasm32")` shim plus surface registry | Only moving finished pixels into an `OffscreenCanvas` genuinely needs a browser. Keeping every decision in plain Rust means the driver is covered by `cargo test` in about two seconds, instead of by a headless-browser suite that would be the only place its behaviour was ever checked | One `#[wasm_bindgen]` type with `wasm-bindgen-test` coverage (matches L4's shape literally, but every assertion needs a browser and the fast feedback loop is gone) |
| 2026-08-01 | *Implementation, component 2–3.* **Contract addition:** `MarqueeSession::put_strings(locale, json)` and `GET /api/strings/{locale}`; the main thread uploads a table per locale at cold start | L4 gave the browser no source for `strings/{locale}.json`, so every `key` caption resolved to nothing in the preview and to text in the CLI — capability 5's byte-identical criterion held only for projects with no string table. Additive: no existing signature edited, no Phase 1 contract touched | Empty table plus a diagnostic naming the gap (inside the approved L4, but localized projects preview wrong until Phase 5); empty table in silence (the same wrongness with nothing saying why) |
| 2026-08-01 | *Implementation, component 2.* `expand_at` reports failure as `HostError`, unlike every other call, which degrades with diagnostics | L4's `ExpandResponse` carries no diagnostics and the call produces one value or none. A drag about to start cannot proceed on a partial answer, and a path the document does not have is the host asking wrongly — the same reasoning that makes `MalformedJson` stop the parse rather than degrade | Widen `ExpandResponse` with a diagnostics vector (edits an approved contract so a caller can read complaints it cannot act on) |
| 2026-08-01 | *Implementation, component 2.* `HostErrorKind` is `MalformedRequest \| UnknownSurface \| SurfaceUnavailable`; L4's third case was "poisoned state" | §3.3's model is N independent single-threaded instances, so there is no lock to poison. The case that does exist is the browser refusing a canvas context or an `ImageData` failing to construct — the host's half of the boundary failing | Keep a `PoisonedState` variant for fidelity to L4 (a code nothing can ever raise, which reads as a case someone forgot to handle) |
| 2026-08-01 | *Implementation, component 2.* `put_asset` verifies the host's claimed hash against `AssetId::of(bytes)` and refuses a mismatch | That hash is what `has_asset` answers against, so a wrong one makes every later frame draw a screenshot the server never sent, with nothing to see. One blake3 pass over bytes that just crossed the boundary | Trust the host (the browser is not an attacker, but it is a second implementation of a hash, and a mismatch would be invisible) |
| 2026-08-01 | *Implementation, Phase 1 additions.* `AssetCache::forget(&AssetRef)`, `AssetId::from_hex`, `MAX_ENCODED_BYTES` made public; `font_request` moved `marquee-cli::pipeline` → `marquee-render::ports`, and `provision` extracted out of `FsFontProvider` | `forget` fixes a reachable defect: the asset memo is keyed by path, so Flow J dropping a *different* file on a slot that already had one kept rendering the old screenshot's size and pixels. The two font moves put §6.3's rules in one place — two copies is two things to keep in step with constraint #2's byte-identical promise, and the document walk was the half that decays as the schema grows | Rebuild the whole `AssetCache` on any upload (correct, but drops every decoded bitmap on each of N drops during a cold start); copy the font rules into the WASM driver (drift between the targets, in the one area constraint #2 is about) |
| 2026-08-01 | *Implementation, component 3.* A face id is the file name in `fonts/`; the bundled face is `bundled:noto-sans-regular` | `GET /api/fonts/{face_id}` has to reconstruct a path, and `put_font(face_id, …)` has to agree with it. A colon cannot appear in a Windows file name, so the two vocabularies cannot collide | A generated index mapping opaque ids to files (a second source of truth, stale the moment someone drops a file in); the family name as the id (two weights of one family collide) |
| 2026-08-03 | **Phase 5 amendment** ([[scale]]). `createExportPool` in `render/pool.ts` becomes the export entry point — N workers of the same `worker/preview.ts` module, fed one whole frame at a time, PNG bytes returned as transferable buffers. `RenderSession.exportAll` **stays** as the single-worker path and the fallback when `Worker` construction fails | §3.3's pool extending a path that already exists is why Phase 2 shipped the sequential version deliberately. `exportAll` survives because it is the tested path and the only thing that works where `Worker` does not — a pool handling `size === 1` as an ordinary case would be one path but no fallback | Delete `exportAll` and let the pool cover `size === 1` (one path, one set of tests, no drift — and no export at all when `Worker` construction fails) |
| 2026-08-03 | **Phase 5 amendment.** **Contract additions:** `MarqueeSession::set_asset_budget(bytes)` and the worker's `setAssetBudget` message; the preview worker is never in the pool | N instances each warm with every asset, and a screenshot decodes to ~15 MiB whatever it compressed to — measured at 4.2 GiB for eight workers with a full CJK set, against §3.3's estimate of "a few hundred MB" (since corrected in `docs/spec.md`). Only the host knows N, so the budget is set from outside; it bounds what is *kept* between renders and never what a render produces, so constraint #3 is untouched | Bound the cache inside `marquee-render` (the renderer guessing at a number only the host can know); leave it unbounded and cap N harder (fewer workers on every machine to survive the worst project) |
| 2026-08-03 | **Phase 5 amendment.** `RegistryFonts` holds uploaded faces in **upload order** rather than sorted by face id | `FontSet::first` reads position 0, and the bundled emoji face's id sorts *ahead* of the bundled sans — so an id-sorted registry gave the browser an emoji font as its default face while the CLI used Noto Sans. Upload order is deterministic because `/api/fonts` answers in the native driver's own load order and both upload paths walk that list in order, which makes the native listing the single rule both targets follow | Sort with a key mirroring the CLI's order (the same rule written twice, in two crates, decaying apart); an explicit ordinal on `put` (widens the protocol to state what call order already says) |
| 2026-08-01 | *Implementation, component 3.* `POST /api/asset` takes an extension allowlist and both write routes cap the body at the renderer's `MAX_ENCODED_BYTES` | The framework's 2 MB default would have rejected the store screenshots this route exists to accept, and no limit at all leaves an unauthenticated write API unbounded. Sharing the renderer's ceiling means the server refuses exactly what the decoder would, rather than accepting bytes that fail two layers later | Cap at the framework default (rejects real screenshots); no allowlist (an unauthenticated route that writes arbitrary file types into the project) |
| 2026-08-01 | *Implementation, component 3.* `GET /api/strings/{locale}` answers `{}` for a project with no `strings/`; `POST /api/export` reads the naming scheme from the document rather than the request | A single-locale project has no `strings/` at all, and a client that must branch on 404 to learn something normal carries a bug waiting. The naming scheme decides a directory layout, so a client that could name its own could write outside the `out/` shape the CLI produces | 404 for an absent table (client-side branching on the normal case); `naming` as a query parameter (saves reading the document, hands a write-path decision to the caller) |
| 2026-08-01 | *Implementation, component 2.* `RegistryFonts` skips its built-in copy of the bundled face when an upload carries the same bytes | The cold start reads `theme.fallbacks` and fetches each face from `/api/fonts`, which serves the bundled face like any other — so the ordinary path uploads a face the driver already holds. Two copies give the browser a `FontSet` the native build does not have, in the one area constraint #2 is about. Deduping on content needs no id vocabulary shared across the crate boundary | Have the host know not to upload it (a rule in the client that the driver cannot enforce); dedupe by face id (`marquee-wasm` would have to learn `serve`'s naming scheme) |
| 2026-08-01 | *Verification.* `npm run check:identity` renders `docs/examples/spec-section-7.json` through both targets and compares the PNGs byte for byte, driving the WASM half through `serve`'s real routes | §2.7 and constraint #2 rest on a claim nothing else in the repository could test, because nothing else runs both targets. Going through `/api/assets` and `/api/asset/{path}` exercises Flow H and Flow L rather than a shortcut only the harness would take. **Result: all three frames identical** | Trust that one renderer crate implies one output (the assumption the check exists to retire); a golden-image test per target (two sets of goldens, and a difference between them reads as a stale file rather than a defect) |
| 2026-08-01 | *Implementation, component 3.* With no `editor/dist`, `serve` starts and answers 503 with the build commands | A Rust-only checkout is the repository's normal state until component 7, and a server that refuses to start until a JavaScript bundle exists is a worse failure than a page naming the command | Refuse to start without a bundle (blocks every API consumer on a UI that is not the point of the API); serve a bare 404 (the same dead end with no explanation) |

| 2026-08-02 | *Implementation, component 4.* The Scene Store lets `deleteFrame` empty the document, and `startAutosave` is a sibling function rather than a method on the approved interface | "A scene needs at least one frame" is a domain rule the renderer enforces and reports; guarding it in TypeScript would be the parallel implementation the L2 boundary rule forbids, and disabling the control is the UI's business. L2 assigns the debounce trigger to this component but L4's `SceneStore` has no method for it — a function beside it satisfies L2 without widening an approved contract | Refuse the last delete in the store (a domain rule in TS, in the one place the design says there are none); add `scheduleSave()` to `SceneStore` (edits an approved interface for timing that has no business in a document model) |
| 2026-08-02 | *Implementation, component 5.* `watchScene` reconnects with doubling backoff to a 10 s ceiling, and never gives up | L4 specifies only `watchScene(fn): Unsubscribe`. A socket that dies quietly is how capability 4 fails invisibly — the file stays the source of truth and the editor simply stops hearing about it, with nothing on screen to say so. The thing on the other end is a local process the user restarts, so retrying forever is the correct shape | Reconnect a fixed number of times then stop (the failure is silent again, just later); leave reconnection to the UI (every consumer would need the same loop, and the bridge is the only component that knows the socket dropped) |
| 2026-08-02 | *Implementation, component 6.* **Contract addition:** `ExportResponse` gains `slug`, the frame's resolved caption, and the worker forwards it on `exportPng` | The CLI names exports after the resolved caption (§10's fastlane layout). Only the renderer knows it — the text may come from a string table or cascade from `defaults` — so working it out in TypeScript would be the derivation the boundary rule forbids, and having `serve` guess would be a third implementation of resolution in the place with the least information. Without it a browser export writes different file names from the CLI for the same document | Export sequentially as `{n}.png` (valid, but the same document gets two naming schemes depending on which tool ran); derive the caption in TS from `frames[i].caption.text` (wrong whenever a string table or a cascade is involved, and silently so) |
| 2026-08-02 | *Implementation, component 6.* `previewPainted` carries `bounds` and `computed` from the first build, though nothing in Phase 2 reads them | The Phase 3 amendment already put them on `PreviewResponse`, and the worker holds them either way. Carrying them now means Phase 3 changes no message shape; the cost is a structured clone of a few dozen small objects per preview, against a render that costs milliseconds | Add them to the message in Phase 3 (a protocol change in the phase that is supposed to be TypeScript-only, for a saving too small to measure) |
| 2026-08-02 | *Implementation, component 6.* The Render Session holds diagnostics per sequence number so `exportAll` reports what its own renders found | Diagnostics arrive on their own message ahead of the PNG, and forwarding them only to listeners left the summary empty — an export of a set full of missing screenshots would have reported a clean run. The summary is what tells someone their set is not submittable | Attach diagnostics to the `exportPng` message instead (merges two message shapes L4 keeps separate, and the preview path would still need the standalone one) |
| 2026-08-02 | *Implementation, component 7.* The Shell UI splits in two: `lib/app/` holds the shell's state and every mutation that changes it, `lib/ui/` holds markup that reads those fields and calls those methods. L2 assigned one component to `editor/src/lib/ui` | Boot order, dirty-frame accumulation and the conflict rules are the interesting parts of this component and none of them are markup. In `.svelte` files they would only be reachable by mounting components; in a `.svelte.ts` module they are 34 unit tests that run in 20 ms. The layer assignment is unchanged — both halves are presentation | Keep everything in `.svelte` files per the L2 table (matches the approved layout, but puts the conflict rules somewhere only a mounted component can reach); put the state in `lib/scene` beside the store (it is shell state, not document state, and the store's rule is that it makes structural edits only) |
| 2026-08-02 | *Implementation, component 7.* **Contract addition:** `MarqueeSession::release_surface(id)`, `ToWorker::releaseSurface`, `RenderSession::releaseSurface`. `RenderSession::init` and the worker-ready handshake are removed | `transferControlToOffscreen` works once per element, so every frame deleted, duplicated or remounted arrives as a *new* canvas under a new id — with no release, the worker's registry and its pixel buffers grew for the life of the session. `init` went the other way: nothing called it, because surfaces arrive as slots mount and the worker already queues messages sent before its module is instantiated | Release surfaces on the next `init` message by diffing the id set (implicit, and the worker cannot tell "not registered yet" from "gone"); keep `init` for symmetry (a handshake with no caller is a comment claiming a path nobody takes) |

## Design: Level 1 -- Capabilities

Approved 2026-07-29.

| # | Capability | Success criterion |
|---|---|---|
| 1 | **Serve a project and see it.** `marquee serve ./my-app-screens` → editor loads in the browser, scene renders. No install step, no `file://`. | A scene that `marquee render` handles appears on screen, correct, from the same binary. |
| 2 | **Assemble a set by dropping files.** Drag screenshots onto filmstrip slots; reorder, duplicate, delete frames. | An empty project becomes an N-frame set without touching JSON. |
| 3 | **Preview that keeps up.** 0.25× render in a dedicated worker; the main thread never blocks on rendering. | Holds 60 fps while a value changes continuously (§3.2, §8.6). |
| 4 | **The scene file stays the source of truth.** Debounced autosave to `scene.json`; external edits hot-reload through `/ws`. | Editing `scene.json` in an external editor updates the preview without a refresh — **this is the Phase 2 editing path.** |
| 5 | **Export compliant PNGs from the browser.** Sequential 1× render, same pixels as the CLI. | Browser export and `marquee render` produce byte-identical files (§2.7). |

**Explicitly not in Phase 2:** property inspector, direct-manipulation gizmos, snapping, undo/redo, JSON drawer, preset expansion UI, AI panel, MCP, localization, worker pool, sheet view, 3D poses.

**Consequence of deferring the drawer:** capability 4 carries the entire editing story for this phase, which promotes external-edit handling from a convenience to load-bearing. Debounced autosave writing the same file a watcher is reading is a genuine race — resolved at Level 3, not with a `setTimeout`.

## Design: Level 2 -- Components

Approved 2026-07-29. Clean architecture. Nothing in `marquee-scene` or `marquee-render` changes — Phase 2 is drivers and a UI over contracts that already exist.

### New code, by target

```
crates/
  marquee-wasm/          NEW  cdylib, wasm-bindgen driver
  marquee-cli/serve/     NEW  axum: static + /api + /ws
editor/                  NEW  Svelte 5 + Vite + TS
  src/lib/scene/               scene store, generated types
  src/lib/render/              render session, worker client
  src/lib/bridge/              /api client, /ws subscription
  src/lib/ui/                  filmstrip, canvas, drop targets
  src/worker/preview.ts        owns one WASM instance
```

### Components

| # | Component | Where | Layer | Owns |
|---|---|---|---|---|
| 1 | **WASM Driver** | `crates/marquee-wasm` | Presentation (Rust) | wasm-bindgen exported surface; in-instance byte registry implementing `AssetSource` + `FontProvider`; composes the Phase 1 pipeline into one call. |
| 2 | **Serve** | `marquee-cli::serve` | Presentation (Rust) | axum: static bundle with COOP/COEP, `/api/*` file bridge, `/ws` watcher. **No rendering.** |
| 3 | **Render Session** | `editor/src/lib/render` | Application (TS) | Worker lifecycle, message protocol, request coalescing and cancellation (latest-wins for preview), asset upload dedupe by content hash, the export loop. The *only* thing that talks to WASM. |
| 4 | **Scene Store** | `editor/src/lib/scene` | Application (TS) | In-memory scene document, generated TS types, structural mutations for the filmstrip, dirty tracking, debounce trigger. |
| 5 | **Project Bridge** | `editor/src/lib/bridge` | Infrastructure (TS) | `/api` HTTP client (scene load/save, shot listing, asset bytes, export write) and `/ws` subscription. Where the autosave/watch race gets resolved. |
| 6 | **Shell UI** | `editor/src/lib/ui` | Presentation (TS) | Filmstrip rail, canvas view, drop targets, export control, diagnostics surface. |

### Topology

```
┌─────────────────── BROWSER, main thread ────────────────────┐
│  ⑥ Shell UI (Svelte)                                        │
│        │ user intent                                        │
│        ▼                                                    │
│  ④ Scene Store ──────dirty──────▶ ⑤ Project Bridge          │
│        │ scene JSON                      │  fetch / WS      │
│        ▼                                 │                  │
│  ③ Render Session                        │                  │
└────────│─────────────────────────────────│──────────────────┘
         │ postMessage: scene JSON,        │
         │ asset bytes (once, by hash)     │
         ▼ ◀── transferable ArrayBuffer    │
┌──────────────────────┐                   │
│ WORKER (dedicated)   │                   │
│  ① WASM Driver       │                   │
│     └─ marquee-render│                   │
│        marquee-scene │                   │
└──────────────────────┘                   │
                                           ▼
                         ┌─────────────────────────────────┐
                         │ ② Serve (axum, same binary)     │
                         │   /  /api/*  /ws   — no render   │
                         │   reads & writes /data          │
                         └─────────────────────────────────┘
```

### The TS/Rust boundary rule (DDD + architecture)

**There is no domain model in TypeScript.** TS gets types *generated* from `schemars` output — never hand-written, never a second implementation.

| TS may | TS may not |
|---|---|
| Structural edits: reorder/insert/delete array elements, set or delete a key | Cascade `defaults` into frames |
| Hold the document, track dirty state | Resolve `@tokens` or expand presets |
| Decide *when* to render | Compute `autoFit` sizes |
| Present diagnostics | Judge compliance, or validate at all |

Everything in the right column crosses into WASM. Same reason §2.3 refuses a parallel API for the AI: two implementations of resolution would drift, and the drift would surface as preview-vs-export pixel differences — the failure §3.1 chose Rust to eliminate.

### Challenged and cut

| Candidate | Verdict |
|---|---|
| `AssetRegistry` component | **Cut.** Content-hash dedupe is a property of the boundary crossing, so it belongs to the Render Session that owns that crossing. |
| `PreviewWorker` component | **Cut.** Not a third thing — the WASM Driver running inside a worker plus the Render Session's client half. |
| `ExportController` | **Cut.** Same pipeline at `scale: 1.0` looping frames; a second component would duplicate the session's coalescing and upload logic. |
| Separate TS validation layer | **Cut, emphatically.** Validation crosses to WASM. A TS validator would be the parallel implementation the whole stack exists to avoid. |
| Merging Scene Store into Project Bridge | **Rejected.** Document semantics vs. transport, and the bridge has two transports. Merging would put the autosave/watch race inside the document model. |

## Design: Level 3 -- Interactions

Approved 2026-07-29.

### Flow H -- cold start

```
marquee serve ./dir
  │ axum binds, serves SPA (COOP/COEP)
  ▼
SPA boot ──▶ GET /api/project        → { scenePath, devices, fontIndex }
         ──▶ GET /api/scene          → body + ETag: <blake3 of file bytes>
         ──▶ GET /api/assets         → [ { path, size, hash } ]   ← hashes, not bytes
  │
  ├─ Scene Store holds doc + revision
  ├─ Render Session spawns preview worker ──▶ worker instantiates WASM module
  │    └─ main transfers OffscreenCanvas control for each visible surface
  ├─ font set = theme.fallbacks ∪ theme.fonts
  │    └─ GET /api/fonts/{face} for each ──▶ putFont(faceId, bytes) per worker
  └─ asset refs in scene, minus hashes already uploaded
       └─ GET /api/asset/{path} ──▶ putAsset(hash, bytes)
  │
  ▼
renderPreview { sceneJson, scale: 0.25, frames: all } ──▶ first paint
```

`/api/assets` returns **hashes, not bytes** — a reload fetches only what the worker lacks, and the server computes `blake3` with the same function `AssetId` uses.

### Flow I -- the preview loop (the 60 fps requirement)

```
Scene Store mutation ─▶ version++ ─▶ Render Session marks frame(s) dirty
                                          │
                     ┌────────────────────┴─────────────────────┐
                     │  at most ONE in-flight + ONE pending     │
                     │  new request while in-flight → REPLACES  │
                     │  pending (latest-wins, never queues)     │
                     └────────────────────┬─────────────────────┘
                                          ▼
                            renderPreview { frames: dirty only }
```

A running WASM call cannot be preempted — no threads, no cancellation. Responsiveness comes from bounding work per call: 0.25× scale, visible frames only, **frame-level dirty tracking**. §8.6's within-frame dirty regions stay out of Phase 2; frame granularity is what a filmstrip-only edit surface can exploit.

### Flow J -- drop a screenshot on a frame slot

```
drop event → File.arrayBuffer()
  ├─▶ POST /api/asset  { path: shots/{locale}/{name} }  → server writes → { path, hash }
  ├─▶ Scene Store: frames[i].device.source = path        (structural edit — allowed in TS)
  ├─▶ Render Session: putAsset(hash, bytes)              (already in memory, no re-fetch)
  └─▶ mark frame i dirty → preview
```

File written **before** the scene references it, so `scene.json` on disk never points at something absent.

### Flow K -- autosave / external edit race

Server is the sole writer. Revision = `blake3` of file bytes, carried as an ETag.

```
AUTOSAVE (debounced)
  editor ──▶ PUT /api/scene   If-Match: <known revision>
                │
                ├─ match    → write temp + atomic rename → new revision → 200 + ETag
                │              server records "I wrote revision R"
                └─ mismatch → 409 + current body + revision

WATCHER (notify)
  file change → debounce ~80 ms → re-read → parse
                │
                ├─ parse fails      → wait, retry once   (truncate-then-write editors)
                ├─ hash == R I wrote → ECHO, suppress    ← the key move
                └─ else              → broadcast /ws { scene-changed, revision, body }

EDITOR receives scene-changed
  ├─ not dirty → adopt silently, re-render
  └─ dirty     → conflict prompt (same path as a 409)
```

Echo suppression by **content hash**, not timestamp — robust against debounce timing and against editors that write twice. **Atomic temp+rename** so the watcher never observes a partial file. **Parse-fail retry** because truncate-then-write editors momentarily produce an empty file.

### Flow L -- export (sequential, 1×)

```
for device in output.devices:
  for frame in 0..n:
     renderExport { sceneJson, device, locale, frame, scale: 1.0 }
        └─▶ worker: resolve → layout → frame_view → raster → encode::png
        ◀── PNG BYTES  (not pixels)
     POST /api/export { locale, device, index, slug } + bytes → out/…
  progress per frame
```

PNG encoding happens **inside WASM** via Phase 1's `encode::png`, never `canvas.toBlob` — a canvas encode produces a different file than the CLI's, failing capability 5, and would skip the alpha-flatten and sRGB guarantees §5.5 requires.

### Flow M -- diagnostics, free from Phase 1

Every render response carries the `Vec<Diagnostic>` the Phase 1 pipeline already produces. The session forwards them to the UI, which maps `path` → frame index for a filmstrip badge. §6.4's glyph-coverage badge works in Phase 2 with no new logic — a payoff of routing all validation through WASM.

### Worker message protocol (shapes; L4 formalizes)

| Direction | Message | Payload |
|---|---|---|
| → worker | `init` | compiled module reference + `OffscreenCanvas` per visible surface |
| → worker | `putFont` | `{ faceId, bytes }` transferable |
| → worker | `putAsset` | `{ hash, bytes }` transferable |
| → worker | `resizeSurface` | `{ surfaceId, w, h }` — device-class or frame-count change |
| → worker | `renderPreview` | `{ sceneJson, scale, frames[], deviceId, localeId, seq }` |
| → worker | `renderExport` | `{ sceneJson, deviceId, localeId, frame, seq }` |
| ← main | `previewPainted` | `{ seq }` — acknowledgment only; pixels never cross |
| ← main | `exportPng` | `{ seq, frame, bytes }` transferable |
| ← main | `diagnostics` | `{ seq, items[] }` |

All payloads are plain structures plus `ArrayBuffer`s — no framework types cross the boundary. `seq` lets the session discard responses to superseded requests.

**No domain events**, same as Phase 1. `/ws` is an infrastructure change notification, not a domain event; one aggregate, nothing to be eventually consistent with.

## Design: Level 4 -- Contracts

Approved 2026-07-29. Two languages, each authoritative for its half. **No new contracts in `marquee-scene` or `marquee-render`** — Phase 2 consumes the Phase 1 surface unchanged.

### `marquee-wasm` -- exported surface

```rust
#[wasm_bindgen]
pub struct MarqueeSession { /* byte registries, DeviceCatalog, FontSet cache, surfaces */ }

#[wasm_bindgen]
impl MarqueeSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self;

    // ---- asset registry: path/hash duality ----
    pub fn put_asset(&mut self, path: &str, hash: &str, bytes: Box<[u8]>);
    /// A path now points at bytes already held under `hash` (re-drop of a known file).
    pub fn map_asset(&mut self, path: &str, hash: &str);
    pub fn has_asset(&self, hash: &str) -> bool;

    // ---- font registry ----
    pub fn put_font(&mut self, face_id: &str, bytes: Box<[u8]>);
    pub fn has_font(&self, face_id: &str) -> bool;

    // ---- surfaces (worker owns them) ----
    pub fn register_surface(&mut self, surface_id: u32, canvas: OffscreenCanvas);
    pub fn resize_surface(&mut self, surface_id: u32, w: u32, h: u32);

    // ---- render ----
    /// Paints directly into registered surfaces. Pixels never leave the worker.
    pub fn render_preview(&mut self, req: PreviewRequest) -> Result<PreviewResponse, HostError>;
    /// Returns PNG bytes from `encode::png` — never a canvas encode.
    pub fn render_export(&mut self, req: ExportRequest) -> Result<ExportResponse, HostError>;

    pub fn validate(&mut self, scene_json: &str) -> ValidateResponse;
    pub fn schema(&self) -> String;      // parity with /api/schema

    /// Phase 3 addition ([[inspector]]). Fallback for paths layout never computed —
    /// the hot path reads `PreviewResponse.computed` instead.
    pub fn expand_at(&mut self, scene_json: &str, path: &str)
        -> Result<ExpandResponse, HostError>;
}

#[derive(Serialize)]   // Phase 3 addition
pub struct ExpandResponse { pub value: ConcreteValue, pub provenance: Provenance }

#[derive(Deserialize)] // via serde-wasm-bindgen
pub struct PreviewRequest {
    pub scene_json: String, pub scale: f32, pub frames: Vec<usize>,
    pub device: DeviceId, pub locale: LocaleId,
    pub surfaces: Vec<(usize, u32)>,     // frame index → surface id
    pub seq: u32,
}
#[derive(Serialize)]
pub struct PreviewResponse {
    pub seq: u32, pub painted: Vec<usize>, pub diagnostics: Vec<Diagnostic>,
    // Phase 3 additions ([[inspector]]): the main thread owns no bitmap and no layout,
    // so hit-testing, snapping and §8.2 expansion-on-touch all ride back on the
    // response the editor already awaits. `computed` costs no extra round-trip.
    pub bounds: BTreeMap<String, Rect>,
    pub computed: BTreeMap<String, ConcreteValue>,
}

#[derive(Deserialize)]
pub struct ExportRequest { pub scene_json: String, pub device: DeviceId,
                           pub locale: LocaleId, pub frame: usize, pub seq: u32 }
#[derive(Serialize)]
pub struct ExportResponse { pub seq: u32, pub frame: usize,
                            pub png: Vec<u8>, pub diagnostics: Vec<Diagnostic> }

#[derive(Serialize)]
pub struct ValidateResponse { pub diagnostics: Vec<Diagnostic> }

/// Host-level failure only — malformed request, unknown surface id, poisoned state.
/// Scene problems are NEVER HostError; they travel as Diagnostics (constraint #13).
#[derive(Serialize)]
pub struct HostError { pub kind: HostErrorKind, pub message: String }
```

`Err` means *the host called us wrong*. A broken scene always returns `Ok` with diagnostics, so a partially broken draft or mid-edit document still previews.

### `marquee-wasm` -- host-side port implementations

```rust
struct RegistryAssets {
    by_hash: BTreeMap<AssetId, Arc<[u8]>>,
    by_path: BTreeMap<AssetRef, AssetId>,
}
impl AssetSource for RegistryAssets {
    fn bytes(&self, r: &AssetRef) -> Outcome<Arc<[u8]>>;   // None + MissingAsset diagnostic
}

struct RegistryFonts { faces: BTreeMap<FaceId, Arc<[u8]>> }
impl FontProvider for RegistryFonts {
    fn load(&self, req: &FontRequest) -> Outcome<FontSet>;
    fn available(&self) -> Vec<FontFaceInfo>;
}
// Never queries the browser font stack — §6.2.
```

### `marquee-cli::serve` -- HTTP + WS contract

| Method | Path | Request | Response | Status |
|---|---|---|---|---|
| GET | `/` | — | SPA, `Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Embedder-Policy: require-corp` | 200 |
| GET | `/api/project` | — | `ProjectInfo { scene_path, devices, font_index }` | 200 |
| GET | `/api/schema` | — | JSON Schema from `Scene::json_schema()` | 200 |
| GET | `/api/scene` | — | body + `ETag: <blake3>` | 200 · 404 |
| PUT | `/api/scene` | body + `If-Match` | `{ revision }` \| current body + `ETag` | 200 · 409 · 428 |
| GET | `/api/assets` | — | `[ AssetEntry { path, size, hash } ]` | 200 |
| GET | `/api/asset/{*path}` | — | bytes + `ETag` | 200 · 404 · 403 |
| POST | `/api/asset?path=` | bytes | `AssetEntry` | 201 · 403 |
| GET | `/api/fonts` | — | `[ FontFaceEntry { face_id, family, weight, italic, size } ]` | 200 |
| GET | `/api/fonts/{face_id}` | — | font bytes, immutable cache | 200 · 404 |
| POST | `/api/export` | `OutputTarget` + bytes | — | 204 · 403 |
| GET | `/ws` | upgrade | `SceneChanged { revision, body }` | 101 |

```rust
pub struct ServeConfig {
    pub root: PathBuf,
    pub bind: SocketAddr,          // 127.0.0.1:8787 default
    pub watch_debounce: Duration,  // ~80 ms
}

/// Canonicalize `candidate` against `root`; reject anything that escapes it.
/// Applied to EVERY path-bearing request before touching the filesystem.
fn resolve_in_root(root: &Path, candidate: &str) -> Result<PathBuf, Forbidden>;

/// Temp file + atomic rename, so the watcher never observes a partial write.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<Revision>;
```

### `editor` -- generated types

```ts
// editor/src/lib/scene/generated.ts
// GENERATED FILE — do not edit.
// cargo run -p marquee-scene --bin emit-schema > schema.json
//   && json-schema-to-typescript schema.json > generated.ts
export type Scene = { /* … */ };
export type FrameSpec = { /* … */ };
export type Diagnostic = { /* … */ };
```

Checked in, and **CI verifies regeneration is a no-op** — see Constraints 14.

### `editor` -- Scene Store

```ts
export interface SceneStore {
  readonly scene: Readonly<Scene>;
  readonly revision: string;
  readonly dirty: boolean;
  subscribe(fn: (scene: Readonly<Scene>, dirtyFrames: ReadonlySet<number>) => void): Unsubscribe;

  // Structural edits only — no value derivation (L2 boundary rule).
  setFrameSource(index: number, path: string): void;
  reorderFrames(from: number, to: number): void;
  duplicateFrame(index: number): void;
  deleteFrame(index: number): void;

  adopt(scene: Scene, revision: string): void;   // external change, editor not dirty
  markSaved(revision: string): void;
}
```

### `editor` -- Render Session

```ts
export interface RenderSession {
  init(surfaces: SurfaceBinding[]): Promise<void>;
  ensureFonts(faces: FontFaceEntry[]): Promise<void>;
  ensureAssets(entries: AssetEntry[]): Promise<void>;
  resizeSurface(surfaceId: number, w: number, h: number): void;

  /// Fire-and-forget. Coalesced: one in-flight, one pending, latest wins.
  requestPreview(req: PreviewRequest): void;

  exportAll(req: ExportAllRequest,
            onProgress: (p: ExportProgress) => void): Promise<ExportSummary>;

  onDiagnostics(fn: (items: Diagnostic[]) => void): Unsubscribe;
  dispose(): void;
}

export interface SurfaceBinding { surfaceId: number; frame: number; canvas: HTMLCanvasElement }
export interface ExportProgress { device: string; frame: number; total: number }
export interface ExportSummary { written: number; diagnostics: Diagnostic[] }
```

### `editor` -- worker protocol

```ts
export type ToWorker =
  | { t: 'init'; surfaces: { surfaceId: number; canvas: OffscreenCanvas }[] }
  | { t: 'putFont';   faceId: string; bytes: ArrayBuffer }
  | { t: 'putAsset';  path: string; hash: string; bytes: ArrayBuffer }
  | { t: 'mapAsset';  path: string; hash: string }
  | { t: 'resizeSurface'; surfaceId: number; w: number; h: number }
  | { t: 'renderPreview'; req: PreviewRequest }
  | { t: 'renderExport';  req: ExportRequest };

export type FromWorker =
  | { t: 'ready' }
  | { t: 'previewPainted'; seq: number; painted: number[] }   // pixels never cross
  | { t: 'exportPng'; seq: number; frame: number; png: ArrayBuffer }
  | { t: 'diagnostics'; seq: number; items: Diagnostic[] }
  | { t: 'hostError'; kind: string; message: string };
```

### `editor` -- Project Bridge

```ts
export interface ProjectBridge {
  getProject(): Promise<ProjectInfo>;
  getScene(): Promise<{ scene: Scene; revision: string }>;
  putScene(scene: Scene, ifMatch: string): Promise<PutSceneResult>;
  listAssets(): Promise<AssetEntry[]>;
  getAssetBytes(path: string): Promise<ArrayBuffer>;
  postAsset(path: string, bytes: ArrayBuffer): Promise<AssetEntry>;
  listFonts(): Promise<FontFaceEntry[]>;
  getFontBytes(faceId: string): Promise<ArrayBuffer>;
  postExport(target: OutputTarget, bytes: ArrayBuffer): Promise<void>;
  watchScene(fn: (ev: SceneChanged) => void): Unsubscribe;
}

export type PutSceneResult =
  | { kind: 'saved';    revision: string }
  | { kind: 'conflict'; theirs: Scene; revision: string };   // → conflict prompt
```

`PutSceneResult` is a union rather than a thrown error: a 409 is an expected outcome of normal use, and the conflict prompt is a feature, so it must not arrive through the failure channel.

### Coverage check -- L3 flow → contract

| Flow | Contract |
|---|---|
| H | `getProject`, `getScene`, `listAssets`, `listFonts`, `getFontBytes`, `RenderSession.init`, `register_surface`, `put_font`, `put_asset` |
| I | `requestPreview`, `PreviewRequest`, `render_preview`, `previewPainted`, `SceneStore.subscribe` dirty frames |
| J | `postAsset`, `setFrameSource`, `put_asset`/`mapAsset` |
| K | `putScene` + `If-Match`, `PutSceneResult`, `watchScene`, `SceneChanged`, `write_atomic`, `adopt`, `markSaved` |
| L | `exportAll`, `render_export`, `ExportResponse.png`, `postExport` |
| M | `onDiagnostics`, `diagnostics` message, generated `Diagnostic` type |

## Design Summary

Approved 2026-07-29 at Level 4. Ready for implementation.

### Components and layer assignments

| Component | Where | Layer |
|---|---|---|
| WASM Driver | `crates/marquee-wasm` | Presentation (Rust) |
| Serve | `marquee-cli::serve` | Presentation (Rust) |
| Render Session | `editor/src/lib/render` | Application (TS) |
| Scene Store | `editor/src/lib/scene` | Application (TS) |
| Project Bridge | `editor/src/lib/bridge` | Infrastructure (TS) |
| Shell UI | `editor/src/lib/ui` | Presentation (TS) |

### Key contracts and interfaces

- **WASM**: `MarqueeSession` — `put_asset`/`map_asset`/`has_asset`, `put_font`, `register_surface`/`resize_surface`, `render_preview`, `render_export`, `validate`, `schema`
- **HTTP**: 12 routes; `ETag`/`If-Match` on `/api/scene`; `/ws` broadcasts `SceneChanged`
- **TS**: `SceneStore` (structural edits only), `RenderSession` (sole WASM caller), `ProjectBridge` (two transports), `ToWorker`/`FromWorker` discriminated unions
- **Types**: generated from `schemars`, checked in, CI-verified no-op

### Architectural constraints

- No domain model in TypeScript — all derivation and validation crosses into WASM
- Render Session is the only component that talks to the worker
- Preview pixels never leave the worker; export returns PNG bytes from `encode::png`
- Server does no rendering; it reads, writes, and watches files
- `resolve_in_root` is a single choke point for every path-bearing request
- Phase 1 L4 contracts consumed unchanged

### Domain model decisions

No new domain model. `Scene` remains the sole aggregate, owned by `marquee-scene`; TS holds a generated structural mirror with no behavior. **No domain events** — `/ws` is an infrastructure change notification.

### Open questions resolved during design

- *Drawer in Phase 2?* → No. The file watcher makes an external editor the Phase 2 editing path.
- *Export in Phase 2?* → Yes, sequential 1×, single worker. The pool stays in Phase 5. *(Landed 2026-08-03 as `pool.ts`; `exportAll` kept as the single-worker fallback — see the Phase 5 amendments above.)*
- *How do fonts reach the browser?* → Main thread fetches `/api/fonts` and uploads bytes per worker; one explicit decision point for what the font set is.
- *Server crate or module?* → Module in `marquee-cli` until Phase 6 proves sharing is needed.
- *How do preview pixels reach the screen?* → They don't. The worker owns the canvas.
- *Autosave vs. external edit?* → ETag revisions, `If-Match`, hash-based echo suppression, atomic rename, conflict prompt.

Spec §13's open questions are unaffected by this phase; §13.1 (inspector generation) is the gate for Phase 3, not this one.

### Requirement spec drift check

Completed 2026-07-29 against `docs/spec.md`. Six overrides plus two scope reassignments written to that document's `## Links` section.

## Open Questions

None. §13.1 (inspector generation) gates Phase 3 and is recorded in [[image-marquee]].

**Resolved 2026-08-01 — is a WASM-rendered PNG byte-identical to the CLI's?** Yes, measured. `npm run check:identity` renders the §7 example on both targets and compares: all three frames match exactly (477 496 / 340 070 / 79 913 bytes). The concern was real — `tiny-skia`'s `simd` feature compiles differently for `wasm32` than for `x86-64` — and the answer is that it does not move a pixel. The check is kept rather than retired, because it is the only thing in the repository that runs both targets.

## Constraints

Spec §2/§3 constraints apply in full — see [[image-marquee]] `## Constraints` for all 14. The ones this phase touches directly, plus what the approved Phase 1 design adds:

1. **Render on the client** (§2.2). The server hosts files and gets out of the way. `serve` does **no rendering**.
2. **Byte-identical output across targets** (§2.7). The WASM build and the native CLI must produce the same PNG from the same scene. Anything the browser could do differently — image decode, font resolution, float width — stays inside the crate.
3. **System fonts disabled on both targets** (§6.2). The WASM boundary never queries the browser font stack.
4. **Stable Rust toolchain** (§3.3). Worker pool of N independent WASM instances, each owning its own module and memory. No `SharedArrayBuffer`, no `wasm-bindgen-rayon`, no nightly, no `-Z build-std`.
5. **COOP/COEP headers set from day one** (§3.3), even though unused — free once the server is mandatory, and keeps the rayon door open as a dependency change rather than a re-architecture.
6. **Finished pixel buffers transfer back as transferable `ArrayBuffer`s** (§3.3) — zero-copy, no shared memory.
7. **The preview path runs in its own dedicated worker regardless** (§3.3), so slider drags never touch the main thread. Preview renders at 0.25× (~1650×717) and must hold 60 fps (§3.2, §8.6).
8. **Asset bitmaps upload once, cached by content hash** (§8.6) — but as *encoded bytes*, per the Phase 1 design override recorded in `docs/spec.md` `## Links`. Host-side decode would break constraint 2.
9. **Scene state lives in TypeScript** (§8.6). The renderer is a pure function; undo/redo, inspector bindings, and the JSON drawer live in TS naturally.
10. **No `file://`** (§4.4). The app is served, always.
11. **The Phase 1 L4 contracts are binding.** Deviation requires a decision entry here *and* an update to [[image-marquee]] — the two docs must not disagree about a port signature.
12. **`serve` binds `127.0.0.1` by default.** `/api/*` is an unauthenticated read/write filesystem API and the spec rules out an account system, so scope plus loopback binding *is* the protection. Binding to `0.0.0.0` requires an explicit `--host` flag and must print a warning.
13. **`resolve_in_root` is the single choke point for every path-bearing request.** Canonicalize against the project root; reject absolute paths, `..` traversal, and symlinks whose target escapes the root. A second hand-rolled path join anywhere in the handlers is the bug — `POST /api/asset` and `POST /api/export` are where a mistake becomes arbitrary file write, so traversal cases get their own tests, not just the happy path.
14. **Generated TS types are CI-verified as a no-op.** Regenerating from `schemars` must produce no diff. Without the check, generated-from-Rust silently becomes hand-maintained-in-TS the first time someone patches `generated.ts` directly — which is the parallel implementation the L2 boundary rule exists to forbid.

## Key Files

| Path | Role |
|---|---|
| `docs/spec.md` | Canonical requirement doc |
| `.lattice/context/image-marquee.md` | Phase 1 blueprint — approved contracts this phase implements |
| `.lattice/context/editor-shell.md` | This context anchor doc |

Built (components 1–3, 2026-08-01):

| Path | Role |
|---|---|
| `crates/marquee-scene/src/bin/emit-schema.rs` | The published schema, and the TypeScript generation bundle |
| `crates/marquee-wasm/src/session.rs` | `MarqueeCore` — every decision the driver makes, plain Rust |
| `crates/marquee-wasm/src/registry.rs` | `RegistryAssets` + `RegistryFonts`, the two host-side ports |
| `crates/marquee-wasm/src/protocol.rs` | Requests, responses, `HostError` |
| `crates/marquee-wasm/src/shim.rs` | `#[wasm_bindgen] MarqueeSession` — conversion and nothing else |
| `crates/marquee-wasm/src/surfaces.rs` | `OffscreenCanvas` registry; the only code that needs a browser |
| `crates/marquee-cli/src/serve/mod.rs` | Router, COOP/COEP, body limits, the SPA fallback |
| `crates/marquee-cli/src/serve/state.rs` | Revisions, `write_atomic`, the sole-writer record |
| `crates/marquee-cli/src/serve/api.rs` | The `/api` handlers — every one a trust boundary |
| `crates/marquee-cli/src/serve/watch.rs` | The watcher, echo suppression, and `/ws` |
| `crates/marquee-cli/src/verbs/host.rs` | `marquee serve`, and the only async runtime in the binary |
| `editor/scripts/generate-types.mjs` | Regenerates `generated.ts`; `--check` is constraint #14 |
| `editor/scripts/byte-identity.mjs` | Capability 5: the same scene through both targets, compared byte for byte |
| `editor/scripts/lib/png.mjs` | A PNG writer for the harness's fixtures — Node has `zlib` and no encoder |
| `editor/src/lib/scene/generated.ts` | Types generated from `schemars`; CI-verified no-op |

Built (components 4–6, 2026-08-02):

| Path | Role |
|---|---|
| `editor/vite.config.ts` | Dev server: `/api` and `/ws` proxied to `marquee serve`, COOP/COEP set |
| `editor/src/lib/scene/store.ts` | `SceneStore` — structural edits, dirty tracking, the dirty set |
| `editor/src/lib/scene/autosave.ts` | When to write the document back. Not how |
| `editor/src/lib/bridge/client.ts` | `/api` client, revisions, `/ws` with reconnect |
| `editor/src/lib/bridge/protocol.ts` | Envelopes the server invents, plus `PutSceneResult` |
| `editor/src/lib/render/session.ts` | Sole WASM caller: coalescing, upload dedupe, export loop |
| `editor/src/lib/render/protocol.ts` | `ToWorker`/`FromWorker`, spelled the way `serde` reads them |
| `editor/src/worker/preview.ts` | Owns one WASM instance and its `OffscreenCanvas` surfaces |

Built (component 7, 2026-08-02):

| Path | Role |
|---|---|
| `editor/src/lib/app/editor.svelte.ts` | What the shell is looking at, and every mutation that changes it |
| `editor/src/lib/app/boot.ts` | Flow H: `/api/project`, the document, fonts, strings, then asset hashes |
| `editor/src/lib/ui/Filmstrip.svelte` | The frame rail, and the reorder drag |
| `editor/src/lib/ui/FrameSlot.svelte` | One surface, one drop target. Owns the handoff to the worker |
| `editor/src/lib/ui/Toolbar.svelte` | Device class, save state, export |
| `editor/src/lib/ui/Diagnostics.svelte` | Three lists: the document's, the host's, the last export's |
| `editor/src/lib/ui/ConflictPrompt.svelte` | Flow K's two answers, both explicit |
| `editor/index.html`, `editor/src/main.ts`, `editor/src/App.svelte` | The Svelte 5 app shell |
| `crates/marquee-cli/src/serve/mod.rs` | Also hosts `editor/dist` — beside the executable, never inside the project |
