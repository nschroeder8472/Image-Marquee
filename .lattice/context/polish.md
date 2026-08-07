---
feature: polish
requirement_doc: docs/spec.md
created: 2026-08-04
status: complete
---

# Polish (Phase 7)

> Phase 7 — the template gallery, palette extraction, glass and reflection overlays, and the contact-sheet HTML. Exit criteria per spec §12: **"Pleasant."** The last phase: nothing downstream absorbs what this one defers.

Sibling designs, all complete and binding here:

- [[image-marquee]] — Phase 1 (Core) plus the complete §7 schema. Its L4 contracts are the interface every later phase implements.
- [[editor-shell]] — Phase 2 (WASM + shell). The wasm boundary, the preview worker, `serve` and `/api/*`.
- [[inspector]] — Phase 3 (Inspector). The manifest-driven control inventory, undo/redo, locks, preset expansion, the JSON drawer.
- [[depth]] — Phase 4 (Depth). The 3D pose, extrusion, contact shadow, `LayerEffect::Warp`.
- [[scale]] — Phase 5 (Scale). Font provisioning, colour emoji, per-locale assets, the worker-pool export.
- [[assist]] — Phase 6 (AI assist). The MCP server, `analyze.rs`, the draft/patch/lock path.

## Decisions Log

<!-- Add new at bottom. Never remove. -->

