---
feature: inspector
requirement_doc: docs/spec.md
created: 2026-07-30
status: approved
---

# Inspector (Phase 3)

> Phase 3 — the full control inventory (§8.3), direct manipulation and gizmos (§8.4), snapping, undo/redo and per-property locks (§8.5), preset expansion UI (§8.2), and the raw JSON drawer (§8.1, reassigned here from Phase 2). Exit criteria per spec §12: **"The actual product. Everything hand-editable."**

Sibling designs, both approved 2026-07-29 and binding here:

- [[image-marquee]] — Phase 1 (Core) plus the complete §7 schema. `Scene`, the value-object types, `Resolver::expand_at`, `LockSet`, `apply_patch`, and `Diagnostic` are fixed inputs.
- [[editor-shell]] — Phase 2 (WASM + shell). `SceneStore`, `RenderSession`, `ProjectBridge`, the `ToWorker`/`FromWorker` protocol, and the TS/Rust boundary rule are fixed inputs. This phase extends `SceneStore` beyond structural edits — that extension is the design work, not a free hand.

## Decisions Log

<!-- Add new at bottom. Never remove. -->

| Date | Decision | Reasoning | Alternatives Considered |
|------|----------|-----------|------------------------|
| 2026-07-30 | The inspector covers the **whole §7 schema** in Phase 3, including properties §12 assigns to Phase 4 (pose angles, perspective, thickness, contact shadow, mesh blobs). Phase 4 then changes only `layout/` and `raster/` | Constraint #8 ("no property reachable only through a preset, template or the AI") is only literally true at the end of this phase if the inventory is complete. Splitting the inventory across two phases also means asking the §13.1 gate twice. The dead-control problem — dragging Perspective and seeing nothing move until Phase 4 — is a labeling problem, not a design problem | Cover only what the Phase 1 renderer honors and extend the inspector alongside Phase 4's rendering work (no dead controls, but constraint #8 stays false for another phase, and if §13.1 lands on generated controls this means deliberately suppressing controls generation produces for free) |
| 2026-07-30 | Undo/redo and per-property locks kept as one L1 capability, separate from the control inventory | Both answer one user question — "can I change this without losing what I had?" — and both are infrastructure the inventory sits on top of rather than entries in it. The command stack is what every other capability routes mutations through; locks change what a write is permitted to do | Fold locks and undo into capability 1 as "more controls" (hides that they are document-level machinery); split them into two capabilities (no added clarity, and pushes the list past five) |
| 2026-07-30 | **§13.1 resolved** — the build emits a *manifest* (leaf path, type, validity range, widget kind, label, group, order) from `Scene::json_schema()`; a generic renderer maps entries onto ~14 hand-written primitives; bespoke controls register as path overrides. Coverage CI-verified against the schema | Takes what generation is actually for — the inventory deriving from the schema, so constraint #8 cannot decay silently as the schema grows — without generating markup, which is where full generation goes wrong. A coverage test alone can only say "missing"; a manifest renders a new field with its type's default primitive immediately, and it gets upgraded only if it deserves better | Hand-write ~120 controls with a CI coverage test (full layout freedom, but a schema addition fails CI with nothing rendered until someone writes the control); fully generate the control tree from schema + UI hints (zero work per new field, but every bespoke control fights the generator and the hint vocabulary grows until it *is* a UI framework) |
| 2026-07-30 | Validity ranges live in the Rust schema; widget kind, label, group and order live in a TS hints sidecar keyed by JSON Pointer | Tilt −45…45 is a domain fact `check_invariants` should enforce anyway, so single-sourcing it in the schema removes a duplicate. Widget choice and grouping are genuinely UI and have no business in the domain crate | All hints as `#[schemars(extend(...))]` annotations in Rust (one source, but puts slider widgets and panel ordering in the domain layer); all hints in the TS sidecar (ranges then exist twice and can disagree with validation) |
| 2026-07-30 | `layout::sheet` publishes element bounds: `LaidOutSheet.bounds: BTreeMap<JsonPointer, Rect>`, carried on every preview response | Phase 2 put the pixels in a worker-owned `OffscreenCanvas`, so the main thread has no bitmap and no layout, and constraint #4 forbids computing bounds in TS. Publishing them makes hit-testing local, and peer-element bounds are exactly what §8.4's snapping needs — one addition serves both. **Phase 1 contract addition; [[image-marquee]] must be updated per constraint #5** | `MarqueeSession.hit_test(point)` round-trip per mousemove (no contract change, but pointer feedback queues behind an unpreemptable render call — the coalescing that protects 60 fps is what makes it arrive late — and snap targets need a second query) |
| 2026-07-30 | Locks move into the aggregate: `Scene.locks: BTreeSet<JsonPointer>`, additive and defaulted | §8.5 requires locks to survive template swaps and AI regeneration, so they are document state. Putting them in the document gives `apply_patch` its locks from the thing it is patching rather than a side channel, and locks travel when a scene is shared. §12's "schema must settle" is about not *reshaping* it — an additive optional field with a `Default` leaves every existing scene valid. **Phase 1 contract addition; [[image-marquee]] must be updated per constraint #5** | Sidecar `.marquee/locks.json` (schema untouched, but two documents to keep in sync, locks lost on copy or share, and `apply_patch` still needs them passed in — Phase 1's side channel made permanent) |
| 2026-07-30 | Selection, command stack, lock enforcement and bulk operations are one component (**Edit Model**), not three or four | Every mutation from every surface passes through it, which is what makes "the same edit by gizmo and by numeric field produces identical JSON" structural instead of something to test for. A separate selection store would be a variable with three consumers that all already depend on this component; a separate undo stack would put lock enforcement on one side of a boundary and its inverse on the other | `SelectionStore` + `UndoStack` + `BulkOps` as separate components (each has one meaningful consumer and no independent lifetime) |
| 2026-07-30 | Semantic origins persist in the document: `Scene.meta.origins: BTreeMap<JsonPointer, SemanticOrigin>` | §8.2 requires the dropdown to still read `iso-left` with a modified dot and a revert arrow *after* expansion has overwritten the string with concrete angles — nothing recomputes it, so it must be recorded. Same shape as `locks`, additive and defaulted, and it survives the external-editor workflow Phase 2 made the primary editing surface. **Phase 1 contract addition; [[image-marquee]] must be updated per constraint #5** | Session-only origin map in the Edit Model (no schema change, but a reload or external edit silently drops an affordance §8.2 names explicitly — the same feature with a hole in it); no remembered origin, dropdown reads "custom" when the value matches no preset (quietly rewrites §8.2, and loses context on a rail with ~120 controls) |
| 2026-07-30 | Preset expansion on first touch consumes `computed[P]` from the last preview response; `Resolver::expand_at` is the fallback for paths layout never computed | A slider cannot begin without a numeric starting position, so a per-drag async expand would stall the first frame of every drag on a semantic value. `LaidOutSheet.computed` already exists in Phase 1 with the stated purpose "feeds §8.2 write-back" — riding it back on the preview response means the concrete value is already in hand at pointer-down | `expand_at` round-trip on every pointer-down (one await before the drag can start, on the hottest interaction in the product); expand eagerly for the whole document on load (does work for ~120 paths the user will never touch, and goes stale on every edit) |
| 2026-07-30 | Autosave is suspended for the life of a drag session and resumes at commit | Phase 2 makes the server the sole writer with hash-based echo suppression; a drag emitting ~60 mutations/sec would fire `PUT /api/scene` mid-gesture, each write racing the watcher for a document the user is still moving. Suspension is correctness, not an optimization | Rely on the existing debounce to absorb it (a slow continuous drag never goes quiet long enough for the debounce to expire, so writes land mid-gesture anyway); autosave every command including intra-drag ones (worst case of the same problem) |
| 2026-07-30 | The undo stack clears — announced, not silently — when the document is replaced from outside it: Phase 2's `adopt()` on an external edit, and a conflict resolved in the disk's favour | Those inverses reference a document that no longer exists; replaying them corrupts rather than restores. Phase 2 made the external editor a first-class surface, so this is a normal event, not an edge case | Rebase the stack onto the new document (requires diffing two arbitrary scene documents and re-anchoring every path — large, and wrong whenever a rebased path was itself the thing that changed externally); keep the stack and let undo apply anyway (silent corruption) |
| 2026-07-30 | The drawer owns its text buffer while focused-and-dirty; the document does not overwrite it. It commits as one command on valid parse plus blur | Re-serializing into the buffer under a typing cursor destroys the edit in progress, and a partially typed document is invalid for most of its life. Deferring the commit means the stack never fills with keystroke-sized entries | Parse and apply on every keystroke (the document is invalid mid-token, so the preview would blank and reappear continuously); one-way drawer that only reads (fails capability 5's bidirectional criterion) |
| 2026-07-30 | Bulk operations (`apply to all`, `paste style`) emit exactly one command, and the "style subtree" is derived from the manifest's group metadata rather than a hand-maintained field list | A mis-aimed apply-to-all across eight frames must be one undo, or bulk editing is not usable by hand. Deriving the subtree from the manifest means a new styling field joins copy-style automatically, for the same reason the rail gets a control automatically | One command per written path (an eight-frame apply-to-all becomes dozens of undos); hand-maintained list of style paths (drifts from the schema on every addition — the decay constraint #8 exists to prevent) |
| 2026-07-31 | `locks` and `origins` both live under `Scene.meta` — revising the L2/L3 placement, which had `locks` at the top level and `origins` under `meta` | The split was arbitrary. Both are metadata *about* the document rather than content, and `Scene`'s top level is otherwise all content sections (`output`, `theme`, `sheet`, `defaults`, `frames`). One location also gives `prune_metadata` a single place to work | Keep `Scene.locks` top-level as originally decided (two metadata homes, and a pruning routine that has to know about both) |
| 2026-07-31 | Every Rust change this phase is **additive** — no Phase 1 or Phase 2 signature is edited. `apply_patch` keeps its `locks: &LockSet` parameter, fed by a new `Scene::locks()` accessor | Existing scenes stay valid and existing callers still compile, which keeps constraint #5's "the docs must not disagree" a documentation edit rather than a renegotiation of approved contracts. Keeping the parameter also leaves room for ephemeral locks a caller wants beyond the document's | Drop the `locks` parameter and have `apply_patch` read `scene.meta.locks` directly (tidier call site, but edits an approved Phase 1 signature and removes the caller's ability to add locks the document does not carry) |
| 2026-07-31 | Design approved at Level 4. Status set to `approved` — ready for implementation. Both sibling docs amended per constraint #5; requirement-spec drift check complete, 5 overrides and 2 scope notes written to `docs/spec.md` `## Links` | L1–L4 all persisted, every N–U flow maps to at least one contract, and no contract exists without a flow behind it. [[image-marquee]] and [[editor-shell]] now carry the same signatures this doc does | — |

## Design: Level 1 -- Capabilities

Approved 2026-07-30.

| # | Capability | Success criterion |
|---|---|---|
| 1 | **Every schema property has a control.** Right-rail inspector, contextual to selection: device, text block, box, position, background + stackable overlays, and globals (device class, frame count, palette, font set, guides, snap). Plus the two bulk operations §8.4 names — copy style / paste style, and apply to all frames. | Pick any field in the §7 schema; a control writes it. Nothing is reachable only through a preset, a template, or the AI (constraint #8). |
| 2 | **Change values on the canvas, not just in the rail.** Click-select, drag to move, corner handles to scale, edge handles to resize boxes, rotate handle, tilt gizmo for `rotateY`/`rotateX` together. Snapping to frame center, thirds, safe area and peer elements across adjacent frames, `alt` to bypass. Arrow nudge 1 px / `shift` 10 px. Rubber-band and `shift`-click multi-select, align and distribute. | An 8-frame set can be composed without opening the right rail — and the same edit made by gizmo and by numeric field produces identical JSON. |
| 3 | **Touching a semantic value keeps it honest.** `pose: "iso-left"`, `@accent`, `"top-left"`, `size: "auto"` each expand to concrete form on first human touch, silently and losslessly. The dropdown still shows the origin with a modified dot and a revert arrow, and still snaps back. | Drag the tilt slider on an AI draft; `pose` becomes `{rotateY, rotateX, rotateZ, focal}`, the preview does not jump, and the revert arrow restores `"iso-left"` exactly. |
| 4 | **Change is reversible and containable.** Command-pattern undo/redo over the scene document; a slider drag coalesces into one command on release. Per-property lock toggles that survive template swaps, apply-to-all, and (Phase 6) AI regeneration. | Twenty drags, twenty undos, back to the starting document byte-for-byte. A locked property is unchanged after an apply-to-all that targets it. |
| 5 | **Edit the raw JSON in the app.** Bottom drawer, schema-backed autocomplete, live validation from the same `Diagnostic` stream the rest of the editor uses, bidirectionally synced with the GUI. | Paste a hand-written scene into the drawer; the inspector and canvas update. Move a device with the gizmo; the drawer's JSON changes under the cursor. |

**Explicitly not in Phase 3:** AI draft panel, MCP, Claude Skill (Phase 6). Localization UI, font management UI, worker-pool bulk export, fastlane layout, preflight report (Phase 5). Template gallery, palette extraction, glass overlays, contact sheet (Phase 7).

## Design: Level 2 -- Components

Approved 2026-07-30. Clean architecture (default mode — no `.lattice/config.yaml`). Phase 3 is almost entirely TypeScript; the Rust side gets three additions, not new components. `marquee-render::raster`, `::encode` and `marquee-cli` are untouched.

### New code

```
editor/src/lib/
  inspector/           NEW  manifest-driven control rendering
    manifest.gen.ts          GENERATED from schemars + hints
    hints.ts                 hand-authored UI hints, keyed by JSON Pointer
    controls/                ~14 primitives + bespoke overrides
  edit/                NEW  selection + command stack + locks + bulk ops
  canvas/              NEW  overlay: hit-test, handles, gizmo, snapping, guides
  drawer/              NEW  CodeMirror, schema autocomplete, diagnostics gutter

crates/
  marquee-scene/             +Scene.locks, +Rect
  marquee-render/layout/     +LaidOutSheet.bounds
  marquee-wasm/              +expand_at, +bounds on preview response, +validate
```

### Components

| # | Component | Where | Layer | Owns |
|---|---|---|---|---|
| 1 | **Control Manifest** | `editor/src/lib/inspector/manifest.gen.ts` + `hints.ts` | Presentation (TS), build artifact | The enumerated list of every editable leaf path in the schema, each with type, validity range, widget kind, label, group and order. Generated from `Scene::json_schema()`; hand-authored hints merged in. **CI-verified: every schema leaf has a control or an explicit exclusion.** |
| 2 | **Inspector Panel** | `editor/src/lib/inspector/` | Presentation (TS) | Renders the manifest slice for the current selection into control primitives. Owns the ~14 primitives (slider+numeric, enum dropdown, color+token, inset-4, position, gradient stops, mesh blob list, overlay stack, font picker, …) and the modified-dot / revert-arrow affordance. Emits edit intents; derives nothing. |
| 3 | **Edit Model** | `editor/src/lib/edit/` | Application (TS) | Selection set, the command stack (undo/redo, drag coalescing on release), lock enforcement, and the bulk operations (apply-to-all, copy/paste style). **The single funnel every mutation passes through**, from any surface. |
| 4 | **Canvas Interaction** | `editor/src/lib/canvas/` | Presentation (TS) | A DOM overlay *above* the worker-owned `OffscreenCanvas`. Hit-testing against published element bounds, selection handles, rotate handle, tilt gizmo, snap targets and alignment guides, rubber-band select, keyboard nudge. |
| 5 | **JSON Drawer** | `editor/src/lib/drawer/` | Presentation (TS) | A text buffer with its own parse/dirty lifecycle, CodeMirror with autocomplete driven by `/api/schema`, a diagnostics gutter, and bidirectional sync with the document. |

Extended, not new: **Scene Store** (Phase 2) gains set/delete at arbitrary JSON Pointer — still structural, still inside the boundary rule. **Render Session** gains the `expand_at` round-trip and carries `bounds` back with each preview response. **Shell UI** gains the right rail and bottom drawer as mount points.

### Topology

```
┌──────────────────── BROWSER, main thread ─────────────────────────────┐
│                                                                       │
│   ② Inspector ◀──manifest slice──  ① Control Manifest (build artifact)│
│        │                                                              │
│   ④ Canvas Interaction        ⑤ JSON Drawer                           │
│        │                            │                                 │
│        └────── edit intent ─────────┴──────────┐                      │
│                                                ▼                      │
│                                        ③ Edit Model                   │
│                                     selection · commands              │
│                                     locks · bulk ops                  │
│                                          │        │                   │
│                    structural set/delete │        │ expand_at         │
│                                          ▼        ▼                   │
│                               Scene Store ──▶ Render Session          │
│                                (Phase 2)       (Phase 2, sole         │
│                                                 WASM caller)          │
└────────────────────────────────────────────────────│──────────────────┘
                                                     │ postMessage
                                                     ▼
                                    ┌──────────────────────────────┐
                                    │ WORKER — MarqueeSession      │
                                    │  render_preview → +bounds    │
                                    │  expand_at · validate        │
                                    └──────────────────────────────┘
```

Every arrow into the document goes through ③. The inspector, the gizmo and the drawer are three input surfaces onto one command stack — which is what makes "the same edit by gizmo and by numeric field produces identical JSON" structural rather than something to test for.

### Domain model (DDD)

No new TS domain model — the Phase 2 boundary rule holds unchanged. `Scene` remains the sole aggregate.

| Concept | Classification |
|---|---|
| `LockSet` | **Moves into the `Scene` aggregate** as `Scene.locks: BTreeSet<JsonPointer>`. Locks must survive template swaps and reload (§8.5), so they are document state, not editor state. |
| `Command` | Not a domain concept. A TS presentation-layer record of an applied structural change plus its inverse. **No domain events** — consistent with both sibling phases; one aggregate, nothing to be eventually consistent with. |
| `Selection` | Not persisted, not domain. Editor state in ③. |
| `ElementBounds` | Derived, not persisted. A projection of `DrawList`, published alongside it. |

### Challenged and cut

| Candidate | Verdict |
|---|---|
| Separate `SelectionStore` | **Cut.** Three consumers, no behavior of its own, and every one of them already needs ③. A store whose only job is holding a set is a variable. |
| Separate `UndoStack` component | **Cut.** Undo is meaningless apart from the thing applying edits. Splitting them puts lock enforcement on one side of a boundary and its inverse on the other. |
| `SnapEngine` component | **Cut.** Snapping is a coordinate transform inside a drag session. One caller, no state between drags. Module in ④. |
| Control primitives as their own component | **Cut.** Exactly one consumer. Directory inside ②. |
| TS-side preset expansion for slider responsiveness | **Cut, emphatically.** A second implementation of `Resolver::expand_at`; drift would surface as preview-vs-export differences — the failure the whole stack exists to prevent (constraint #4). |
| `marquee-inspector` Rust crate | **Cut.** The schema already emits everything a manifest needs. A crate to reshape it adds a build step and a boundary for one consumer. |

## Design: Level 3 -- Interactions

Approved 2026-07-30. Flows continue the sibling lettering — Phase 1 ran A–G, Phase 2 H–M, Phase 3 is N–T.

### Flow N -- select an element

```
pointer-down on canvas overlay
  ├─ ④ hit-tests against bounds: BTreeMap<JsonPointer, Rect>
  │     from the LAST preview response — no round-trip, no bitmap read
  │     topmost match wins; shift-click adds; rubber-band collects intersecting
  ├─ ③ selection = Set<JsonPointer>
  └─ ② takes the manifest slice whose paths are prefixed by the selection
        └─ renders controls, display values read from computed[] + the document
```

The right rail is a **projection of the selection over the manifest**, not a hand-authored panel per element type. A new schema field appears in the rail because it appears in the manifest.

### Flow O -- the drag loop (slider, numeric field, gizmo)

Covers §8.2 expansion, §8.5 coalescing and the §3.2 frame budget in one path.

```
pointer-down on a control bound to path P
  ① locked?  scene.locks covers P  ─▶ reject, no session, control indicates why
  ② document value at P is semantic?   ("iso-left" | "@accent" | "top-left" | "auto")
        yes ─▶ concrete := computed[P]        ← from the last preview response
                 absent from computed? ─▶ RenderSession.expandAt(P)   (one await)
               write concrete into the document as the session's opening value
               record meta.origins[P] := the semantic form it replaced
        no  ─▶ concrete := the document value
  ③ beginDrag(P, before = the pre-expansion document value)

pointer-move  (≈60 Hz)
  delta ─▶ snap (canvas drags only) ─▶ value
    ├─ Scene Store: set(P, value)        structural set — no derivation in TS
    ├─ mark frame dirty
    ├─ RenderSession.requestPreview()    Phase 2 coalescing: 1 in-flight + 1 pending
    └─ autosave SUSPENDED for the life of the session

pointer-up
    ├─ commitDrag() ─▶ ONE command { path, before, after } onto the stack
    └─ autosave resumes ─▶ debounced PUT /api/scene   (Phase 2 Flow K)

esc during drag ─▶ abortDrag() ─▶ restore `before`, no command, no autosave
```

### Flow P -- snapping (canvas drags only)

```
raw delta ─▶ candidate rect
   snap targets, all from data already on hand:
     ├─ frame center, thirds        SheetGeometry
     ├─ safe area                   DeviceSpec (catalog)
     └─ peer element edges/centers  bounds[] — including adjacent frames
   within threshold ─▶ adopt target coordinate, emit an alignment guide
   alt held ─▶ bypass entirely
arrow key ─▶ 1 px · shift+arrow ─▶ 10 px   (no snap, discrete command each)
```

Cross-frame peer snapping is free because `bounds` is published in **sheet space** for the whole sheet rather than per frame view — the same reason Phase 1 slices on the op list rather than on pixels.

### Flow Q -- undo/redo, and what invalidates the stack

```
command { path, before, after }  ─▶ push, clear redo
undo ─▶ apply `before`, move to redo    redo ─▶ apply `after`, move back
```

Every surface produces commands through ③, so undo is uniform without any surface knowing about it. The stack **clears, announced**, when the document is replaced from outside it: Phase 2 Flow K's `adopt()` on an external edit, and a conflict resolved in the disk's favour.

### Flow R -- locks, two entry points, one source

```
scene.locks : BTreeSet<JsonPointer>          ← in the document

GUI edit     ─▶ ③ checks locks.covers(P) before opening a session
patch/AI     ─▶ apply_patch strips locked paths pre-application (Phase 1 Flow E)
apply-to-all ─▶ ③ skips locked target paths, reports the skipped set
```

Two enforcement points, one data source. TS checking set membership on a JSON Pointer is structural inspection, not derivation — inside the Phase 2 boundary rule. The lock toggle is itself an ordinary command, so locking is undoable.

### Flow S -- bulk operations

```
copy style   ─▶ ③ captures the manifest-declared style subtree of the selection
                 (excludes identity paths: device.source, caption.text/key)
paste style  ─▶ one command containing N path writes
apply to all ─▶ same, fanned across every frame, locked paths skipped
```

### Flow T -- JSON drawer, bidirectional

```
DOCUMENT ─▶ TEXT      (drawer clean)
   re-serialize on document change, preserve cursor/scroll

TEXT ─▶ DOCUMENT      (user typing)
   drawer holds its own buffer while focused-and-dirty; the document does NOT stomp it
   on each pause: RenderSession.validate(text) ─▶ Vec<Diagnostic> ─▶ gutter
   on valid parse + blur (or explicit apply):
       ONE command replacing the document, stack preserved
   invalid on blur ─▶ buffer kept, gutter shows errors, document untouched
```

Autocomplete is driven by `/api/schema`, which Phase 2 already serves — the drawer needs no schema of its own.

### Flow U -- the manifest build

```
cargo run -p marquee-scene --bin emit-schema  ─▶ schema.json
              │
              ├─ merge editor/src/lib/inspector/hints.ts   (widget, label, group, order)
              ▼
     manifest.gen.ts   — checked in
              │
   CI: regenerate ─▶ must be a no-op diff        (same guard as generated.ts)
   CI: coverage   ─▶ every schema leaf path has a control or an explicit exclusion
```

The coverage check is what makes constraint #8 an enforced property rather than an intention that decays on the next schema addition.

### Contract additions this level implies

| Addition | Owner | Sibling doc to update |
|---|---|---|
| `LaidOutSheet.bounds: BTreeMap<JsonPointer, Rect>` | `marquee-render::layout` | [[image-marquee]] |
| `Scene.locks: BTreeSet<JsonPointer>` | `marquee-scene` | [[image-marquee]] |
| `Scene.meta.origins: BTreeMap<JsonPointer, SemanticOrigin>` | `marquee-scene` | [[image-marquee]] |
| `PreviewResponse` carries `bounds` + `computed` | `marquee-wasm` | [[editor-shell]] |
| `MarqueeSession::expand_at` | `marquee-wasm` | [[editor-shell]] |

**No domain events**, third phase running — `/ws` and the command stack are both infrastructure notifications.

## Design: Level 4 -- Contracts

Approved 2026-07-31. Rust and TypeScript, each authoritative for its half. Signatures and types only. Every item traces to an N–U flow; see the coverage check at the end.

### `marquee-scene` -- additive schema changes

```rust
/// Editor state that must survive reload, sharing and template swaps.
/// Both maps are pruned when their path is deleted or reverted.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Meta {
    pub name: Option<String>,
    pub locale: Option<LocaleId>,
    #[serde(default)] pub locks: BTreeSet<JsonPointer>,                    // §8.5
    #[serde(default)] pub origins: BTreeMap<JsonPointer, SemanticOrigin>,  // §8.2
}

/// What a concrete value replaced when a human first touched it.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SemanticOrigin {
    Preset(String),        // "iso-left", "caption-bottom"
    Token(TokenName),      // "@accent"
    Named(NamedRegion),    // "top-left"
    Auto,                  // size: "auto"
}

impl Scene {
    /// The lock set as `apply_patch` wants it. Phase 1's signature is unchanged —
    /// the driver derives the argument from the document rather than a side channel.
    pub fn locks(&self) -> LockSet;
    /// Prunes `meta.locks` and `meta.origins` entries whose path no longer resolves.
    pub fn prune_metadata(&mut self);
}
```

### `marquee-render::layout` -- bounds

```rust
pub struct LaidOutSheet {
    pub draw_list: DrawList,
    pub computed: BTreeMap<JsonPointer, ConcreteValue>,
    /// Sheet-space bounds of every selectable element, keyed by the JSON Pointer
    /// that addresses it. What the editor hit-tests, snaps and draws handles against.
    /// Sheet space, not frame space — cross-frame peer snapping (§8.4) needs it.
    pub bounds: BTreeMap<JsonPointer, Rect>,
}
```

`Rect` already exists in the Phase 1 IR (`DrawOp::Noise { region: Rect }`). No new geometry type.

### `marquee-wasm` -- exported additions

```rust
#[wasm_bindgen]
impl MarqueeSession {
    /// Fallback for paths layout never computed. The hot path reads
    /// `PreviewResponse.computed` instead — see Flow O.
    pub fn expand_at(&mut self, scene_json: &str, path: &str)
        -> Result<ExpandResponse, HostError>;
}

#[derive(Serialize)]
pub struct ExpandResponse { pub value: ConcreteValue, pub provenance: Provenance }

#[derive(Serialize)]
pub struct PreviewResponse {
    pub seq: u32,
    pub painted: Vec<usize>,
    pub diagnostics: Vec<Diagnostic>,
    pub bounds: BTreeMap<String, Rect>,               // NEW
    pub computed: BTreeMap<String, ConcreteValue>,    // NEW
}
```

`validate` already exists on `MarqueeSession` from Phase 2 — the drawer needs no new entry point.

### `editor` -- the manifest (generated)

```ts
// editor/src/lib/inspector/manifest.gen.ts
// GENERATED FILE — do not edit.
// cargo run -p marquee-scene --bin emit-schema | merge hints.ts

export interface ManifestEntry {
  path: string;                  // JSON Pointer template: /frames/*/device/pose
  kind: WidgetKind;
  label: string;
  group: GroupId;                // 'device' | 'text' | 'box' | 'background' | …
  order: number;
  range?: { min: number; max: number; step: number };   // from the schema
  choices?: readonly string[];                          // from the schema
  semantic?: 'preset' | 'token' | 'named-region' | 'auto';
  unit?: 'px' | 'deg' | 'x' | '%';
  style?: boolean;               // participates in copy-style / apply-to-all
}

export type WidgetKind =
  | 'slider' | 'numeric' | 'toggle' | 'enum' | 'text' | 'color' | 'font' | 'file'
  | 'inset4' | 'position' | 'shadow'
  | 'gradient-stops' | 'mesh-blobs' | 'overlay-stack';   // bespoke overrides

export const MANIFEST: readonly ManifestEntry[];
/// Schema leaves deliberately without a control. The coverage test reads this;
/// an unlisted uncovered leaf fails CI.
export const EXCLUSIONS: readonly string[];

/// Concrete entries for a selection — expands `*` segments against the document.
export function resolveManifest(selection: ReadonlySet<string>): ManifestEntry[];
```

`hints.ts` is hand-authored and holds only `kind`, `label`, `group`, `order`, `unit`, `style`. Ranges and choices come from the schema so they cannot disagree with `check_invariants`.

### `editor` -- control primitive contract

```ts
export interface ControlProps<T> {
  entry: ManifestEntry;
  path: string;                  // concrete JSON Pointer
  value: T;                      // what the document holds (may be semantic)
  display: T;                    // concrete value to render — computed[] when semantic
  origin?: SemanticOrigin;       // drives the modified dot + revert arrow
  locked: boolean;

  begin(): void;                 // → EditModel.beginDrag
  change(next: T): void;         // ~60 Hz during a drag
  commit(): void;
  abort(): void;

  revert(): void;                // back to `origin`
  toggleLock(): void;
}
```

### `editor` -- Edit Model

```ts
export interface EditModel {
  readonly selection: ReadonlySet<string>;
  select(paths: string[], mode: 'replace' | 'add' | 'toggle'): void;

  /// Rejects without opening a session if the path is locked (Flow R).
  beginDrag(path: string): DragSession | Rejected;
  /// Discrete, non-drag mutation — one command.
  apply(intent: EditIntent): void;

  undo(): void;
  redo(): void;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /// Flow Q: the document was replaced from outside. Announced, never silent.
  invalidateHistory(reason: 'external-adopt' | 'conflict-resolved'): void;

  toggleLock(path: string): void;      // itself a command — locking is undoable
  isLocked(path: string): boolean;

  copyStyle(from: string): StyleClip;
  pasteStyle(clip: StyleClip, to: string[]): BulkResult;
  applyToAll(clip: StyleClip): BulkResult;

  revertToOrigin(path: string): void;

  subscribe(fn: (s: EditState) => void): Unsubscribe;
}

export interface DragSession {
  update(value: unknown): void;   // ~60 Hz; document mutates, no command yet
  commit(): void;                 // ONE command; autosave resumes
  abort(): void;                  // restore `before`; no command
}

export type Rejected = { rejected: 'locked'; path: string };

export type EditIntent =
  | { t: 'set'; path: string; value: unknown }
  | { t: 'delete'; path: string }
  | { t: 'replaceDocument'; scene: Scene };     // the drawer's commit

/// Paths the manifest marks `style: true`, minus identity paths
/// (device.source, caption.text, caption.key).
export interface StyleClip { entries: { path: string; value: unknown }[] }
export interface BulkResult { written: string[]; skippedLocked: string[] }

export interface EditState {
  selection: ReadonlySet<string>;
  canUndo: boolean; canRedo: boolean;
  dragging: string | null;
}
```

### `editor` -- Canvas Interaction

```ts
export interface CanvasInteraction {
  /// Refreshed from every PreviewResponse. Sheet space.
  setBounds(bounds: Readonly<Record<string, Rect>>): void;

  hitTest(at: Point): string | null;
  hitTestRegion(rect: Rect): string[];          // rubber-band

  beginHandleDrag(handle: HandleKind, path: string, at: Point): void;
  nudge(paths: string[], dx: number, dy: number): void;   // one command each

  setSnapConfig(cfg: SnapConfig): void;
  readonly guides: readonly Guide[];            // rendered while a drag is live
}

export type HandleKind =
  | 'move' | 'scale-corner' | 'resize-edge' | 'rotate' | 'tilt-gizmo';

export interface SnapConfig {
  enabled: boolean;
  thresholdPx: number;
  targets: ('frame-center' | 'thirds' | 'safe-area' | 'peer')[];
}

export interface Guide { from: Point; to: Point; kind: 'center' | 'edge' | 'thirds' | 'safe' }
```

The tilt gizmo writes `rotateY` and `rotateX` in one drag session, so a gizmo drag is one command — not two.

### `editor` -- JSON Drawer

```ts
export interface JsonDrawer {
  readonly text: string;
  readonly dirty: boolean;
  readonly diagnostics: readonly Diagnostic[];

  /// Ignored while `dirty` — the buffer is not overwritten under a typing cursor.
  syncFromDocument(scene: Scene): void;
  /// Valid parse → `replaceDocument` intent, one command. Invalid → buffer kept.
  applyBuffer(): ApplyResult;
}

export type ApplyResult =
  | { kind: 'applied' }
  | { kind: 'invalid'; diagnostics: Diagnostic[] };
```

### `editor` -- Phase 2 interface extensions

```ts
// SceneStore — still structural only; no derivation added.
interface SceneStore {
  setAt(path: string, value: unknown): void;
  deleteAt(path: string): void;
  readAt(path: string): unknown;
  suspendAutosave(): void;      // Flow O: for the life of a drag session
  resumeAutosave(): void;
}

// RenderSession — still the sole WASM caller.
interface RenderSession {
  expandAt(path: string): Promise<{ value: unknown; provenance: Provenance }>;
  validate(text: string): Promise<Diagnostic[]>;
  /// bounds + computed off every PreviewResponse.
  onPreviewMeta(fn: (m: PreviewMeta) => void): Unsubscribe;
}

export interface PreviewMeta {
  bounds: Readonly<Record<string, Rect>>;
  computed: Readonly<Record<string, unknown>>;
}
```

### Coverage check -- every L3 flow maps to a contract

| Flow | Contract |
|---|---|
| N | `hitTest`, `hitTestRegion`, `EditModel.select`, `resolveManifest`, `PreviewMeta.bounds` |
| O | `beginDrag`, `DragSession`, `Rejected`, `ControlProps`, `PreviewMeta.computed`, `expand_at`/`ExpandResponse`, `Meta.origins`, `suspendAutosave`/`resumeAutosave` |
| P | `beginHandleDrag`, `HandleKind`, `SnapConfig`, `Guide`, `nudge`, `LaidOutSheet.bounds` |
| Q | `undo`, `redo`, `canUndo`/`canRedo`, `invalidateHistory` |
| R | `Meta.locks`, `Scene::locks()`, `isLocked`, `toggleLock`, `BulkResult.skippedLocked` |
| S | `copyStyle`, `pasteStyle`, `applyToAll`, `StyleClip`, `ManifestEntry.style` |
| T | `JsonDrawer`, `ApplyResult`, `EditIntent.replaceDocument`, `RenderSession.validate` |
| U | `MANIFEST`, `EXCLUSIONS`, `ManifestEntry`, `WidgetKind` |

Deliberately absent: Svelte component signatures, keyboard-map tables, CSS and theming, and anything for Phases 4–7. `revertToOrigin` is the only convenience method, and it exists because §8.2 names the revert arrow as a required affordance rather than a nicety.

### Every Rust change this phase is additive

No Phase 1 or Phase 2 signature is edited. `Meta` gains two defaulted fields, `LaidOutSheet` gains one, `PreviewResponse` gains two, `MarqueeSession` gains one method. Existing scenes stay valid and existing callers still compile.

## Design Summary

Approved 2026-07-31 at Level 4. Ready for implementation.

### Components and layer assignments

| Component | Where | Layer |
|---|---|---|
| Control Manifest | `editor/src/lib/inspector/manifest.gen.ts` + `hints.ts` | Presentation (TS), build artifact |
| Inspector Panel | `editor/src/lib/inspector/` | Presentation (TS) |
| Edit Model | `editor/src/lib/edit/` | Application (TS) |
| Canvas Interaction | `editor/src/lib/canvas/` | Presentation (TS) |
| JSON Drawer | `editor/src/lib/drawer/` | Presentation (TS) |

Extended, not new: `SceneStore` (pointer-addressed set/delete, autosave suspension), `RenderSession` (`expandAt`, `validate`, `onPreviewMeta`), `Shell UI` (right rail and bottom drawer mount points). Rust gains additive fields and one method across `marquee-scene`, `marquee-render::layout` and `marquee-wasm` — no new crates, no new modules in `raster`/`encode`, `marquee-cli` untouched.

### Key contracts and interfaces

- **Manifest**: `ManifestEntry` / `WidgetKind` / `MANIFEST` / `EXCLUSIONS` / `resolveManifest(selection)` — generated from `Scene::json_schema()`, CI-verified as a no-op diff *and* for coverage
- **Edit funnel**: `EditModel.beginDrag → DragSession{update, commit, abort}`, `apply(EditIntent)`, `undo`/`redo`/`invalidateHistory`, `copyStyle`/`pasteStyle`/`applyToAll`, `toggleLock`, `revertToOrigin`
- **Canvas**: `setBounds`, `hitTest`, `hitTestRegion`, `beginHandleDrag(HandleKind)`, `nudge`, `SnapConfig`, `Guide`
- **Drawer**: `syncFromDocument` (ignored while dirty), `applyBuffer() -> ApplyResult`
- **Rust additions**: `Meta.locks`, `Meta.origins` + `SemanticOrigin`, `Scene::locks()`, `Scene::prune_metadata()`, `LaidOutSheet.bounds`, `MarqueeSession::expand_at` + `ExpandResponse`, `PreviewResponse.{bounds, computed}`

### Architectural constraints (beyond the spec's own)

- Every mutation from every surface passes through the Edit Model — one command stack, so gizmo and numeric field produce identical JSON by construction
- The right rail is a projection of the selection over the manifest, never a hand-authored panel per element type
- Preset expansion reads `computed[]` off the last preview response; `expand_at` is the fallback, never the hot path
- Autosave is suspended for the life of a drag session
- The undo stack clears — announced — when the document is replaced from outside it
- Locks have two enforcement points (TS for GUI edits, `apply_patch` for patches) and one data source (`meta.locks`)
- The drawer owns its buffer while focused-and-dirty; the document never overwrites it
- Every Rust change is additive; no approved Phase 1 or Phase 2 signature is edited

### Domain model decisions

No new TS domain model — the Phase 2 boundary rule holds. `Scene` remains the sole aggregate; `locks` and `origins` join it as document metadata under `meta`. `Command` is a presentation-layer record of a structural change plus its inverse, `Selection` is non-persisted editor state, `ElementBounds` is a derived projection of `DrawList`. **No domain events** — third phase running, one aggregate, nothing to be eventually consistent with.

### Open questions resolved during design

- *§13.1 — hand-written or generated controls?* → Neither as posed. Generate the manifest, hand-write ~14 primitives, CI-verify coverage.
- *Does the inspector cover Phase-4 properties?* → Yes. Constraint #8 is only literally true with the whole inventory.
- *How does the main thread hit-test with no bitmap and no layout?* → `layout` publishes sheet-space bounds; they ride back on every preview response.
- *How does the revert arrow survive expansion?* → `meta.origins`, persisted, because nothing recomputes a string that expansion overwrote.
- *Where do locks live?* → In the document, so they survive template swaps and sharing.
- *What happens to undo when the file changes underneath it?* → The stack clears, announced. Rebasing is wrong whenever the rebased path is itself what changed.

### Requirement spec drift check

Completed 2026-07-31 against `docs/spec.md`. Five design overrides plus two scope notes written to that document's `## Links` section: §13.1 answered with a manifest rather than either posed option, §8.3 ranges relocated to the schema, §8.2 origins persisted, §8.5 locks placed in the document, §8.6 extended with hit-test geometry; notes on Phase-4 control coverage and frame-level dirty tracking.

## Open Questions

None blocking. Spec §13's remaining items belong to later phases: §13.4 (`rmcp`) to Phase 6, §13.5 (template licensing) to Phase 7, §13.7 (device class rules) to whenever Apple's requirements are confirmed. §13.2 and §13.3 are Phase 1 spikes recorded in [[image-marquee]].

Watch item, not a question: §8.6's within-frame dirty regions stay unimplemented (see the Design Summary's drift record). If §3.2's 60 fps bar is missed once ~120 controls are live, that is the first lever.

## Constraints

Spec §2/§3 constraints apply in full — see [[image-marquee]] `## Constraints` for all 14. The ones this phase is defined by:

1. **Every property directly editable** (constraint #8, §2). No property may be reachable only through a preset, template, or the AI. This is the phase's reason to exist.
2. **Semantic in, concrete on touch** (constraint #9, §8.2). Named positions, presets, palette tokens and `auto` expand to numeric form the instant a human grabs a control — silently and losslessly, with the semantic form still selectable afterwards.
3. **JSON is the source of truth** (constraint #7, §2). Anything the GUI can do the JSON can express, and vice versa. The drawer and the inspector edit one document.
4. **No domain model in TypeScript** ([[editor-shell]] L2 boundary rule). TS may make structural edits; defaults cascade, token resolution, preset expansion, `autoFit` and all validation cross into WASM. A TS-side implementation of any of these is the drift this stack exists to prevent.
5. **Phase 1 and Phase 2 L4 contracts are binding.** Deviation requires a decision entry here *and* an update to the sibling doc — the docs must not disagree about a signature.
6. **Preview must hold 60 fps under continuous input** (§3.2, §8.6). Phase 2 bought this with frame-level dirty tracking and latest-wins coalescing at 0.25×; an inspector generates far more continuous input than a filmstrip does.

## Key Files

| Path | Role |
|---|---|
| `docs/spec.md` | Canonical requirement doc |
| `.lattice/context/image-marquee.md` | Phase 1 blueprint — schema, resolver, locks, patch |
| `.lattice/context/editor-shell.md` | Phase 2 blueprint — shell, session, bridge, worker protocol |
| `.lattice/context/inspector.md` | This context anchor doc |

Planned by the approved design, not yet created:

| Path | Role |
|---|---|
| `editor/src/lib/inspector/manifest.gen.ts` | Generated control manifest; CI-verified no-op diff **and** schema coverage |
| `editor/src/lib/inspector/hints.ts` | Hand-authored widget/label/group/order/unit/style hints, keyed by JSON Pointer |
| `editor/src/lib/inspector/controls/` | ~14 control primitives + bespoke path overrides |
| `editor/src/lib/edit/` | Edit Model — selection, command stack, locks, bulk ops. The single mutation funnel |
| `editor/src/lib/canvas/` | Overlay: hit-test, handles, tilt gizmo, snapping, guides, nudge |
| `editor/src/lib/drawer/` | CodeMirror buffer, `/api/schema` autocomplete, diagnostics gutter |
| `crates/marquee-scene/src/bin/emit-schema.rs` | Schema emitter feeding both `generated.ts` and `manifest.gen.ts` |