| Date | Decision | Reasoning | Alternatives Considered |
|------|----------|-----------|------------------------|
| 2026-08-04 | Phase 7 is designed as one blueprint covering all four §12 items | It is the final row: an item deferred here is not picked up by a later phase, it is simply dropped. The four also share two seams — the gallery and the palette action are both "one undoable edit onto the current document", and the contact sheet and the gallery both need a thumbnail | Design the two editor items and the renderer item separately (three blueprints for a phase whose whole content is small, and the shared undo/thumbnail seams would be designed twice) |
| 2026-08-04 | Pre-scope check run against the source before Level 1, per the standing learning that a §12 row ages | Three of the four items are genuinely unbuilt; **palette extraction is partly shipped** — `marquee-render/src/analyze.rs` already extracts dominant colours, luminance and accent, for §9.2's `analyze_screenshot`. Scoping it as new work would have produced a phase that looked bigger than it is | Take the §12 row at face value (would have re-designed a shipped component, and hidden the fact that the remaining work is a surface over an existing pure function) |
| 2026-08-04 | **Open question 3 resolved.** Reflection is **not** an `Overlay` — it is a field on `DeviceElement`, beside `shadow` | `with_overlays(surface, overlays, area)` stacks over a *background surface* and is called before any element is emitted, so an overlay has no knowledge of where the device is — and a reflection is defined entirely by the device's position. It belongs to the family the contact shadow already occupies in `layout/shadow.rs` | An `Overlay::Reflection` variant to match §12's wording literally (would have to re-derive the device's placement inside a function that is handed only a rectangle, duplicating the placement maths that `layout/device.rs` owns) |
| 2026-08-04 | Glass gets a **true backdrop blur** by having `layout/` re-emit the ops beneath the panel into a box-clipped, blurred `Layer` | `raster/` is stateless by an explicit Phase 1 decision, which `frame_view` slicing and every layer offscreen depend on — it cannot read the pixmap drawn so far. Re-emitting keeps that property and needs no new op: `PushClip`/`PopClip` and `LayerEffect::Blur` already exist. The cost is that the ops under a glass panel appear twice in the draw list, which is visible and bounded rather than structural | Tint-only glass with no refraction (cheap, but `BoxSpec` can nearly express it already — a bordered scrim is not the feature); a backdrop-read op in `raster/` (one blur pass and the cheapest render, and it reverses the decision that keeps slicing and layer offscreens correct) |
| 2026-08-04 | Template thumbnails are **rendered live** through the existing export path, wired to the project's own screenshots | A thumbnail is then `apply()` at small scale rather than a second path, so what the gallery previews is what applying produces — and bundled art is exactly the kind that silently disagrees with the thing beside it. A project with no screenshots yet falls through the existing missing-asset placeholder path, with diagnostics suppressed for that render: a gallery is not a validation surface | Bundled PNG thumbnails (instant, and drift with every template edit); both, with live refresh over bundled art (two sources of truth for one picture) |
| 2026-08-04 | The contact sheet is built in `marquee-render` and written by **both drivers** | §4.1's "no logic the other lacks" is the rule the CLI/WASM parity rests on, and a review page is a report over an export run, not a driver policy. Building it once also means the browser and the CLI cannot disagree about what the set looks like — which is the whole point of an artifact you check before uploading | CLI only (simplest, and the browser user does see the filmstrip — but it would be the first place the two drivers knowingly differ, recorded as a §4.1 override) |
| 2026-08-04 | **Base64 moves** from `marquee-cli/src/mcp/tools.rs` to `marquee-render::encode`, and the MCP tools call it there | C5 embeds PNGs as data URIs and needs the same encoder. Copying it is the failure this project has already logged twice — a convention enforced by a private helper is one the next module cannot follow, and the second author's re-implementation is not carelessness but the only thing in scope | Duplicate it into `marquee-render` (two RFC 4648 implementations to keep identical); expose the CLI's as `pub` and depend upward (a driver cannot be a dependency of the crate it drives) |
| 2026-08-04 | The contact sheet carries **no timestamp, no run id and no absolute paths** | Constraint #3 is about PNG bytes, but the sheet is the one artifact a human reviews before uploading, and an artifact that changes every run cannot be diffed to answer "what actually changed since yesterday". Determinism here costs nothing to keep and cannot be added back later without breaking every checked-in copy | Stamp the run time in the header (useful once, and it makes every regeneration a diff); embed the project path (leaks a home directory into a file people attach to tickets) |
| 2026-08-04 | **Open question 2 resolved.** Every bundled template is **CC0-1.0**, carried as an SPDX `license` field on each `Template` rather than in a README | §13.5's reason is that someone shipping a commercial app should not have to think about it — which only holds if the answer travels with the template, through `list_templates`, the gallery and any `/data/templates/*.json` a user adds. A licence recorded only in prose is one the picker cannot show and a user-added template cannot state | A LICENSE file covering the templates directory (invisible at the point of choosing, and says nothing about a template a user drops in); MIT (needs attribution in a shipped screenshot, which is the friction §13.5 exists to remove) |
| 2026-08-04 | A template supplies a **style cycle**, not a frame count: frames come from the project's screenshots | `draft_scene` already hardcodes exactly this (`index % 2` alternating layouts), so the catalog generalizes a rule that shipped in Phase 6 rather than inventing one. A template that fixed its own frame count would either discard screenshots or leave empty frames, and the gallery's whole promise is a preview of *your* set | Fixed frame count per template, screenshots wired into the first N (silently drops the rest); prompt for a count at apply time (a modal in front of a picker whose point is one click) |
| 2026-08-04 | Glass and reflection each get a semantic/concrete pair (`Glass`, `Reflection`), like `Shadow` and `Pose` | The gallery shipping in this same phase is precisely the consumer that writes semantic values — a template says `"glass": "frosted"` — and §8.2's expansion-on-touch is then a variant swap rather than a special case. Two small preset tables beside the shadow table that already exists | Concrete-only structs (less code, and every template would carry four tuned numbers per panel that no user can snap back to) |
| 2026-08-04 | `GlassSpec` carries no tint colour; `BoxSpec.fill` and `fillOpacity` composite over the blurred backdrop | Two colour fields painting the same pixels is two controls for one outcome, and §2.4's inspector would show both. The blur and the rim are what glass adds; the tint is what a box already does | A `tint` on `GlassSpec` matching how the CSS property is usually written (familiar, and immediately ambiguous against the sibling `fill` three lines above it) |
| 2026-08-04 | The contact sheet rides `ExportResponse` rather than taking a fourth boundary method | Thumbnails come from pixmaps that exist only inside the export call. A separate method would re-render every frame to get them back — the same "check what the response you already await could carry" rule that put `bounds` on `PreviewResponse` in Phase 3 | `contact_sheet(scene)` as its own method (a clean signature that renders the whole matrix a second time) |
| 2026-08-04 | **Open question 1 resolved.** The contact sheet is a **local review page**, not a store-listing mock | §5.5 already makes `validate` the preflight gate, and the tool's shape is "one command tells you whether this set is shippable". A contact sheet is that gate's visual half — textual diagnostics, then a page you can look at. A listing mock needs store chrome the project has no authority for and would rot the next time Apple restyles a product page, which is the same reason §13.7 makes `devices` the single place store knowledge lives | Store-listing preview (chrome nobody can keep current, and it answers "how will this look in the store" — a question the store itself answers better); drop it (§12's last row, so nothing picks it up later) |

| 2026-08-04 | *Implementation, stage 1.* `Suggestion` carries a `Slot { color, source }` per entry rather than L4's four colours beside a `[SlotSource; 4]`, and `SlotSource::Dominant` drops its index payload | A fixed-length array whose fourth element is the muted slot's source only by convention is the positional-metadata shape this project has already been bitten by — and nothing consumes the index, which is why L4's own TypeScript had already reduced it to a bare string. Same information, no convention to disagree about | Keep the parallel array as written (two structures to keep aligned, and the misalignment is invisible); keep the index and serialize it away (a Rust value the wire deliberately drops) |
| 2026-08-04 | *Implementation, stage 1.* `palette::relative_luminance` linearizes sRGB and is **deliberately not** `analyze::luminance_of` | The renderer's version applies Rec. 709 weights to gamma-encoded values — a cheap perceptual sort for "does this image read as dark". A contrast ratio is a specified formula over linearized channels, and the two disagree by up to a factor of three in the midtones. Unifying them would silently break whichever caller lost its definition, so the reason is written on the function that would look like a duplicate | Share one luminance helper (one of the two answers then becomes wrong, and nothing fails); compute contrast from the renderer's value (WCAG thresholds stop meaning what they say) |
| 2026-08-04 | *Implementation, stage 1.* `Template::frames()` is a method over the document, not the stored field L4 wrote; `with_overrides` takes `&[Template]` rather than `&[Value]` | A count stored beside the document it counts is a second source of truth that disagrees the first time someone edits a template — the standing rule that a consequence is derived, never restated. The override signature follows `DeviceCatalog::with_overrides(&[DeviceSpec])`, so both catalogs are deserialized by the driver and validated the same way | Store the count and test that it matches (a test for a field that need not exist); take untyped `Value` (every caller re-implements the same deserialization) |
| 2026-08-04 | *Implementation, stage 1.* **Defect found by a test.** Carrying a lock writes the slot into the new document, creating the objects along the way — it does not require the slot to already exist | A user pins `/frames/0/device/pose` on a document stating poses per frame, then swaps to a template stating them in `defaults`. `pointer_mut` returns nothing, so the first implementation reported the lock as dropped — silently unpinning a property the user deliberately held, which is precisely what §8.5 forbids. The frame is still there and the cascade fills the slot, so the lock survives. A missing *array index* still drops, because that is a frame the new document does not have | Require the leaf to pre-exist (what it did — and §8.5 fails for any template whose defaults differ in shape); create array elements too (invents frames the template never declared) |
| 2026-08-04 | *Implementation, stage 1.* `carry_locks` is a sibling of `patch::restore_locked`, not a caller of it | The mechanism is the same pointer walk, but the accounting is not: a patch reports which edits a lock *prevented*, while a swap reports what it *carried* and what it *lost*. `restore_locked` also skips paths the merge did not change, which for a wholly new document is every path. Folding them together would have meant rewriting a reviewed function to serve a second caller with different semantics | Extend `restore_locked` with an accounting parameter (one function with two meanings, and the patch path is the one that breaks); duplicate silently (the private-helper drift this project has logged twice) |
| 2026-08-04 | *Implementation, stage 1.* A `meta.origin` survives only where its lock did | Everywhere else the value now comes from the template, so a retained origin would put §8.2's revert arrow beside a value nothing ever expanded — the same defect as an origin written for a substitution that failed. Only kept pointers are written, so the result is pruned by construction and `prune_metadata` has nothing left to do | Carry every origin whose path still resolves (a revert affordance offering to undo the template's own value); drop all origins on swap (loses the affordance for the locks that did survive) |
| 2026-08-04 | *Implementation, stage 2.* **`LayerEffect::Fade` carries its own extent** (`top`, `bottom` in the parent's space) and is moved by `translated`, contrary to L4's "names no position, so `translated` returns `self`" | The design assumed the ramp could be measured over the group's own bounds. It cannot: slicing drops ops from a group, so a ramp derived from whatever survived would move by however much was cut — the exact defect Phase 4 had to fix on `Warp`, which the design had cited as the reason this variant was safe. Naming the band outright costs two floats and makes it slicing-safe for real rather than by assumption | Derive the ramp from the group's bounds as designed (correct until the first reflection that spans a frame edge, then silently wrong); forbid `Fade` inside anything sliceable (a rule with no enforcement) |
| 2026-08-04 | *Implementation, stage 2.* The `raster/` arm for `Fade` landed in this stage rather than stage 3 | Adding a variant to `LayerEffect` breaks `raster/`'s exhaustive match, so the alternative was a stub arm — a dead branch shipped deliberately, which is the thing the "unimplemented is not a no-op" rule exists to prevent. Implementing it is ~35 lines and leaves the tree building at every commit | A `todo!()` or silent no-op arm until stage 3 (a stage boundary that produces a knowingly broken renderer) |
| 2026-08-04 | *Implementation, stage 2.* **Defect found by the join test and confirmed by rendering.** `frame_art` now receives every op drawn so far, because a frame's own op list does not contain the sheet's background | The sheet's art is emitted once per *span* of frames, above the per-frame pass — so for the common document, the thing behind a caption is not in the vector the caption's frame is building. `glass` had nothing to frost and correctly drew nothing, which looked exactly like a feature that worked. Neither the `background::glass` unit test nor the `text::glass_panel` one could see it: each half was right on its own | Frost only the frame's own art (silently does nothing for every document whose background is on the sheet, which is most of them); move sheet art into each frame (undoes the span mechanism that makes panoramas and `standalone` work) |
| 2026-08-04 | *Implementation, stage 2.* `glass` filters its backdrop through `retain_reaching`, which is promoted to `pub(crate)` | Without it, a sheet-wide gradient behind a small caption box is re-emitted whole and blurred over its entire extent for the few hundred pixels the clip lets through — the same "blur a 15 Mpx group" cost the layer-3 review measured at 811 ms. `retain_reaching` is the filter slicing already uses, so both answer "can this op reach here" identically rather than approximately | A second reach test written for this call site (two answers to one question, and they drift); accept the cost (a preview-budget regression for a decorative feature) |
| 2026-08-04 | *Implementation, stage 2.* The reflection is built from the **composed, posed** body, and `strength` rides on the fade's near end rather than on its own `Opacity` layer | Mirroring the flat body would put a square-on copy under a turned phone — the defect the ordinary shadow had and that Phase 4 fixed. Folding `strength` into `top_alpha` is one multiplication either way and one fewer offscreen per device for `raster/` to allocate | Reflect the flat body (cheap, and visibly wrong for every posed device); keep L3's three nested layers (an extra offscreen for an effect that is one number) |
| 2026-08-04 | *Implementation, stage 2.* `shadow::reflection` takes an already-resolved `gap: f32`, one parameter more than L4 | `ReflectionSpec::gap` is a `Dimension`, and a percentage in one is measured against the device's own space and then scaled by the fit — the rule `bezelWidth` and `cornerRadius` follow, and knowledge `device.rs` holds. Resolving it inside `shadow.rs` would either duplicate that rule or resolve it against the wrong reference | Pass the `DeviceSpec` and placement into `shadow.rs` (a module that draws silhouettes learning what a device is) |
| 2026-08-05 | *Implementation, stage 3.* `contact::thumbnail` takes the run's `ComplianceProfile` and encodes through `encode::png`, one parameter more than L4 | `Pixmap::encode_png` is unavailable by design — the crate drives the `png` encoder directly because the convenience one writes RGBA, the single thing App Store Connect rejects. Going through `encode::png` also means the thumbnail is flattened onto the *same backdrop as the file that ships*, so a frame that looks wrong because of alpha flattening looks wrong on the review page too. A sheet that hid that class of surprise would be a preflight surface that misses the failure §5.5 exists to catch | Enable `tiny-skia`'s `png-format` feature for thumbnails (a second encoder in a crate that removed the first one on purpose); flatten onto white always (a review page that disagrees with the export on any non-white backdrop) |
| 2026-08-05 | *Implementation, stage 3.* Captions are HTML-escaped on the way into the page | A caption is author text and can be anything, including a translated string nobody on the team reads. This is not a security boundary in the usual sense — the page is local and built from the user's own document — but an unescaped `<` silently swallows the rest of the sheet, and the failure appears as *missing frames* on the artifact whose whole job is showing every frame | Trust the document (the sheet is the wrong place to discover a stray angle bracket); strip the characters instead of escaping (changes the caption the page is meant to show) |
| 2026-08-05 | *Implementation, stage 4.* **The contact sheet does not ride `ExportResponse`, as L4 said it would.** The browser's export is *per frame*: `ExportRequest` carries `frame: usize` and the pool drives one call per frame. So `ExportRequest` gains `contact_sheet: bool`, `ExportResponse` gains `thumbnail`, `declared` and `actual`, and a separate `contact_sheet(entries)` assembles the page from rows the host collected | L4 reasoned that the sheet should ride the response because the thumbnails come from pixmaps that exist only inside the export call. That half was right and is why the *thumbnail* rides it — but there is no single response the finished page could ride on, because there is no single call. The design had checked what the CLI's export loop looks like and not what the browser's does | A per-run browser export method (rewrites the Phase 5 worker pool for a review page); build the page in TypeScript from thumbnails (the parallel implementation §4.1 exists to prevent, on the one artifact whose job is being compared) |
| 2026-08-05 | *Implementation, stage 4.* `Severity` gains `Deserialize`, and `contact::Entry` is `Serialize + Deserialize` | A consequence of the above: the rows round-trip through the host, so a severity crosses the boundary in both directions. Nothing else in `diagnostics` does, and the reason is written on the type so the next reader does not conclude the rest should match | Send severity as a string and re-parse it in the host (a second spelling of an enum that already has one) |
| 2026-08-05 | *Implementation, stage 4.* `marquee render` writes `out/contact-sheet.html` by default, with `--no-contact-sheet` to skip; the end-to-end fixture leaves the default on | A preflight nobody remembers to ask for is a preflight nobody runs, and the artifact is for the person about to run `fastlane deliver`. At the output *root* rather than inside a locale tree, because it is about the whole run and `deliver` reads the per-locale directories. A fixture that opted out for speed would be a fixture that never exercised the default | Opt-in via `--contact-sheet` (invisible until someone reads `--help`); always, with no opt-out (~20 KB per frame on every CI run with no way off) |
| 2026-08-05 | *Implementation, stage 4.* A failed sheet write is a **warning**, and a run that wrote no screenshots writes no page | The screenshots are the deliverable and they are already on disk and submittable; failing a release pipeline over a review page nobody in CI opens is the wrong trade. The converse matters too — a rejected run has nothing to review, and a page listing frames that were deliberately not written would describe an export that does not exist | Error on a failed sheet write (turns a cosmetic failure into a red build); write the page for a rejected run (an artifact that contradicts the exit code) |
| 2026-08-05 | *Implementation, stage 5.* **`manifest/hints.ts` needed no entry for `glass` or `reflection`**, contrary to L4 | The Phase 3 generator derived both from the schema alone: widget kind from the type, choices from the preset enum, ranges from the `schemars` attributes, group and order from the parent. `check:manifest` passes with 385 controls. The design assumed hand-written hints would be required; the machinery Phase 3 built to stop the inventory rotting is what made the assumption wrong, which is the outcome it was built for | Add redundant hints entries anyway (a second spelling of what the schema already says, and the first thing to drift) |
| 2026-08-05 | *Implementation, stage 5.* A gallery card is **one** thumbnail per template, of frame 0 — not one per frame as L4's `thumbnails(id): Blob[]` implied | Each card is a real 1× render in the one preview worker. Three templates × three frames is nine full renders to open a picker, and they queue ahead of the canvas the user is looking at. One card per template is also what a picker is: a representative picture, not a filmstrip | One card per frame (nine renders behind the live preview for pictures 150 px wide); bundled card art (drifts from the template beside it — already rejected at L2) |
| 2026-08-05 | *Implementation, stage 5.* Gallery cards render **sequentially**, and a card that fails still lists its template | Firing every card at once queues every template's render ahead of whatever the canvas is painting — the same "bound work per call" rule that shaped the preview path. And a picker's job is to say what exists: a template silently missing because its preview threw is worse than one shown without a picture | Render in parallel (fastest gallery, unusable canvas while it opens); drop templates that will not preview (a starting point that vanishes for a reason nobody can see) |
| 2026-08-05 | *Implementation, stage 5.* `POST /api/contact-sheet` is its own route, and `OUT_DIR` / `CONTACT_SHEET` move to `fs::output` | `/api/export` runs the document's naming scheme to decide a directory, and the sheet belongs at the output root above every locale — reusing it would mean teaching it a second layout. `api.rs` was already spelling `"out"` for itself, a third copy; with the browser now writing a second file into the same directory, the two would have drifted on exactly the path that has to match | Extend `/api/export` with a mode flag (one route with two layouts); leave the constants duplicated (the drift this project has logged twice already) |
| 2026-08-05 | *Implementation, stage 5.* A worker that dies holding an outstanding `contactSheet` request has that promise rejected, in `#bury` and in `cancel` | The reply can no longer arrive, and nothing else settles it — an export would hang on its last step with every screenshot already written and nothing on screen to explain it. The standing lesson that an error path which runs once is not a closed channel; this is the same shape, on a new request type | Leave it (the failure is invisible and indefinite, which is the worst combination) |
| 2026-08-07 | *Review fixes.* The gallery's `dispose()` becomes `cancel()`, on a generation counter | **The critical finding.** The gallery is created once per `Editor`; the picker panel disposed it on close. The flag latched, so every card after the first open came back blank for the rest of the session with nothing on screen explaining it. The two lifetimes were never the same, and the method name hid which one was meant: the component wants to *cancel* work in flight, which has to be re-armable. Two regression tests — reopening renders a fresh set, and a cancel part-way stops the *next* card being rendered at all rather than rendering it and discarding it | Create the gallery per panel (the `Editor` then has no `applyTemplate`, and the picker owns a renderer); leave `dispose` and re-create on open (the same latch, now depending on nobody holding a stale reference) |
| 2026-08-07 | *Review fixes.* The export pool keeps each job's own diagnostics and computes `worst()` per frame, as the CLI does | The browser's page hard-coded `severity: null`, so the same run produced a CLI page that flagged a broken frame and a browser page that drew it clean — on the one artifact whose entire purpose is being compared, and against §4.1. The diagnostics were already arriving per `seq`; only the attribution was missing | Attribute in the worker (the worker answers per frame and has no run to attribute against); leave it and document the difference (a preflight that never fails) |
| 2026-08-07 | *Review fixes.* `TemplateId` is added to `values.rs` and threaded through the catalog, the wasm boundary and the MCP tool | L4 specified the newtype and gave the reason; the implementation shipped a bare `String` with a `BTreeMap<String, _>` behind it. Nothing failed — which is the point: a deviation that *weakens* a type produces no friction anywhere. The boundary now parses the id rather than passing a string through, so "not a usable id" and "no such template" are one refusal | Leave the `String` (every sibling id in the domain is a newtype, and the odd one out is the one that gets passed a device id) |
| 2026-08-07 | *Review fixes.* Both new test doubles are rebuilt without `as unknown as` | `pool.test.ts` states the rule and the reason — a cast keeps a double compiling while the interface it stands for grows a method it does not answer. `RenderSession` grew four times during this phase. Removing the casts immediately surfaced two wrong member names that would otherwise have shipped | Keep the casts and add a comment (the compiler is the only thing that checks this, and a comment does not compile) |
| 2026-08-07 | **Open, by decision.** `POST /api/contact-sheet` writes an arbitrary request body to a file a human opens in a browser | Raised at review and deliberately not fixed. Consistent with `/api/*` already being an unauthenticated local write surface — `POST /api/export` writes arbitrary PNG bytes — but HTML carries script-execution semantics that image bytes do not, and `--host` widens the exposure. Recorded here so the next reader finds a decision rather than an oversight | Build the page server-side from posted rows (removes the class entirely, at the cost of a second page implementation — the §4.1 duplication this phase spent effort avoiding) |
| 2026-08-04 | Design approved at Level 4. Status set to `approved` — ready for implementation | L1–L4 all persisted, every L3 flow maps to at least one contract and no contract exists without a flow behind it. Requirement-spec drift check complete: four overrides, two alignments and one scope note written to `docs/spec.md` `## Links`. All three open questions resolved during the session | — |

## Open Questions

1. ~~**What is the contact sheet?**~~ Resolved 2026-08-04 at Level 1 — a local review page. See the Decisions Log.
2. ~~**§13.5 template licensing.**~~ Resolved 2026-08-04 at Level 4 — CC0-1.0, as an SPDX field on every template. See the Decisions Log.
3. ~~**Are glass and reflection `Overlay` variants at all?**~~ Resolved 2026-08-04 at Level 2 — reflection is a `DeviceElement` field, glass is a `BoxSpec` field. Neither is an `Overlay`. See the Decisions Log.

## Constraints

Spec §2/§3 constraints apply in full — see [[image-marquee]] `## Constraints`. The ones this phase is defined by:

- **§2.3: JSON is the source of truth.** A template is a scene document, not a privileged object. A palette extracted from a screenshot lands as ordinary hex the user can edit. Neither may reach the renderer by a path the document cannot express.
- **§2.4: every property is directly editable.** Any schema leaf this phase adds needs an inspector control or an explicit exclusion — Phase 3's manifest coverage is CI-verified, so a new `Overlay` variant with no hints entry fails the build rather than rotting quietly.
- **§2.6: the AI is undoable** — and so is everything else. Applying a template or an extracted palette is one entry on the same undo stack as dragging a slider.
- **§2.7: deterministic.** Same JSON + same assets + same version = byte-identical PNG. Any new overlay is seeded, `f32`, and golden-testable like the four that exist.
- **§12: the schema settled before Phase 3.** Additions are additive and defaulted; no approved signature is edited. Every phase since has held to this.

## Design: Level 1 -- Capabilities

Approved 2026-08-04. All four §12 Phase 7 items in scope. The "state in repo" column is the pre-scope check — §12's row is four years of intent and one line of table, and three phases running have found part of a row already delivered.

| # | Capability | State in repo before this phase |
|---|---|---|
| 1 | **Start from a template, not a blank document.** Bundled named starting points, previewable before commit, applied onto the project's own screenshots as one undoable edit. CC0, so a commercial app can ship from one without thinking (§13.5). | `mcp/tools.rs::templates()` returns one stub entry whose own note reads *"The template gallery is Phase 7."* `marquee init` writes one hard-coded scaffold. |
| 2 | **Theme the set from the screenshot it sells.** One action reads a shot's colours and writes `theme.palette`; every `@token` in the document re-themes at once. The values land as plain hex — editable, lockable and revertable like any other. | Colour engine shipped: `marquee-render/src/analyze.rs`, a pure function over a decoded `Bitmap`, built for §9.2's `analyze_screenshot`. No surface, and no path from a summary into the document. |
| 3 | **Glass and reflection as surface treatments.** The look a device standing on a surface needs — seeded, deterministic, golden-testable like the four overlays that exist. | Absent, but adjacent work exists: `Overlay` carries `noise`/`vignette`/`scrim`/`blur`, `DeviceElement.glare` already draws the screen sheen (§5.2), and `BoxSpec` already has fill, radius, border and shadow. |
| 4 | **See the whole export in one page.** An export run writes a self-contained HTML sheet of every locale × device set, so the person shipping looks at forty PNGs at once instead of opening forty files. | Absent. §12's row is the only place in the spec that names it. |

**Explicit non-capabilities**, unchanged from §1: no accounts, no cloud, no plugin ecosystem, no App Preview video (§13.6 — a sibling tool, not a feature), no server-side rendering.

**Simplicity check.** Merging 1 and 2 into a single "start faster" capability was considered and rejected: a template replaces the whole document while a palette writes one field group, and they fail differently — a template can be wrong about your app, an extracted palette cannot be wrong about your screenshot. Merging would also have hidden that 2's engine exists and 1's does not.

## Design: Level 2 -- Components

Approved 2026-08-04. Clean architecture, as every phase since Phase 1. Nothing joins the dependency graph: the phase adds two domain modules, one infrastructure module, one `LayerEffect` variant, and one presentation module per driver.

| # | Component | Layer | Owns |
|---|---|---|---|
| 1 | **Template Catalog** `marquee-scene::templates` | Domain | The bundled CC0 template documents and their metadata (name, description, frame count), plus `(template, screenshots, current document) → scene JSON`. Structural twin of `devices.rs`: `include_str!` + serde + an on-disk override path. |
| 2 | **Palette Policy** `marquee-scene::palette` | Domain | Which extracted colour becomes `bg` / `text` / `accent` / `muted`, and the contrast rule that keeps `text` legible on `bg`. |
| 3 | **Colour Summary** `marquee-render::analyze` | Infrastructure | **Exists** (Phase 6). Untouched except for whatever C2 needs it to expose. |
| 4 | **Surface Treatments** `marquee-scene::elements` + `marquee-render::layout` (+ one IR variant) | Domain schema → Application | `reflection` on the device and `glass` on a box: their schema, their validity ranges, and the ops they emit. |
| 5 | **Contact Sheet** `marquee-render::contact` | Infrastructure | The HTML review page, built from an export run's results. Beside `encode.rs` — both turn a finished render into a wire format. |
| 6 | **Gallery & Palette Surfaces** `editor/src/lib/gallery`, `editor/src/lib/edit` | Presentation | The picker, the thumbnails, the extract action, and the single undo entry each produces. Reaches C1 and C2 through additive `MarqueeSession` methods. |

```
   DRIVERS          marquee-cli ──── contact write (C5)        editor/ ──── gallery (C6)
                          │                                          │
                          │                                    MarqueeSession
                          │                              + templates() / apply_template()
                          │                              + suggest_palette(asset)
                          │                              + contact_sheet(...)
                          ▼                                          ▼
   marquee-render    layout/   ── reflection + glass ops (C4) ──▶ ir::LayerEffect (+1 variant)
                     analyze/  ── ColorSummary (C3, exists)
                     contact/  ── HTML page (C5)      encode/ ── + base64, moved up
                     raster/   ── executes the new arm; still imports only the IR
                          │
                          ▼
   marquee-scene     templates.rs (C1)   palette.rs (C2)   elements.rs (C4 schema)
                     no I/O, no tiny-skia — same as devices.rs
```

**Challenged and cut.** A separate "template applier" beside C1 — one function over the catalog's own data, no second consumer, inlined. A "palette extractor" component — C3 already is one; this phase adds a policy, not an engine. A backdrop-read op in `raster/` — see the glass decision in the log.

**DDD.** `Scene` stays the single aggregate. A `Template` is a **value object**: immutable, identified only by its name, held in a catalog exactly as `DeviceSpec` is. C2 is a **domain policy** — "which colour is the background" is document vocabulary, not pixel work — which is why C2 and C3 are two rows rather than one function inside `analyze.rs`.

**Architecture check.** `marquee-scene` gains two modules and no I/O. `raster/` still imports only the `DrawList` IR. The IR gains one variant, additive and `Copy`-preserving, exactly as Phase 4's `Warp` did. No approved signature is edited.

## Design: Level 3 -- Interactions

Approved 2026-08-04. Six flows. Every Level 1 capability maps to at least one: cap. 1 → Flows 1–2, cap. 2 → Flow 3, cap. 3 → Flows 4–5, cap. 4 → Flow 6.

### Flow 1 — The gallery opens

```
editor/gallery            MarqueeSession               marquee-scene::templates
   │ templates() ───────────────▶│ ────────────────────────▶ catalog()
   │◀── [{ id, name, description, frames, license }] ──────────┤
   │
   │ apply_template(id, screenshots, current_document)     (per template)
   │              ───────────────▶│ ────────────────────────▶ Template::apply()
   │◀── scene JSON — held, not committed ──────────────────────┤
   │
   │ render_export({ scene, scale: THUMB, quiet: true })
   │              ───────────────▶│ ─▶ resolve → layout → frame_view → raster → encode
   │◀── PNG bytes per frame ───────────────────────────────────┤
```

Thumbnails go through **export**, not preview: the preview path owns an `OffscreenCanvas` per surface (Phase 2), and a gallery of N templates would mean N registered surfaces for pictures that never animate. Export already returns bytes.

### Flow 2 — A template is applied

**§8.5, found while designing this flow: "Locked properties survive template swaps, 'apply to all,' and AI regeneration."** A raw document replace destroys them, so `apply` takes the current document as an input — which is also why Flow 1 passes it, and why the picked template needs no second call.

1. Inside `apply`, before anything is returned: every path in `meta.locks` that **still resolves** in the new document keeps its current value, and `meta.locks` / `meta.origins` travel with it.
2. Paths that no longer resolve are dropped through the existing `Scene::prune_metadata()`, and come back **named** with the document. A three-frame template applied over a seven-frame project drops four frames' worth of locks; a lock that vanishes silently is worse than a swap that refuses.
3. The editor issues `EditIntent{ t: 'replaceDocument', scene }` → `Command{ kind: 'replace', before, after }`. One undo entry, on the drawer's existing commit path.
4. Autosave writes; preview repaints. Undo restores the previous document whole.

### Flow 3 — A palette is extracted

```
toolbar action → suggest_palette(asset_path)
                        │
                        ├─▶ AssetCache — bytes already uploaded by content hash, already decoded
                        ├─▶ analyze::analyze(&Bitmap)     → Analysis        (exists, Phase 6)
                        └─▶ palette::suggest(&sample)     → { bg, text, accent, muted }
                        │
   four proposed swatches beside the current four
                        │  accept
                        └─▶ Command{ kind:'write', writes: [4 × /theme/palette/*] }
```

No new decode — the bitmap is in the cache the preview already filled, and an asset that was never uploaded reports rather than fetching. Locked palette paths are skipped and named through the existing `BulkResult{ written, skippedLocked }`. Nothing else is touched: every `@token` re-themes because tokens resolve at render.

### Flow 4 — A glass panel renders

In the frame pass, where a `TextBlock.box` carrying `glass` is emitted:

1. `ops[..n]` — everything emitted beneath it so far: background, overlays, any earlier element.
2. `PushClip{ rounded box rect }` → `Layer{ ops: ops[..n], effect: Blur{ sigma } }` → `PopClip`.
3. Then the existing box fill, border and shadow ops, then the text.

No new op: `PushClip`/`PopClip` and `LayerEffect::Blur` both exist, `frame_view` already keeps clip pairs balanced through slicing, and a `Layer`'s source region is already `ink ∩ visible` grown by the effect's reach. The duplicated ops are the price, bounded by what precedes the box.

### Flow 5 — A reflection renders

Beside the contact shadow, from the same composed device group that `Warp` receives. Draw order: `background → reflection → contact shadow → device` — the shadow sits on the ground, the reflection is *in* it.

```
Layer{ ops: <device group>, effect: Transform(mirror about baseline) }
  wrapped in  Layer{ effect: Fade{ near, far } }
  wrapped in  Layer{ effect: Opacity(strength) }
```

One additive IR variant, `LayerEffect::Fade { near, far }`: a linear alpha ramp along the group's own +y, in the group's own space. `reach()` is unchanged (a fade spreads no ink) and `translated()` is unchanged (it names no position) — so it is `Copy` and slicing-safe by construction, which are the two properties Phase 4's review found `Warp` needed the hard way.

### Flow 6 — The contact sheet is written

1. `render` lays out every combination and rasterizes each frame — unchanged.
2. **Two encodes from the same `Pixmap`**: the full-size PNG for `out/`, and a thumbnail at a fixed scale for the page. No second layout, no second raster.
3. Entries accumulate: `{ locale, device, index, caption, declared size, actual size, worst severity, thumbnail bytes }`.
4. After the run, `contact::page(&entries) -> String`. The CLI writes `out/contact-sheet.html`; the browser offers the same string as a download.

Full-size PNGs were rejected on arithmetic, not taste: ten frames × two devices × four locales at ~1.5 MB is ~120 MB held in memory and a page no browser opens pleasantly. Thumbnails are ~20 KB.

## Design: Level 4 -- Contracts

Approved 2026-08-04. Rust for the crates, TypeScript for the editor. No approved signature from any earlier phase is edited; every addition is additive and defaulted.

### C1 — Template Catalog (`marquee-scene/src/templates.rs`)

```rust
/// Stable identifier. Newtype for the same reason `DeviceId` is one.
pub struct TemplateId(String);

/// A bundled starting point: a scene document, plus what a picker shows.
pub struct Template {
    pub id: TemplateId,
    pub name: String,
    pub description: String,
    /// SPDX identifier. `CC0-1.0` for everything bundled (§13.5).
    pub license: String,
    /// How many frames the document carries before screenshots are wired in.
    pub frames: usize,
    // The document itself is private — reached only through `apply`.
}

pub struct TemplateCatalog { /* BTreeMap<TemplateId, Template> */ }

impl TemplateCatalog {
    /// The catalog compiled into the binary. Panics on a malformed bundled
    /// file, exactly as `DeviceCatalog::bundled` does and for the same reason.
    pub fn bundled() -> Self;
    /// Adds or replaces from `/data/templates/*.json`. A later id wins.
    pub fn with_overrides(self, extra: &[Value]) -> Outcome<Self>;
    pub fn get(&self, id: &TemplateId) -> Option<&Template>;
    pub fn all(&self) -> impl Iterator<Item = &Template>;
}

/// What applying a template produced, beyond the document.
pub struct Applied {
    pub scene: Value,
    /// Locked paths whose values were carried across.
    pub locks_kept: Vec<JsonPointer>,
    /// Locked paths that no longer resolve, pruned. Never silent (Flow 2).
    pub locks_dropped: Vec<JsonPointer>,
}

impl Template {
    /// `current` supplies the locks §8.5 says survive a swap. `None` for a
    /// project with no document yet.
    pub fn apply(&self, screenshots: &[AssetRef], current: Option<&Scene>) -> Outcome<Applied>;
}
```

Dropped locks travel in the return type, never the error channel — the standing rule that an expected outcome is a value, and the shape §9.1's `Vec<StrippedPath>` already uses.

### C2 — Palette Policy (`marquee-scene/src/palette.rs`)

```rust
/// What a screenshot's colours are, in terms the domain can read.
///
/// The domain cannot import `marquee-render`, so the sample is defined here
/// and the renderer converts into it.
pub struct ColorSample {
    pub dominant: Vec<Rgba>,
    pub accent: Option<Rgba>,
    pub dark: bool,
}

/// Where a slot's colour came from, so the UI can say why.
pub enum SlotSource {
    Dominant(usize),
    Accent,
    /// Derived to satisfy the contrast rule rather than taken from the image.
    Contrast,
}

pub struct Suggestion {
    pub bg: Rgba,
    pub text: Rgba,
    pub accent: Rgba,
    pub muted: Rgba,
    pub sources: [SlotSource; 4],
}

/// WCAG AA for large text. `text` is derived rather than sampled when no
/// dominant colour clears it against `bg`.
pub const MIN_CONTRAST: f32 = 4.5;

pub fn suggest(sample: &ColorSample) -> Suggestion;
pub fn contrast_ratio(a: Rgba, b: Rgba) -> f32;
```

In `marquee-render`, one conversion and nothing else — the shipped `analyze(&Bitmap) -> Analysis` keeps its signature:

```rust
impl From<&Analysis> for ColorSample { /* … */ }
```

### C4 — Surface Treatments

Schema in `marquee-scene/src/elements.rs`. Both fields `Option`, defaulted, additive:

```rust
pub struct DeviceElement {
    // … existing fields unchanged …
    pub reflection: Option<Reflection>,
}

/// Preset name, or the values it expands to — the pairing `Shadow` uses.
#[serde(untagged)]
pub enum Reflection { Preset(ReflectionPreset), Concrete(ReflectionSpec) }

pub enum ReflectionPreset { None, Subtle, Mirror }

pub struct ReflectionSpec {
    /// Opacity at the device's own baseline.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub strength: f32,
    /// How far the fade runs, as a fraction of the device's height.
    #[schemars(range(min = 0.0, max = 2.0))]
    pub length: f32,
    /// Gap between baseline and reflection.
    pub gap: Option<Dimension>,
}

pub struct BoxSpec {
    // … existing fields unchanged …
    pub glass: Option<Glass>,
}

#[serde(untagged)]
pub enum Glass { Preset(GlassPreset), Concrete(GlassSpec) }

pub enum GlassPreset { None, Frosted, Clear }

pub struct GlassSpec {
    /// Backdrop blur radius, device pixels.
    #[schemars(range(min = 0.0, max = 200.0))]
    pub blur: f32,
    /// Brightness of the inner top edge — the thing that reads as glass.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub rim: f32,
}
```

`GlassSpec` carries no tint: `BoxSpec.fill` and `fillOpacity` already composite over the blurred backdrop, and a second colour field for the same pixels is two controls for one outcome.

The IR gains one variant:

```rust
pub enum LayerEffect {
    // … Blur, Opacity, Offset, Transform, Warp unchanged …
    /// Linear alpha ramp along the group's own +y, in the group's own space:
    /// `near` at the top of its bounds, `far` at the bottom.
    ///
    /// Names no position and spreads no ink, so `reach` returns `inner` and
    /// `translated` returns `self` — `Copy` and slicing-safe by construction.
    Fade { near: f32, far: f32 },
}
```

Layout emitters, both returning ops rather than mutating:

```rust
// layout/shadow.rs — beside the contact shadow
pub(crate) fn reflection(group: &[DrawOp], body: Rect, spec: &ReflectionSpec) -> Vec<DrawOp>;

// layout/background.rs — beside with_overlays
pub(crate) fn glass(beneath: &[DrawOp], box_path: PathData, spec: &GlassSpec) -> Vec<DrawOp>;
```

### C5 — Contact Sheet (`marquee-render/src/contact.rs`)

```rust
/// The scale a thumbnail is encoded at. Fixed: the page must be byte-identical
/// for the same document, assets and version.
pub const THUMB_SCALE: f32 = 0.12;

/// One rendered frame, as the review page shows it.
pub struct Entry {
    pub locale: LocaleId,
    pub device: DeviceId,
    pub index: usize,
    pub caption: Option<String>,
    pub declared: SizePx,
    pub actual: SizePx,
    /// The worst diagnostic this frame carried, if any.
    pub severity: Option<Severity>,
    /// PNG bytes at `THUMB_SCALE`.
    pub thumbnail: Vec<u8>,
}

/// A self-contained review page, grouped by locale × device.
///
/// No timestamp, no run id, no absolute path — see the Decisions Log.
pub fn page(entries: &[Entry]) -> String;
```

And in `marquee-render/src/encode.rs`, moved up from the CLI's MCP module:

```rust
/// RFC 4648 base64, standard alphabet with padding.
pub fn base64(bytes: &[u8]) -> String;
```

### Boundary — `marquee-wasm`

```rust
impl Session {
    pub fn templates(&self) -> Vec<TemplateInfo>;
    pub fn apply_template(
        &self,
        id: &str,
        screenshots: &[String],
        current_scene_json: Option<&str>,
    ) -> Result<AppliedResponse, HostError>;
    pub fn suggest_palette(&mut self, asset_path: &str) -> Result<PaletteResponse, HostError>;
}

pub struct ExportRequest {
    // … existing fields …
    /// Build the review page from this run's frames.
    pub contact_sheet: bool,
}

pub struct ExportResponse {
    // … existing fields …
    pub contact_sheet: Option<String>,
}
```

The sheet rides the export response rather than taking a fourth method: the thumbnails come from pixmaps that exist only inside that call, and a second round trip would re-render every frame to get them back.

### C6 — Editor (`editor/src/lib/`)

```ts
// gallery/types.ts
export interface TemplateInfo {
  readonly id: string;
  readonly name: string;
  readonly description: string;
  readonly license: string;
  readonly frames: number;
}

export interface AppliedTemplate {
  readonly scene: Scene;
  readonly locksKept: readonly string[];
  /** Shown before the swap commits, never after. */
  readonly locksDropped: readonly string[];
}

export interface Gallery {
  list(): Promise<readonly TemplateInfo[]>;
  /** One thumbnail per frame, at gallery scale. */
  thumbnails(id: string): Promise<readonly Blob[]>;
  /** Produces the document; the caller commits it through the EditModel. */
  prepare(id: string): Promise<AppliedTemplate>;
  dispose(): void;
}

// edit/palette.ts
export interface PaletteSuggestion {
  readonly bg: string;
  readonly text: string;
  readonly accent: string;
  readonly muted: string;
  readonly sources: readonly ('dominant' | 'accent' | 'contrast')[];
}

export interface PaletteAction {
  suggest(assetPath: string): Promise<PaletteSuggestion>;
  /** One command, locks honoured, same BulkResult the bulk ops return. */
  commit(suggestion: PaletteSuggestion): BulkResult;
}
```

No new `EditIntent` variant: a template commits through `replaceDocument`, a palette through four `set` writes in one command. Both already exist.

**§2.4 coverage.** `glass` and `reflection` add leaves to the schema, so `editor/src/lib/manifest/hints.ts` gains their widget kind, label, group and order — otherwise Phase 3's CI coverage check fails the build, which is the mechanism working as designed.

**Traceability.** Flow 1 → `TemplateCatalog` + `templates()`/`apply_template`. Flow 2 → `Template::apply` + `Applied`. Flow 3 → `ColorSample`/`suggest` + `suggest_palette` + `PaletteAction`. Flow 4 → `glass()` + `GlassSpec`. Flow 5 → `reflection()` + `Fade` + `ReflectionSpec`. Flow 6 → `contact::page` + `Entry` + the two `ExportRequest`/`Response` fields. No contract exists without a flow behind it.

## Design Summary

Approved 2026-08-04 at Level 4. Phase 7 closes §12's last row.

**Components and layers.** Two new domain modules (`marquee-scene::templates`, `marquee-scene::palette`), one new infrastructure module (`marquee-render::contact`), one IR variant, two defaulted schema fields with their layout emitters, and one presentation module per driver. `marquee-render::analyze` and `DeviceElement.glare` were already shipped and are reused rather than rebuilt.

**Key contracts.** `TemplateCatalog::bundled()` / `Template::apply(screenshots, current) -> Outcome<Applied>`; `palette::suggest(&ColorSample) -> Suggestion` with `MIN_CONTRAST`; `LayerEffect::Fade { near, far }`; `contact::page(&[Entry]) -> String` with `THUMB_SCALE`; `encode::base64`; three additive `MarqueeSession` methods and two `ExportRequest`/`Response` fields; `Gallery` and `PaletteAction` in the editor.

**Architectural constraints held.** `marquee-scene` gains no I/O — templates are `include_str!`, as `devices.json` is. `raster/` still imports only the `DrawList` IR, and stays stateless: glass re-emits rather than reading the pixmap. The new `LayerEffect` names no position and spreads no ink, so it is `Copy` and slicing-safe by construction. No approved signature from Phases 1–6 is edited.

**Domain model.** `Scene` remains the single aggregate. `Template` is a value object in a catalog, exactly as `DeviceSpec` is. Choosing which colour becomes `bg` is a domain policy and lives in `marquee-scene`; counting pixel buckets is infrastructure and stays in `marquee-render` — which is why the sample type is defined in the domain and the renderer converts into it.

**Open questions resolved during design.** All three: the contact sheet is a local review page (L1); glass and reflection are element fields, not overlays (L2); §13.5 is CC0-1.0 as an SPDX field on every template (L4).

**Known gaps, recorded rather than deferred silently.** The glass panel duplicates the ops beneath it in the draw list — bounded by what precedes the box, and the lever to pull if a document with many glass panels misses §3.2's budget. `THUMB_SCALE` is a fixed constant with no per-run override, which is what keeps the page byte-reproducible.

**Drift check.** Complete. Four overrides, two alignments and one scope note written to `docs/spec.md` `## Links`.

## Key Files

| Path | Role |
|---|---|
| `docs/spec.md` | Canonical requirement doc — §5.4, §12, §13.5 |
| `.lattice/context/polish.md` | This context anchor doc |

### Written this phase

| Path | Component | Layer |
|---|---|---|
| `crates/marquee-scene/src/palette.rs` | ② `ColorSample`, `Slot`, `Suggestion`, `suggest`, `contrast_ratio` | Domain |
| `crates/marquee-scene/src/elements.rs` | ④ `Glass`/`GlassPreset`/`GlassSpec`, `Reflection`/`ReflectionPreset`/`ReflectionSpec` | Domain (schema) |
| `crates/marquee-scene/src/templates.rs` | ① `TemplateCatalog`, `Template::apply`, the lock carry | Domain |
| `crates/marquee-scene/templates.json` | ① three bundled CC0 documents | Domain (data) |
| `crates/marquee-render/src/layout/ir.rs` | ④ `LayerEffect::Fade`, and `retain_reaching` promoted to `pub(crate)` | Application |
| `crates/marquee-render/src/layout/shadow.rs` | ④ `concrete_reflection`, `reflection` | Application |
| `crates/marquee-render/src/layout/background.rs` | ④ `concrete_glass`, `glass`, `rim` | Application |
| `crates/marquee-render/src/layout/text.rs` | ④ `glass_panel` | Application |
| `crates/marquee-render/src/layout/device.rs` | ④ reflection emitted under the shadow | Application |
| `crates/marquee-render/src/layout/mod.rs` | ④ `with_glass`, and the backdrop threaded through `frame_art` | Application |
| `crates/marquee-render/src/raster/mod.rs` | ④ the `Fade` arm and its row-wise ramp | Infrastructure |
| `crates/marquee-render/src/contact.rs` | ⑤ `Entry`, `THUMB_SCALE`, `thumbnail`, `page` | Infrastructure |
| `crates/marquee-render/src/encode.rs` | ⑤ `base64`, moved up from the CLI's MCP module | Infrastructure |
| `crates/marquee-render/src/analyze.rs` | ② `From<&Analysis> for ColorSample` | Infrastructure |
| `crates/marquee-cli/src/mcp/tools.rs` | ⑤ calls `encode::base64`; `list_templates` reads the real catalog | Driver |
| `crates/marquee-cli/src/verbs/render.rs` | ⑤ thumbnail capture, per-frame severity, the sheet write | Driver |
| `crates/marquee-cli/src/cli.rs` | ⑤ `--no-contact-sheet` | Driver |
| `crates/marquee-wasm/src/protocol.rs` | boundary — `TemplateInfo`, `AppliedResponse`, `PaletteResponse`, export fields | Driver |
| `crates/marquee-wasm/src/session.rs` | boundary — `templates`, `apply_template`, `suggest_palette`, `contact_sheet` | Driver |
| `crates/marquee-wasm/src/shim.rs` | boundary — the five bindgen entry points | Driver |
| `crates/marquee-scene/src/diagnostics.rs` | `Severity: Deserialize`, for the round trip | Domain |
| `crates/marquee-cli/src/serve/api.rs` | ⑤ `POST /api/contact-sheet` | Driver |
| `crates/marquee-cli/src/fs/output.rs` | ⑤ `OUT_DIR` and `CONTACT_SHEET`, shared | Driver |
| `editor/src/lib/render/protocol.ts` | ⑥ four new messages, thumbnail and size fields | Presentation |
| `editor/src/worker/preview.ts` | ⑥ the four new switchboard arms | Presentation |
| `editor/src/lib/render/session.ts` | ⑥ `templates`, `applyTemplate`, `suggestPalette`, `renderThumbnail` | Presentation |
| `editor/src/lib/render/pool.ts` | ⑥ row collection, matrix ordering, the sheet write | Presentation |
| `editor/src/lib/bridge/client.ts` | ⑥ `postContactSheet` | Presentation |
| `editor/src/lib/gallery/` | ⑥ `createGallery`, cards, prepare — 9 tests | Presentation |
| `editor/src/lib/edit/palette.ts` | ⑥ `createPaletteAction`, `defaultSource` — 7 tests | Presentation |
| `editor/src/lib/ui/Gallery.svelte` | ⑥ the picker | Presentation |
| `editor/src/lib/ui/PalettePrompt.svelte` | ⑥ the four proposed swatches | Presentation |
| `editor/src/lib/app/editor.svelte.ts` | ⑥ `applyTemplate` as one `replaceDocument`, `suggestPalette` | Presentation |
| `editor/src/lib/manifest/manifest.gen.ts` | ⑥ regenerated — 385 controls, both new leaves covered | Presentation (generated) |

### Planned this phase

| Path | Component | Layer |
|---|---|---|
| `crates/marquee-scene/src/templates.rs` | ① `TemplateCatalog`, `Template::apply`, lock carry-over | Domain |
| `crates/marquee-scene/templates/*.json` | ① the bundled CC0 documents | Domain (data) |
| `crates/marquee-scene/src/palette.rs` | ② `ColorSample`, `suggest`, `contrast_ratio` | Domain |
| `crates/marquee-scene/src/elements.rs` | ④ `Glass`, `Reflection` and their presets | Domain (schema) |
| `crates/marquee-render/src/layout/ir.rs` | ④ `LayerEffect::Fade` | Application |
| `crates/marquee-render/src/layout/shadow.rs` | ④ `reflection()` | Application |
| `crates/marquee-render/src/layout/background.rs` | ④ `glass()` | Application |
| `crates/marquee-render/src/raster/mod.rs` | ④ the `Fade` arm | Infrastructure |
| `crates/marquee-render/src/contact.rs` | ⑤ the review page | Infrastructure |
| `crates/marquee-render/src/encode.rs` | ⑤ `base64`, moved up from the CLI | Infrastructure |
| `crates/marquee-wasm/src/session.rs` | boundary — three methods, two fields | Driver |
| `crates/marquee-cli/src/verbs/render.rs` | ⑤ thumbnail capture and the sheet write | Driver |
| `editor/src/lib/gallery/` | ⑥ picker, thumbnails, prepare | Presentation |
| `editor/src/lib/edit/palette.ts` | ⑥ suggest and commit | Presentation |
| `editor/src/lib/manifest/hints.ts` | ⑥ §2.4 coverage for the two new schema leaves | Presentation |
