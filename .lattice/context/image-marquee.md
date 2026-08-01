---
feature: image-marquee
requirement_doc: docs/spec.md
created: 2026-07-29
status: approved
---

# Image Marquee

> Local-first App Store / Play Store marketing screenshot generator — direct-manipulation editor over a JSON scene document, rendered by one Rust crate compiled to both wasm32 and native.

**Blueprint scope (this design session):** Phase 1 (Core) at Level 4 depth — renderer crate, sheet model, device model, text/font pipeline, CLI verbs — plus the *complete* scene schema (spec §7), because spec §12 requires the schema to settle before Phase 3. Phases 2–7 are bounded at Level 2 only, so component seams exist without over-designing unbuilt work.

## Decisions Log

<!-- Add new at bottom. Never remove. -->

| Date | Decision | Reasoning | Alternatives Considered |
|------|----------|-----------|------------------------|
| 2026-07-29 | Blueprint scope = Phase 1 + complete scene schema; later phases at L2 seams only | §12: "schema must settle before phase 3 — the inspector mirrors it, and reshaping it afterward means rewriting every control." Schema is the highest-leverage thing to get right now; Phase 1 is the crate every other phase calls | Whole product shallow (thin handoff, needs per-phase re-blueprint); Phases 1–2 (larger, defers nothing critical); Phase 1 renderer only (risks the schema churn §12 warns about) |
| 2026-07-29 | Spec copied into repo at `docs/spec.md` as the canonical requirement doc | Design-override drift notes must land in a version-controlled file; original lived in `~/Downloads`, outside git | Reference the Downloads path directly (fragile); copy read-only and log overrides only in this doc (loses spec/design traceability) |
| 2026-07-29 | Design around open questions §13.2 (emoji COLRv0) and §13.3 (Noto CJK distribution) rather than resolving them first | Both are Phase-1-timed spikes. Contracts get a font-provisioning seam and a color-glyph path that tolerate either outcome, so a spike result is a config change, not a rewrite | Verify cosmic-text emoji support before writing L4 (slower, and the seam is wanted regardless); carry forward unresolved with no seam (spike outcome could force contract changes) |
| 2026-07-29 | Three-crate workspace: `marquee-scene` (domain), `marquee-render` (app + infra), `marquee-cli` (driver) | §2.1 mandates one renderer crate; the CLI must be a separate binary; the domain must be importable without `tiny-skia` so it stays wasm-cheap and pure | Single crate with cfg features (mixes wasm/native/clap dep trees); five-crate split with `marquee-devices` / `-fonts` / `-compliance` / `-raster` (each one impl or one data table — cut) |
| 2026-07-29 | `layout/` emits a plain-data `DrawList` IR; `raster/` executes it | Geometry (homography subdivision, sheet offsets, glyph positioning) becomes unit-testable with zero pixels; a golden-PNG failure becomes diffable at primitive level rather than "some pixels moved"; confines `tiny-skia` to one module so §13.6's wgpu revisit is a backend swap. Directly serves constraint #3 (determinism), whose enforcement mechanism is golden-image testing | Draw straight into `tiny-skia` while walking `ResolvedScene` — less code now, but geometry testable only through golden images and rasterizer choice spread across the module |
| 2026-07-29 | `raster/` may import only the `DrawList` IR from `layout/`, never `ResolvedScene` or `Scene` | Keeps the clean-architecture boundary enforceable inside a single crate, which is what allows §2.1's "one renderer crate" to coexist with layered structure | Separate `marquee-raster` crate to make the boundary compiler-enforced (one implementation, contradicts §2.1 wording) |
| 2026-07-29 | Device catalog is embedded JSON (`include_str!`) deserialized via the same serde types as the scene, plus optional `/data/devices/*.json` additions | Consistent with constraint #7 (JSON is source of truth); §13.7 device-rule changes and user-added devices land without a rebuild | Rust const structs (compile-time checked, but catalog stops being JSON-expressible and every device needs a release); embedded JSON with no override |
| 2026-07-29 | No domain events in the model | One aggregate (`Scene`), no cross-aggregate consistency requirement, no async messaging anywhere in the spec. DDD prescribes events for cross-aggregate eventual consistency — there is no second aggregate to be eventually consistent with | Emit events on scene mutation for the editor's undo stack (undo is a command-pattern concern in TS per §8.5, not a domain event concern) |
| 2026-07-29 | Slice the sheet on the **op list** (`DrawList::frame_view(i)`), not on pixels | Rendering a full-sheet pixmap then cutting it costs ~151 MB for one 10-frame iPhone 6.9" set and is inherently single-threaded — the opposite of §3.3's frame-level parallelism. Op-list slicing gives each worker a small op list and one whole frame, matching §5.1's closing requirement | Render whole-sheet `Pixmap` then slice pixel regions (memory blowup, unparallelizable) |
| 2026-07-29 | Locale is a resolve-time input: `resolve(scene, locale, device)`, one `Scene` → N `ResolvedScene` | §11 keeps layout in `scene.json` and strings in `strings/{locale}.json`; baking locale into `Scene` would mean N scene documents to keep in sync | Locale baked into `Scene` at load; per-locale scene files |
| 2026-07-29 | `marquee validate` runs the full pipeline **minus raster and encode** | Coverage misses and `autoFit` overflows are only knowable after layout, and layout costs no pixels — so validation is exact rather than approximate, and reuses the production path instead of a parallel checker that can drift | Separate lightweight schema-only validator (would miss the §6.4 coverage failures that are the point); full render then inspect output (slow, and CI would pay raster cost to learn nothing extra) |
| 2026-07-29 | RFC 7386 merge patch applies to `serde_json::Value`, then re-deserializes into `Scene` | Merge-patch `null` means *delete this key*; once typed, `Option<T>` cannot distinguish "absent" from "explicitly null", so applying to typed structs silently loses delete semantics | Apply patch to typed `Scene` structs (loses null-as-delete); custom patch format instead of RFC 7386 (spec §7.1 mandates 7386) |
| 2026-07-29 | Locks are stripped from the patch **before** application, not reconciled after | Stripping after application requires diffing pre- and post-patch documents to discover what changed; stripping before is a direct JSON Pointer filter and yields the `Vec<StrippedPath>` the AI panel reports back (§9.1) | Apply then revert locked paths (needs a diff, and transiently violates the lock) |
| 2026-07-29 | Missing asset → placeholder ops + `Diagnostic::Error`; the driver decides fatality | One layout path serves both consumers: CLI `render`/`validate` exit non-zero, while the Phase-3 editor draws a placeholder for a shot the user hasn't dropped in yet. Preserves "no logic the other lacks" (§4.1) | Hard `Err` in the pipeline (forces the editor into a second, more forgiving path); warning + skip the element (a device-less screenshot could ship — the failure class §6.4 exists to prevent) |
| 2026-07-29 | Pipeline error model is `Outcome<T> { output: Option<T>, diagnostics: Vec<Diagnostic> }`, not `Result<T, Vec<Error>>` | Constraint #13 requires degrade-don't-refuse; a partially broken AI draft must still preview. One ordered `Vec<Diagnostic>` carrying severity + JSON Pointer + fix hint means warnings cannot be dropped at a `?`, and the MCP layer gets the JSON Pointer paths §9.2 promises | Idiomatic `Result` + side-channel warnings (better `?` ergonomics, but all-or-nothing output and warnings leak away at each early return) |
| 2026-07-29 | `AssetProvider` port splits into `meta(id)` and `pixels(id)` | Layout re-runs on every slider tick but only needs `{w, h, color_space}`; keeping pixels behind a second call is what stops §8.6's boundary from re-shipping a multi-MB screenshot per frame | Single `get(id) -> Bitmap` (simpler port, but couples layout to bitmap transfer cost) |
| 2026-07-29 | Semantic and concrete forms share one `#[serde(untagged)]` enum per property type (`Pose`, `Position`, `Dimension`, `ColorRef`, `FontRef`) | Makes §8.2 preset expansion mechanical instead of a special case per property: expansion is a variant swap within the same type, so the JSON slot never changes shape and the schema stays single-valued | Parallel `pose` / `poseConcrete` fields (two sources of truth); string-only with runtime parsing (loses schema expressiveness and TS type generation) |
| 2026-07-29 | Unknown keys collected by walking the generated JSON Schema over `serde_json::Value` before typed deserialization | Gives path-accurate `UnknownKey` diagnostics for free and reuses the schema §7 already publishes at `/api/schema`. Spec §7 suggested serde-level collectors, which would need `#[serde(flatten)] extra` on ~40 structs — noisy and easy to omit on a new type | `#[serde(flatten)] extra: Map<String, Value>` on every struct (repetitive, silently forgotten on new types); `deny_unknown_fields` (violates constraint #13) |
| 2026-07-29 | One `FrameSpec` type serves both `defaults` and each `frames[i]`; all fields `Option<T>` | The cascade is FrameSpec-over-FrameSpec, so `defaults` can express exactly what a frame can — no capability gap between the two, and no second type to keep in sync as the schema grows | Separate `Defaults` and `Frame` types (drift risk: a field added to one and not the other silently breaks the cascade) |
| 2026-07-29 | `DrawOp::Layer { ops, effect }` — recursive grouped ops with blur/opacity/offset | Shadows, backdrop blur (§5.4 overlays) and the §5.3 contact shadow all need "draw this group offscreen, then transform it." One recursive op covers all three; a flat op list would need a special case per effect | Flat op list with `Blur { region }` operating on already-drawn pixels (needs implicit offscreen state in raster, breaking its statelessness); separate shadow ops per element type |
| 2026-07-29 | `LayoutReport` dropped; coverage misses travel as `Diagnostic`, computed values as `LaidOutSheet::computed` (JSON Pointer → `ConcreteValue`) | A separate report meant two reporting channels for the same failures, which drift. Diagnostics already carry severity + path + fix hint (exactly §6.4's report), and `computed` is what §8.2's write-back needs — different purpose, so different structure | `LayoutReport { coverage_misses, autofit_results, overflows }` alongside diagnostics (duplicate channel for coverage) |
| 2026-07-29 | Host port is `AssetSource::bytes` (encoded file bytes); decode + P3→sRGB happen in-crate via `AssetCache` | If the host decoded, the browser's decoder and `image`'s decoder would disagree and constraint #3 (byte-identical output) breaks. Keeping decode inside the crate is the only way one codebase can guarantee both targets agree. L3 Flow G's cheap-`meta` property is preserved by a header-only read | `AssetProvider { meta, pixels }` with host-side decode (fast in browser via `ImageBitmap`, but wasm and native would diverge on any subtle decoder difference) |
| 2026-07-29 | Font *provisioning* (`fonts add`, subset fetching) stays in the driver; `FontProvider` only supplies bytes | Keeps the §13.3 distribution question entirely outside the renderer — whichever answer wins (fetch / vendor / user-supplied), it changes one driver impl and no contract | `FontProvider::fetch_subset()` on the port (would put a network dependency in the renderer's interface, which constraint #10's spirit and §13.3's concern both argue against) |
| 2026-07-29 | Determinism enforced at type level: `BTreeMap`/`BTreeSet` everywhere, in-crate xorshift PRNG (not `rand`), `f32`-only geometry, `DrawList: PartialEq` | Constraint #3 is unenforceable by intent alone. `HashMap` order is per-process random; `rand`'s algorithm is not version-stable; mixed `f32`/`f64` intermediates round differently by ABI. Each of these would break byte-identical output in a way no golden test catches reliably | Rely on golden-image tests to catch non-determinism after the fact (catches it late, in the hardest place to debug) |
| 2026-07-29 | `SceneStore` and `OutputSink` are separate ports | Loading/saving the scene document and writing export artifacts are different responsibilities with different lifetimes; the WASM driver implements the first and not the second | One `SceneStore` with `write_output` (spans two concerns, forces the wasm driver to stub a method it never uses) |
| 2026-07-29 | L1 keeps "edit by hand" (cap. 2) and "scene as one document" (cap. 3) as separate capabilities | Different consumers: cap. 2 is the human at a slider; cap. 3 is what makes a template, a hand-written file, and an LLM first-class *without a parallel API* (§2.3). Merging would drop the constraint that drives §7 and §8.2 | Fold cap. 3 into cap. 2 as an implementation detail of editing |
| 2026-07-29 | Design approved at Level 4. Status set to `approved` — ready for implementation. Requirement-spec drift check complete; 7 overrides written to `docs/spec.md` `## Links` | L1–L4 all persisted, every L3 flow maps to at least one contract, no contract exists without an L3 flow behind it | — |
| 2026-07-31 | *Implementation, domain layer.* `ColorRef` and `FontRef` use hand-written `Deserialize` rather than `#[serde(untagged)]` | `theme.palette` keys are bare (`"bg"`), while references carry the sigil (`"@bg"`). Untagged would require `TokenName` to accept a leading `@`, giving the type two meanings. Discriminating on the sigil keeps one. JSON shape and Rust variants are exactly as L4 specifies | Make `TokenName` carry the `@` everywhere, so palette keys become `"@bg"` (changes the §7 document shape); untagged with a separate `PaletteKey` type (two near-identical newtypes) |
| 2026-07-31 | *Implementation.* `SheetSpec` gains `overlays`, a sibling of `background`, and `ShadowSpec` gains a preset form (`Shadow = Preset \| Concrete`); `Anchor` is an alias of `NamedRegion` | Three things §7's own example uses that L4 could not express: a sheet-wide overlay stack, `"shadow": "soft"`, and `"anchor": "top"`. The shadow pairing applies the blueprint's own "semantic and concrete share one untagged enum" decision to a field it had missed; `Anchor` reuses the nine-region vocabulary rather than inventing a parallel one | Nest `overlays` inside each `Background` variant to match the example literally (loses the overlay stack whenever the fill type changes, and repeats the field seven times) |
| 2026-07-31 | *Implementation.* `DiagnosticCode` gains `MalformedJson` and `InvalidValue` | The L4 code list had no way to report "these bytes are not JSON" or "this value does not fit the schema" — both are reachable on the first line of the pipeline. Kept distinct from `UnknownKey`, which degrades; these two stop the parse because there is nothing to degrade to | One combined `Malformed` code (loses the distinction between a syntax error with no path and a typed failure that has one) |
| 2026-07-31 | *Implementation.* The unknown-key schema walker filters `oneOf`/`anyOf` branches by applicability — declared type, plus `const` discriminators — before choosing the branch that complains least | Every `Option<T>` compiles to `anyOf: [T, {"type":"null"}]`, and the null arm describes nothing, so it never complains and would win every contest. Unfiltered, the walker reported unknown keys at the document root and nowhere else. `const` matching also makes tagged-enum variant selection exact rather than a guess | Score branches without filtering (silently misses every nested unknown key — caught only because a test asserted the path); require a hand-maintained discriminator list per union (drifts from the schema) |
| 2026-07-31 | *Implementation.* A frame-scoped merge patch is applied to the frame element, not to a null-padded array | L3 Flow E normalizes `{"frame": 2, "patch": {…}}` to `{"frames": [null, null, {…}]}`. RFC 7386 has no array-index semantics — arrays replace wholesale — so that normalization would replace a ten-frame set with a three-element array and destroy frames 0 and 1. Targeting the element is what the normalization was describing | Implement the literal normalization (destroys sibling frames); define a non-standard "null means keep" array rule (diverges from RFC 7386, which §7.1 mandates) |
| 2026-07-31 | *Implementation.* Every `Option` field carries `skip_serializing_if = "Option::is_none"` | `None` otherwise serializes as `null`, and the cascade is a merge patch where `null` means *delete* — so a frame silently erased every default it did not restate. Also keeps saved documents to what the author actually wrote rather than ~40 nulls per frame | Filter nulls out of the serialized form before cascading (a second place to forget, and saved documents still carry the nulls) |
| 2026-07-31 | *Implementation.* The `defaults` cascade reuses the merge-patch implementation | "A frame overrides only what differs" *is* merge-patch semantics. Sharing the function means the cascade cannot drift from the patch path, and neither can silently stop covering a field the schema gained | Hand-written field-by-field cascade per type (four types today, and every schema addition is a chance to forget one) |
| 2026-07-31 | *Implementation.* `ResolvedScene` reuses the document's own types with a documented, tested variant guarantee, rather than a parallel set of concrete types | The schema's central decision is that a semantic form and its concrete form share one type, so expansion is a variant swap and the JSON slot never changes shape. Parallel `Resolved*` types would have meant ~15 near-duplicates and a second definition of every field to keep in sync — and §8.2's write-back wants values in the original slots anyway | A fully concrete parallel type tree (the type system would prove concreteness, at the cost of duplicating the whole schema and of a conversion layer between them) |
| 2026-07-31 | *Implementation.* Token resolution is checked by walking the serialized document for `@`-prefixed strings, not by traversing the typed tree | A typed walk must visit each of ~30 places a `ColorRef` or `FontRef` can appear and silently stops covering the schema the first time a field is added without updating the walker. The cost — a font token used where a colour belongs passes this check — is paid at resolution, which is the stage that knows what each slot wants | Typed traversal of every colour- and font-bearing field (precise about kind, decays on every schema addition) |
| 2026-07-31 | *Implementation.* `Provenance::Preset` holds `String`, not `&'static str` as L4 wrote | The preset name is read back out of the document at expansion time, so it cannot be `'static` without leaking or interning. No caller benefit either way | Intern preset names into a static table (a table to maintain for no gain) |
| 2026-07-31 | *Implementation.* `devices.json` ships two provisional entries, clearly labelled, with the loader and override path complete | §13.7 is unresolved and says to confirm Apple's current rules before hardcoding; inventing store-mandated pixel dimensions is exactly the failure constraint #14 exists to prevent. Replacing the numbers is a data edit, not a code change, so components that resolve against a catalog were not blocked | Block the layer until the device rules are confirmed (stops work on eight other components for one data table) |
| 2026-07-31 | *Review fixes.* A fully stripped patch is the **empty object**, never `Value::Null` | A lock covering the whole patch target used to strip the patch to null, which RFC 7386 reads as *delete* — so locking a frame and patching it destroyed the frame and failed the re-parse. An empty object merges as a no-op, which is what a fully locked patch means. The existing tests all locked *descendants* of the target, so the early-return branch was never exercised | Detect the fully-stripped case at the call site and skip the merge (the same rule expressed in two places, and every future caller has to remember it) |
| 2026-07-31 | *Review fixes.* `DiagnosticCode` gains `MissingStoreSize` and `ConflictingFields { ignored, in_favour_of }`; `parse::parse_value` added | Compliance was reporting "no store size declared" as `DimensionMismatch { expected: x, got: x }`, which reads as nothing being wrong. `ConflictingFields` makes the `text`-plus-`key` case visible instead of silently discarding authored content — the doc comment already claimed it did. `parse_value` lets the patch path re-parse a merged `Value` directly rather than serializing to a string and back | Reuse existing codes for both cases (a code that does not describe what happened is worse than a new variant); drop the doc comment's claim instead of implementing it (leaves silent loss of authored text) |
| 2026-07-31 | **Amended by the Phase 3 design** ([[inspector]]), per that doc's constraint #5. Three additive contract changes: `Meta.locks`, `Meta.origins` + `SemanticOrigin`, and `LaidOutSheet.bounds`, plus `Scene::locks()` and `Scene::prune_metadata()` | The inspector's main thread has no bitmap and no layout, so hit-testing and snapping need published bounds; §8.5 locks and §8.2 revert affordances must survive reload and sharing, so both are document state. All three are additive and defaulted — no Phase 1 signature is edited, existing scenes stay valid, existing callers still compile. §12's "schema must settle before phase 3" is about not *reshaping* it | Sidecar lock/origin files outside the schema, and a `hit_test(point)` round-trip instead of published bounds — both rejected in [[inspector]]'s Decisions Log with full reasoning |
| 2026-07-31 | *Implementation, layer 2 — **bug fix in layer 1**.* Sigil-less semantic forms (poses, named regions, `"x y"` pairs) are expanded in a **typed** pass after each frame is deserialized; the untyped walk now rewrites `@token` strings only | The untyped walk rewrote any string that *parsed* as a preset or a region, wherever it appeared — so `"layout": "hero-crop"` became pose angles, `"anchor": "top"` became a coordinate pair, and a caption reading "center" was replaced by `{x, y}`. Spec §7's own example stopped resolving, which is how this surfaced. Tokens keep the untyped walk because `@` marks them unambiguously; bare strings carry no such marker and need the slot's type | A denylist of field names that must stay strings (fragile in the other direction — every new string field is a new bug); consulting the generated JSON Schema at each path (decay-proof, but a schema walker for what nine typed slots express directly) |
| 2026-07-31 | *Implementation, layer 2.* `cosmic-text` and `fontdb` are **not** used: `rustybuzz` shapes, `ttf-parser` supplies `cmap` coverage and metrics, both called directly | `cosmic-text`'s value is font matching and fallback through `fontdb`, which constraint #4 forbids and L3 Flow C replaces with an owned, explicitly ordered chain. Keeping it would ship a dependency whose main feature is disabled, with two line-breaking systems overlapping. Recorded as a §3 override in `docs/spec.md` `## Links` | Keep `cosmic-text` and feed it one face at a time from our own `resolve_cluster` (no spec override, but a disabled dependency and duplicated layout) |
| 2026-07-31 | *Implementation, layer 2.* `standalone` frames are handled by emitting shared sheet art **per contiguous span** of participating frames, rather than by teaching `frame_view` about them | `DrawList::frame_view` then stays purely geometric — an op reaches a frame or it does not — and the L4 signature `DrawList { sheet, ops }` needs no per-op space tag. `continuous: false` falls out of the same mechanism as spans of length one | `standalone: BTreeSet<usize>` on `SheetGeometry`, read during slicing (adds slicing state that one document feature uses); a `space` tag on every op (a field on seven variants for one rule) |
| 2026-07-31 | *Implementation, layer 2.* `GlyphRun` carries `bounds: Rect`, and `FontSet::shape` returns `ShapedRun { glyphs, advance }` rather than L4's `Vec<PositionedGlyph>` | Slicing runs in `frame_view`, which has no `FontSet`, so a run's extent must travel with it; line breaking and `autoFit` need the advance shaping already computed. Both are values layout holds — recomputing them downstream would be a second implementation of the same measurement | Re-measure inside `frame_view` by passing it a `FontSet` (couples slicing to fonts, re-shapes on every slice); derive the advance from the last glyph (wrong by one advance, and blind to trailing letter-spacing) |
| 2026-07-31 | *Implementation, layer 2.* Three additive changes to the L4 IR: `DrawOp::Pattern`, `Paint::Image { adjust: ImageAdjust }`, and `LayerEffect::Transform(Affine)` | Each is a §5.4 / §8.3 property the L4 op list could not express: pattern backgrounds, image `brightness`/`saturation`, and `TextBlock.rotation`. `Pattern` travels as parameters rather than as ~6,600 primitives per frame, following `Noise`'s precedent for procedural figures. No existing variant changed shape | Emit patterns as individual shapes (unreadable draw lists, expensive slicing); leave the adjustments and rotation unimplemented (the fields exist in the schema, so documents would render visibly wrong with no diagnostic) |
| 2026-07-31 | *Implementation, layer 2.* Shadow presets expand in `layout/shadow.rs`, not in the domain's resolver | The resolver expands strings found in the document, and `"soft"`, `"hard"` and `"none"` are ordinary caption words — the same collision that broke poses and regions. Expanding from the typed `Shadow` slot has no such ambiguity, and `ShadowPreset::Contact` reads `elevation`, which is layout's business anyway | Teach the resolver the shadow presets as well (re-opens the collision the typed pass just closed) |
| 2026-07-31 | *Implementation, layer 2.* Port diagnostics are raised with the empty pointer and stamped by the caller, via `Outcome::attributed_to(path)` | An `AssetSource` knows a file is missing but not that it was named at `/frames/2/device/source`, and §9.2 promises the pointer. Stamping at the one call site that knows (`Pass::asset`) keeps the port signatures as L4 approved them and still gives every asset diagnostic an accurate path | Pass the `JsonPointer` into `AssetCache::meta` and `AssetSource::bytes` (changes two approved signatures so a port can carry a value it never reads) |
| 2026-07-31 | *Implementation, layer 2.* A device with a non-flat pose renders flat and reports `DiagnosticCode::UnsupportedFeature` | §12 places 3D pose in Phase 4, but the field is in the schema now, so a document can ask for what this build does not draw. Output differing from the document is what constraint #13's degrade-and-report model exists to surface — silence ships a screenshot that looks wrong for a reason nobody can see | Flatten the pose silently (a document/output difference with no signal); refuse to render a posed device (constraint #13 forbids refusing) |
| 2026-07-31 | *Implementation, layer 2.* Display P3 is detected from the ICC `rXYZ` red colorant, not from the profile's description string | Descriptions are free text — localized, vendor-specific, absent from many valid profiles — while the red primary is the number that decides whether §5.5's conversion is needed. Nearest-primary classification also degrades sensibly for profiles that are neither sRGB nor P3 | Match `"Display P3"` in the description (fails on any profile that spells it differently); trust the file extension (says nothing about colour) |
| 2026-07-31 | *Implementation, layer 2.* Layout-preset geometry (band fractions, margins) and the shadow-preset table are **tuning data**, each in one labelled table | L4 fixed the preset *names* but never their proportions, and numbers must exist for anything to render. Keeping each set in one place makes "caption-top sits too high" a one-line edit — the same status the pose-angle table already holds in the domain | Derive bands from the device aspect ratio (a formula nobody can tune by eye); leave presets unimplemented pending agreed numbers (nothing renders) |
| 2026-07-31 | *Implementation, layer 2.* Noto Sans Regular is vendored at `crates/marquee-render/fonts/` with its OFL licence, and §7's example document now lives at `docs/examples/spec-section-7.json`, read by both crates' tests | Coverage, shaping and metrics are exactly where a synthetic fixture would agree with the code and disagree with reality, so the tests measure a real face — the one §6.3 bundles as the Latin sans. Two copies of the example would drift, and the drift would read as one crate matching a spec the other had stopped matching | Generate a font in test code (a font builder to maintain, testing itself as much as the renderer); read a system font in tests (non-portable, and constraint #4 says the product never does) |

| 2026-07-31 | *Review fixes, layer 2.* Shaping holds parsed faces for the life of a pass (`FontSet::shaper()` -> `Shaper<'a>`), and line measurement is memoized per (text, size) by a `Measurer` | `balance: true` cost 48.7 ms per three-frame sheet against §3.2's 16.7 ms budget: `balanced_width` bisects line breaking, `autoFit` bisects that, and every shaped run re-parsed the face. Holding the parsed face is possible because it borrows bytes the `FontSet` already owns. Measured after: 11.1 ms with balance, 1.5 ms without. Frame-level dirty tracking means the preview pays roughly a third of that per edit | Cache the parsed face inside `FontSet` (self-referential — needs `self_cell` or an owned-face crate for what borrowing gives free); drop `balance` until Phase 5 (a schema field that silently does nothing) |
| 2026-07-31 | *Review fixes, layer 2.* `bezelWidth` and `cornerRadius` percentages resolve against the catalog's screen width, not the layout slot; `PositionedGlyph` moved from the IR to `fonts`; unshapeable faces are rejected in `add_face`; one `FontSet::face()` accessor replaces five bare index expressions | Four defects the review found, each silent in its own way: a `"2%"` bezel was scaled twice and drew wrong; `ir` and `fonts` imported each other, which the IR-as-shared-kernel decision exists to prevent; a face that parsed but could not shape made a caption vanish with no diagnostic; a `FontId` from another set indexed into the wrong face or panicked with no explanation | Leave percentage overrides slot-relative and document the quirk (a coordinate space nobody can reason about); return `Outcome` from `shape` (ripples the error model through line breaking for a case `add_face` can rule out entirely) |


## Design: Level 1 -- Capabilities

Approved 2026-07-29. "Phase 1?" marks which capabilities this blueprint carries to L4 contracts; the others get L2 seams only.

| # | Capability | Phase 1? |
|---|---|---|
| 1 | **Produce store-compliant screenshot sets.** Raw screenshot in, PNGs out at exact required dimensions, alpha flattened, sRGB, 8-bit — rejected on mismatch, never silently resized. | Yes — core |
| 2 | **Edit every visual property by hand.** Drag, slider, nudge, color picker, undo. Nothing reachable only through a preset, template, or the AI. | No — Phase 3 |
| 3 | **Treat the scene as one document.** The same JSON a human, template, or model writes; GUI and raw JSON bidirectionally synced; semantic values expand to concrete on first human touch. | Yes — schema |
| 4 | **Regenerate headlessly and gate CI.** Same binary renders devices × locales and fails the build on dimension, alpha, or missing-glyph violations rather than letting App Store Connect find them. | Yes — core |
| 5 | **Optionally start from an AI draft.** Description → scene draft, applied as one undoable edit, locked properties excluded. | No — Phase 6 |

**Explicit non-capabilities** (spec §1 Non-goals): freeform vector editing, layers panel, plugin ecosystem, App Preview video, accounts/telemetry/cloud/pro tier, local LLM inference, `file://` support, any server-side rendering.

## Design: Level 2 -- Components

Approved 2026-07-29. Clean architecture (default mode — no `architecture_mode` in config). Greenfield: no existing infrastructure to integrate with.

### Crate layout

```
Image-Marquee/
  Cargo.toml                    workspace
  crates/
    marquee-scene/              DOMAIN        no tiny-skia, no I/O, no wasm
    marquee-render/             APP + INFRA   THE renderer crate (§2.1)
    marquee-cli/                DRIVER        clap; same binary as future serve
  crates/  (later-phase seams, L2 only)
    marquee-wasm/               DRIVER        cdylib, wasm-bindgen (Phase 2)
    marquee-server/             DRIVER        axum + MCP (Phase 2 / 6)
```

### Components

| # | Component | Layer | Owns |
|---|---|---|---|
| 1 | **Scene Domain** `marquee-scene` | Domain | `Scene` aggregate + value objects, device catalog, lock set, merge-patch application, unknown-key collector, store-compliance rules, `SceneStore` port. Contains the **Resolver** domain service. |
| 2 | **Layout Engine** `marquee-render::layout` | Application | `ResolvedScene` + font metrics + asset dimensions → `DrawList`. Sheet math, frame slicing offsets, homography subdivision, text run positioning, shadow/extrusion quads. Zero pixels touched. |
| 3 | **Raster Backend** `marquee-render::raster` + `::encode` | Infrastructure | Executes a `DrawList` into a `Pixmap` via `tiny-skia` + `swash`; encodes to compliant PNG (alpha flatten, sRGB, 8-bit, non-interlaced). Knows nothing of frames, captions, or poses. |
| 4 | **Host Providers** ports + per-target impls | Ports (app/domain) → impls (infra) | `FontProvider`, `AssetProvider` (application-layer ports), `SceneStore` (domain-layer port). Native impls read the filesystem; wasm impls serve host-uploaded bytes. |
| 5 | **Drivers** `marquee-cli` | Presentation | clap verbs `render / validate / init / devices / fonts`. Composes providers, calls the pipeline, translates results to exit codes and reports. No logic the WASM driver lacks. |

**Resolver** sits inside C1 rather than standing alone (same crate) but is load-bearing twice: the renderer calls it for concrete values, and the Phase-3 inspector calls the *same* code for §8.2 preset expansion.

### Dependency direction

```
   ┌─────────────────────────── DRIVERS (presentation) ───────────────────────────┐
   │  marquee-cli          [Phase 2] marquee-wasm        [Phase 2] marquee-server │
   │      │                              │                              │        │
   │      └──── supplies impls of ───────┴──────────────────────────────┘        │
   └──────────────────────────────────┬───────────────────────────────────────────┘
                                      │ FontProvider · AssetProvider · SceneStore
                                      ▼
   ┌───────────── marquee-render ─────────────────────────────────────────────────┐
   │   layout/   APPLICATION   ResolvedScene ──▶ DrawList                        │
   │      │  declares FontProvider / AssetProvider ports                          │
   │      ▼  DrawList (plain data: quads, glyph refs, asset refs, paint)          │
   │   raster/  encode/   INFRASTRUCTURE   DrawList ──▶ Pixmap ──▶ PNG bytes      │
   └──────────────────────────────────┬───────────────────────────────────────────┘
                                      │ depends on
                                      ▼
   ┌───────────── marquee-scene ── DOMAIN ────────────────────────────────────────┐
   │   Scene aggregate · value objects · DeviceCatalog · LockSet · MergePatch     │
   │   Resolver (domain service) · Compliance rules · SceneStore port             │
   │   imports: serde, schemars, math. NOT tiny-skia. NOT fs.                     │
   └──────────────────────────────────────────────────────────────────────────────┘
```

`raster/` may import only the `DrawList` IR from `layout/` — never `ResolvedScene`, never `Scene`. That internal boundary is what keeps the layering real inside one crate.

### Domain model (DDD classification)

| Kind | Members |
|---|---|
| **Aggregate root** | `Scene` — invariants: schema version supported, every `device` id resolves in the catalog, every `@token` resolves in `theme`, frame count ≥ 1, referenced locale keys exist |
| **Entity** | `Frame` — identity is its slot in the sheet; carries per-frame overrides and `standalone` |
| **Value objects** | `Pose`, `Position`, `Length` (px \| percent \| auto), `Inset`, `Size`, `ColorRef` (hex \| `@token`), `FontRef`, `DeviceId`, `LocaleId`, `Seed`, `FramePath` (JSON Pointer), `Coverage` (bitset) |
| **Read-only registry** | `DeviceCatalog` — single place device knowledge lives (§13.7) |
| **Derived, not persisted** | `Sheet` (geometry projection of `Scene`), `ResolvedScene`, `DrawList` |
| **Domain events** | **None.** One aggregate, no cross-aggregate consistency, no async messaging in the spec. Events here would be ceremony with no consumer. |

### Components challenged and cut

| Candidate | Verdict |
|---|---|
| `marquee-devices` crate | **Cut.** Device knowledge is data, not a crate. Module inside `marquee-scene`. |
| `marquee-fonts` crate | **Cut.** Coverage + ordered fallback is a module of `marquee-render`; only *provisioning* needs a port, and that port belongs with its consumer. |
| `marquee-compliance` crate | **Cut.** Pre-render rules are domain; encode-time flattening is the encoder. A crate would split one rule across two places. |
| `marquee-raster` crate | **Cut.** One implementation, and it contradicts §2.1's wording. Module with an enforced boundary instead. |

## Design: Level 3 -- Interactions

Approved 2026-07-29. Scope: Phase 1 flows at full depth; Flows F and G are later-phase seams included because they shape Phase 1 contracts.

### Flow A -- `marquee render scene.json --devices all` (the spine)

```
 CLI ─▶ SceneStore ─▶ Scene ─▶ Resolver ─▶ [AssetProvider, FontProvider] ─▶ layout ─▶ raster ─▶ encode ─▶ out/
```

| # | Step | Data crossing the boundary |
|---|---|---|
| 1 | CLI → `SceneStore::load` | path → raw bytes |
| 2 | → deserialize | raw bytes → `Scene` + `Vec<UnknownKey>` (warnings, never fatal — constraint #13) |
| 3 | → `Scene::check_invariants` | `Scene` → `Vec<Diagnostic>` with JSON Pointer paths |
| 4 | → `Resolver::resolve(scene, locale, device)` | `Scene` + `LocaleId` + `DeviceId` → `ResolvedScene` (defaults cascaded, `@tokens` expanded, poses concrete, `%`→px). **Not** `autoFit` — that needs font metrics. |
| 5 | → `AssetProvider::meta(id)` | `AssetRef` → `AssetMeta { id, w, h, color_space }`. Metadata only; pixels stay put. |
| 6 | → `FontProvider::load(families, fallbacks)` | family list → `FontSet` (font bytes + per-font `Coverage` bitset) |
| 7 | → `layout::sheet(resolved, &FontSet, &[AssetMeta])` | → `DrawList` (sheet-space) + `LayoutReport { coverage_misses, autofit_results, overflows }` |
| 8 | → `DrawList::frame_view(i)` | sheet-space ops → `FrameDrawList` (ops clipped to frame rect, translated by `-i × frameWidth`) |
| 9 | → `raster::render(frame_view, scale, &FontSet, &AssetPixels)` | → `Pixmap`. First point where megabytes of screenshot are touched. |
| 10 | → `encode::png(pixmap, ComplianceProfile)` | → PNG bytes; asserts alpha flattened, sRGB, 8-bit, non-interlaced, exact dimensions |
| 11 | → `SceneStore::write_output` | bytes + `out/{locale}/{device}/{n}_{slug}.png` (fastlane naming) |

Locale is a **resolve-time input**, not baked into `Scene` — one `scene.json`, N resolutions (§11).

### Flow B -- sheet → frames (§5.1)

Layout runs **once** over the whole sheet. Slicing happens on the **op list**, not on pixels.

```
sheet-space DrawList          frame_view(2)              worker 2
┌──────┬──────┬──────┬──────┐  ┌──────┐                  ┌──────┐
│ f0   │ f1   │ f2   │ f3   │─▶│ f2   │ ops ∩ rect,    ─▶│Pixmap│─▶ transferable
│  ~~~~gradient spans~~~~~  │  │ ~~~  │ translate      │ │      │   ArrayBuffer
└──────┴──────┴──────┴──────┘  └──────┘ −2×frameWidth  └──────┘
```

- `space: "frame"` ops are emitted already offset by frame index; `space: "sheet"` ops span boundaries and are clipped per view.
- `standalone: true` frames are excluded from shared sheet-space ops and carry their own background ops.
- Each worker receives a small op list, not a pixmap — satisfies §3.3 with no `SharedArrayBuffer`.

### Flow C -- font fallback and coverage (§6.3, §6.4)

```
FontProvider::load ──▶ per font: parse cmap ──▶ Coverage bitset, cached by content hash

layout, per text run:
  1. segment text into grapheme clusters
  2. for each cluster:  declared family
                        └▶ theme.fallbacks[0] ─▶ [1] ─▶ [2] …   EXPLICIT ORDER, never fontdb iteration
                           └▶ emoji font, if cluster has Emoji_Presentation
  3. first font whose Coverage ⊇ cluster codepoints wins
  4. none? ─▶ push CoverageMiss{frame, locale, text, codepoints} + emit .notdef ops (renders, never panics)
  5. split run at font changes ─▶ one GlyphRun per (font, style) span
  6. rustybuzz shapes each run ─▶ positioned glyph ids
```

Color-emoji clusters produce `GlyphRun { color: true }` so `raster/` selects the COLR/bitmap path. That flag is the §13.2 seam.

### Flow D -- `marquee validate` = the pipeline minus raster

```
load → deserialize → invariants → compliance rules → resolve
     → asset meta → fonts → layout (∀ locale × ∀ device)
     ─── STOP. no raster, no encode. ───
     → aggregate Vec<Diagnostic> → preflight report → exit code
```

Exit non-zero on any `Error`; `Warning` (unknown keys, >10 frames per §5.5) reports without failing. Same `LayoutReport` the editor renders as a filmstrip badge (§6.4).

### Flow E -- merge-patch with locks (§7.1, §8.5)

```
1. normalize    {"frame": 2, "patch": {…}}  ─▶  {"frames": [null, null, {…}]}
2. strip locks  LockSet (JSON Pointers) ✂ patch   ─▶ Vec<StrippedPath> reported back
3. apply        RFC 7386 merge onto serde_json::Value   ← NOT onto typed structs
4. re-parse     Value ─▶ Scene + Vec<UnknownKey>
5. re-validate  invariants; on fatal ─▶ Err, pre-patch Scene untouched
```

### Flow F -- resolver, two consumers (§8.2) [Phase 3 seam]

```
renderer:  resolve(scene, locale, device)   ─▶ ResolvedScene                  (whole document)
editor:    expand_at(scene, path)           ─▶ (ConcreteValue, Provenance)    (single path)
```

`Provenance` records which semantic source produced the value — `Preset("iso-left")`, `Token("@accent")`, `Auto` — which is what the inspector's "modified dot + revert arrow" reads.

### Flow G -- asset cache (Phase 2 seam, shapes the port now)

| Method | Consumer | Payload |
|---|---|---|
| `meta(id)` | layout | `{ w, h, color_space }` |
| `pixels(id)` | raster | full bitmap |

Layout re-runs on every slider tick and only ever asks for `meta` — which is what keeps §8.6's boundary cheap. Content-hash keying means the host uploads once.

## Design: Level 4 -- Contracts

Approved 2026-07-29. Rust. Signatures and types only. Every item traces to an L3 flow; see the coverage check at the end of this section.

### `marquee-scene` -- domain: the document (§7, complete)

```rust
// ---------- root ----------

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Scene {
    pub version: SchemaVersion,
    #[serde(default)] pub meta: Meta,
    #[serde(default)] pub output: Output,
    #[serde(default)] pub theme: Theme,
    #[serde(default)] pub sheet: SheetSpec,
    #[serde(default)] pub defaults: FrameSpec,
    pub frames: Vec<FrameSpec>,
}

/// `locks` and `origins` added 2026-07-31 by the Phase 3 design ([[inspector]]).
/// Both are additive and defaulted — every scene written before them stays valid.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Meta {
    pub name: Option<String>,
    pub locale: Option<LocaleId>,
    #[serde(default)] pub locks: BTreeSet<JsonPointer>,                    // §8.5
    #[serde(default)] pub origins: BTreeMap<JsonPointer, SemanticOrigin>,  // §8.2
}

/// What a concrete value replaced when a human first touched it. Drives §8.2's
/// "modified dot + revert arrow" — nothing recomputes it once expansion has
/// overwritten the semantic form, so it is recorded. Phase 3 addition.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SemanticOrigin {
    Preset(String), Token(TokenName), Named(NamedRegion), Auto,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Output {
    pub devices: Vec<DeviceId>,
    pub format: OutputFormat,             // Png
    pub naming: NamingScheme,             // Fastlane | Sequential
    pub locales: Vec<LocaleId>,
}

// ---------- theme ----------

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Theme {
    pub palette: BTreeMap<TokenName, Rgba>,     // BTreeMap, never HashMap
    pub fonts: BTreeMap<TokenName, FontSpec>,
    pub fallbacks: Vec<FamilyName>,             // EXPLICITLY ORDERED (§6.3)
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct FontSpec { pub family: FamilyName, pub weight: u16, pub italic: bool }

// ---------- sheet & background ----------

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct SheetSpec { pub continuous: bool, pub background: Option<Background> }

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Background {
    Solid   { color: ColorRef },
    LinearGradient { stops: Vec<GradientStop>, angle: Degrees },
    RadialGradient { stops: Vec<GradientStop>, at: Position, r: Dimension },
    ConicGradient  { stops: Vec<GradientStop>, at: Position, from: Degrees },
    Mesh    { seed: Seed, base: ColorRef, blobs: Vec<MeshBlob> },
    Image   { src: AssetRef, fit: ImageFit, pan: Position, zoom: f32,
              blur: f32, brightness: f32, saturation: f32 },
    Pattern { kind: PatternKind, spacing: Dimension, thickness: Dimension,
              color: ColorRef, angle: Degrees },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct MeshBlob { pub color: ColorRef, pub at: Position, pub r: Dimension }

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Overlay {
    Noise    { opacity: f32, grain: f32, seed: Seed },
    Vignette { intensity: f32, radius: f32, softness: f32 },
    Scrim    { direction: ScrimDirection, strength: f32 },
    Blur     { sigma: f32 },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ImageFit { Cover, Contain, Panorama }

// ---------- frame ----------

/// One type for both `defaults` and each `frames[i]` — the cascade is
/// FrameSpec-over-FrameSpec, so defaults can express anything a frame can (§7).
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct FrameSpec {
    pub layout: Option<Layout>,
    pub standalone: Option<bool>,
    pub background: Option<Background>,
    pub overlays: Option<Vec<Overlay>>,
    pub caption: Option<TextBlock>,
    pub subcaption: Option<TextBlock>,
    pub device: Option<DeviceElement>,
    pub space: Option<CoordSpace>,        // Frame (default) | Sheet — §5.1
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Layout { Preset(LayoutPreset), Custom(CustomLayout) }

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPreset { CaptionTop, CaptionBottom, HeroCrop }

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CustomLayout {
    pub caption_at: Position, pub subcaption_at: Position, pub device_at: Position,
    pub margins: Inset,
}

// ---------- text ----------

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct TextBlock {
    pub text: Option<String>,
    pub key: Option<StringKey>,           // §11 localization lookup
    pub font: Option<FontRef>,
    pub size: Option<Dimension>,          // Auto | Px — §6.5 autoFit
    pub max_lines: Option<u8>,
    pub line_height: Option<f32>,
    pub letter_spacing: Option<f32>,
    pub align: Option<TextAlign>,
    pub balance: Option<bool>,
    pub color: Option<ColorRef>,
    pub fill: Option<TextFill>,           // Solid | Gradient | ClippedImage
    pub stroke: Option<Stroke>,
    pub shadow: Option<ShadowSpec>,
    pub rotation: Option<Degrees>,
    pub opacity: Option<f32>,
    pub position: Option<Position>,
    pub r#box: Option<BoxSpec>,           // §8.3 "text in a red box"
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct BoxSpec {
    pub fill: Option<ColorRef>, pub fill_opacity: Option<f32>,
    pub radius: Option<Dimension>, pub padding: Option<Inset>,
    pub border_width: Option<Dimension>, pub border_color: Option<ColorRef>,
    pub shadow: Option<ShadowSpec>, pub fit: Option<BoxFit>,   // Hug | Fixed | FullWidth
}

// ---------- device element ----------

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DeviceElement {
    pub source: Option<AssetRef>,         // the one field with no default (§7)
    pub source_inset: Option<Inset>,
    pub pose: Option<Pose>,
    pub scale: Option<f32>,
    pub position: Option<Position>,
    pub anchor: Option<Anchor>,
    pub thickness: Option<Dimension>,
    pub bezel_color: Option<ColorRef>,
    pub bezel_width: Option<Dimension>,
    pub corner_radius: Option<Dimension>,
    pub glare: Option<Glare>,
    pub shadow: Option<ShadowSpec>,
    pub bezel_image: Option<BezelImage>,  // §5.2 photoreal escape hatch
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ShadowSpec {                   // shadow presets expand into this (§8.3)
    pub offset: Point, pub blur: f32, pub spread: f32,
    pub opacity: f32, pub color: ColorRef, pub elevation: f32,
}
```

### `marquee-scene` -- semantic / concrete value objects (constraint #9)

Every authoring form and its concrete form share one `untagged` type, so both parse from the same JSON slot. This is what makes §8.2 mechanical rather than special-cased per property.

```rust
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Pose { Preset(PosePreset), Concrete(PoseAngles) }

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PosePreset { Flat, TiltLeft, TiltRight, IsoLeft, IsoRight,
                      HeroCrop, LeanBack, DuoStagger }

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub struct PoseAngles { pub rotate_y: Degrees, pub rotate_x: Degrees,
                        pub rotate_z: Degrees, pub focal: f32 }

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Position { Named(NamedRegion), Parsed(PositionPair), Xy { x: Dimension, y: Dimension } }
//                  "center"           "10% 20%"              { "x": 40, "y": 120 }

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NamedRegion { TopLeft, Top, TopRight, Left, Center, Right,
                       BottomLeft, Bottom, BottomRight }

/// `42` | `"55%"` | `"auto"` — custom Serialize/Deserialize, schemars via `oneOf`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension { Px(f32), Percent(f32), Auto }

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ColorRef { Token(TokenName), Literal(Rgba) }    // "@accent" | "#0B1020"

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FontRef { Token(TokenName), Literal(FontSpec) } // "@heading" | { family, weight }

// newtypes — parse-validated, no bare primitives across boundaries
pub struct DeviceId(String);      pub struct LocaleId(String);
pub struct TokenName(String);     pub struct FamilyName(String);
pub struct StringKey(String);     pub struct Seed(u64);
pub struct SchemaVersion(u16);    pub struct AssetRef(String);   // project-relative path
#[derive(PartialOrd, Ord, PartialEq, Eq)] pub struct JsonPointer(String);
```

### `marquee-scene` -- device catalog (§5.2, §13.7)

```rust
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DeviceSpec {
    pub id: DeviceId, pub label: String,
    pub screen: SizePx, pub bezel: Bezel, pub thickness: f32,
    pub cutout: Option<Cutout>, pub buttons: Vec<Button>,
    pub store_sizes: Vec<SizePx>,
}

pub struct DeviceCatalog { /* opaque */ }

impl DeviceCatalog {
    pub fn bundled() -> Self;                                   // include_str! devices.json
    pub fn with_overrides(self, extra: &[DeviceSpec]) -> Outcome<Self>;  // /data/devices/*.json
    pub fn get(&self, id: &DeviceId) -> Option<&DeviceSpec>;
    pub fn ids(&self) -> impl Iterator<Item = &DeviceId>;        // `marquee devices`
}
```

### `marquee-scene` -- diagnostics, the error model

```rust
#[derive(Clone, Debug)]
pub struct Outcome<T> { pub output: Option<T>, pub diagnostics: Vec<Diagnostic> }

impl<T> Outcome<T> {
    pub fn has_errors(&self) -> bool;
    pub fn into_result(self) -> Result<T, Vec<Diagnostic>>;      // for CLI exit codes
}

#[derive(Clone, Debug, Serialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub path: JsonPointer,               // /frames/3/caption — MCP contract (§9.2)
    pub code: DiagnosticCode,
    pub message: String,
    pub fix_hint: Option<String>,        // "marquee fonts add noto-sans-jp"
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub enum Severity { Error, Warning }

#[derive(Clone, Debug, Serialize)]
pub enum DiagnosticCode {
    UnknownKey, UnsupportedVersion, UnknownDevice, UnresolvedToken,
    MissingAsset, MissingStringKey, GlyphCoverage { codepoints: Vec<char> },
    DimensionMismatch { expected: SizePx, got: SizePx },
    FrameCountExceeded { count: usize },
    CaptionOverflow { lines_needed: u8, max_lines: u8, min_size_px: f32 },
    PatchRejectedByLock,
}
```

### `marquee-scene` -- parse, patch, locks, compliance

```rust
pub struct RawScene(serde_json::Value);

/// bytes → Value → schema-walk collecting UnknownKey diagnostics → typed Scene.
/// Never fatal on unknown keys (constraint #13).
pub fn parse_scene(raw: &[u8]) -> Outcome<(Scene, RawScene)>;

impl Scene {
    pub fn check_invariants(&self, catalog: &DeviceCatalog) -> Vec<Diagnostic>;
    pub fn json_schema() -> schemars::Schema;          // served at /api/schema

    // Phase 3 additions ([[inspector]]). `apply_patch` keeps its `locks` parameter —
    // the driver now derives the argument from the document instead of a side channel.
    pub fn locks(&self) -> LockSet;
    /// Prunes `meta.locks` / `meta.origins` entries whose path no longer resolves.
    pub fn prune_metadata(&mut self);
}

#[derive(Clone, Debug, Default)]
pub struct LockSet(BTreeSet<JsonPointer>);
impl LockSet { pub fn covers(&self, path: &JsonPointer) -> bool; }

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum MergePatch {
    Document(serde_json::Value),
    Frame { frame: usize, patch: serde_json::Value },   // MCP convenience form (§7.1)
}

pub struct PatchResult { pub scene: Scene, pub raw: RawScene, pub stripped: Vec<JsonPointer> }

/// normalize → strip locked paths → RFC 7386 merge onto Value → re-parse → re-validate.
pub fn apply_patch(base: &RawScene, patch: &MergePatch, locks: &LockSet,
                   catalog: &DeviceCatalog) -> Outcome<PatchResult>;

pub struct ComplianceProfile {
    pub expect: SizePx, pub flatten: FlattenPolicy,
    pub bit_depth: BitDepth, pub interlace: bool,
}
pub enum FlattenPolicy { Onto(Rgb) }

/// Pre-render rules: device dims, frame count, output naming (§5.5).
pub fn check_compliance(scene: &Scene, catalog: &DeviceCatalog) -> Vec<Diagnostic>;
```

### `marquee-scene` -- resolver (§8.2, two consumers)

```rust
#[derive(Clone, Debug)]
pub struct ResolvedScene { /* every value concrete except autoFit */ }

#[derive(Clone, Debug)]
pub enum Provenance { Literal, Preset(&'static str), Token(TokenName), Auto, Cascaded }

#[derive(Clone, Debug, Serialize)]
pub enum ConcreteValue { Number(f64), Color(Rgba), Point(Point), Angles(PoseAngles), Text(String) }

pub struct Resolver<'a> { /* borrows catalog + theme */ }

impl<'a> Resolver<'a> {
    pub fn new(catalog: &'a DeviceCatalog) -> Self;

    /// Whole document — the renderer's entry point.
    pub fn resolve(&self, scene: &Scene, locale: &LocaleId,
                   device: &DeviceId, strings: &StringTable) -> Outcome<ResolvedScene>;

    /// Single path — the inspector's entry point for preset expansion.
    pub fn expand_at(&self, scene: &Scene, path: &JsonPointer)
        -> Outcome<(ConcreteValue, Provenance)>;
}
```

### `marquee-render` -- ports (application declares, drivers implement)

```rust
/// Hosts hand over ENCODED file bytes, never decoded bitmaps — decoding must
/// happen inside the crate or wasm and native would differ (constraint #3).
pub trait AssetSource {
    fn bytes(&self, r: &AssetRef) -> Outcome<Arc<[u8]>>;
}

pub trait FontProvider {
    fn load(&self, req: &FontRequest) -> Outcome<FontSet>;
    fn available(&self) -> Vec<FontFaceInfo>;            // `marquee fonts list`
}

pub struct FontRequest {
    pub families: Vec<FamilyName>,
    pub fallbacks: Vec<FamilyName>,                      // ordered, honored as given
    pub emoji: Option<FamilyName>,
}

// domain-layer ports (marquee-scene)
pub trait SceneStore {
    fn load(&self, path: &ScenePath) -> Outcome<Vec<u8>>;
    fn save(&self, path: &ScenePath, raw: &RawScene) -> Outcome<()>;
    fn read_strings(&self, locale: &LocaleId) -> Outcome<StringTable>;
}
pub trait OutputSink {
    fn write(&self, target: &OutputTarget, bytes: &[u8]) -> Outcome<()>;
}
pub struct OutputTarget { pub locale: LocaleId, pub device: DeviceId,
                          pub index: usize, pub slug: String }
```

### `marquee-render` -- asset cache and font set

```rust
pub struct AssetCache<S: AssetSource> { /* keyed by AssetId = blake3(bytes) */ }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId([u8; 32]);

#[derive(Clone, Copy, Debug)]
pub struct AssetMeta { pub id: AssetId, pub size: SizePx, pub source_space: ColorSpace }

impl<S: AssetSource> AssetCache<S> {
    /// Header-only decode. What layout calls, on every slider tick (§8.6).
    pub fn meta(&self, r: &AssetRef) -> Outcome<AssetMeta>;
    /// Full decode + P3→sRGB via our own matrix. Memoized. Only raster calls this.
    pub fn pixels(&self, id: AssetId) -> Outcome<Arc<Bitmap>>;
}

pub struct FontSet { /* font bytes + per-face Coverage bitsets */ }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontId(u32);

impl FontSet {
    /// Ordered walk: declared family → fallbacks in order → emoji. Never fontdb order.
    pub fn resolve_cluster(&self, cluster: &str, family: &FontSpec,
                           fallbacks: &[FamilyName]) -> ClusterFont;
    pub fn metrics(&self, font: FontId, size_px: f32) -> FaceMetrics;
    pub fn shape(&self, run: &TextRun) -> Vec<PositionedGlyph>;
    pub fn is_color(&self, font: FontId) -> bool;
}
pub enum ClusterFont { Found(FontId), Missing { codepoints: Vec<char> } }
```

### `marquee-render::layout` -- application, produces the IR

```rust
pub struct LaidOutSheet {
    pub draw_list: DrawList,
    /// JSON Pointer → value the layout computed (autoFit sizes, expanded positions).
    /// Feeds §8.2 write-back. Coverage misses travel as Diagnostics, not here —
    /// one reporting channel, not two.
    pub computed: BTreeMap<JsonPointer, ConcreteValue>,
    /// Sheet-space bounds of every selectable element, keyed by the JSON Pointer
    /// addressing it. Added 2026-07-31 by the Phase 3 design ([[inspector]]): the
    /// editor's main thread has no bitmap and no layout, and computing bounds in TS
    /// is forbidden — so hit-testing, handles and cross-frame snapping all read this.
    /// Sheet space, not frame space, is what makes peer snapping across adjacent
    /// frames free.
    pub bounds: BTreeMap<JsonPointer, Rect>,
}

pub fn sheet<S: AssetSource>(
    scene: &ResolvedScene,
    fonts: &FontSet,
    assets: &AssetCache<S>,
) -> Outcome<LaidOutSheet>;
```

### `marquee-render::layout` -- the `DrawList` IR (plain data)

```rust
#[derive(Clone, Debug, PartialEq)]
pub struct DrawList { pub sheet: SheetGeometry, pub ops: Vec<DrawOp> }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetGeometry { pub frame: SizePx, pub count: usize }

#[derive(Clone, Debug, PartialEq)]
pub enum DrawOp {
    FillPath { path: PathData, paint: Paint, blend: BlendMode },
    /// §5.3 homography as a 24×24 per-cell affine mesh.
    Mesh     { asset: AssetId, cells: Vec<MeshCell>, opacity: f32 },
    Glyphs   (GlyphRun),
    /// Seeded procedural noise — seed travels in the op so raster stays stateless.
    Noise    { region: Rect, seed: Seed, grain: f32, opacity: f32 },
    /// Grouped ops rendered offscreen, then composited. Carries blur/opacity so
    /// shadows and backdrop effects need no special case. Nests; frame_view recurses.
    Layer    { ops: Vec<DrawOp>, effect: LayerEffect },
    PushClip { path: PathData, antialias: bool },
    PopClip,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayerEffect { Blur { sigma: f32 }, Opacity(f32), Offset(Point) }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshCell { pub src: Rect, pub transform: Affine, pub clip: Quad }

#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    pub font: FontId, pub size_px: f32, pub origin: Point,
    pub glyphs: Vec<PositionedGlyph>,
    pub color: GlyphColor,               // ← the §13.2 seam, one branch in raster
    pub stroke: Option<Stroke>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GlyphColor { Monochrome(Paint), Colr, Bitmap }

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Solid(Rgba),
    LinearGradient { stops: Vec<GradientStop>, from: Point, to: Point },
    RadialGradient { stops: Vec<GradientStop>, center: Point, r: f32 },
    ConicGradient  { stops: Vec<GradientStop>, center: Point, from: Degrees },
    Image { asset: AssetId, transform: Affine },
}

impl DrawList {
    /// §5.1 slicing: filter ops intersecting frame i, translate by −i×frameWidth.
    /// Recurses into Layer. Excludes shared sheet ops for `standalone` frames.
    pub fn frame_view(&self, index: usize) -> FrameDrawList;
}

pub struct FrameDrawList { pub size: SizePx, pub ops: Vec<DrawOp> }
```

### `marquee-render::raster` + `::encode` -- infrastructure

```rust
/// The only function in the crate that touches tiny-skia.
/// Imports FrameDrawList only — never ResolvedScene, never Scene.
pub fn render<S: AssetSource>(
    frame: &FrameDrawList, scale: f32,
    fonts: &FontSet, assets: &AssetCache<S>,
) -> Outcome<Pixmap>;

pub fn png(pixmap: &Pixmap, profile: &ComplianceProfile) -> Outcome<Vec<u8>>;
```

### `marquee-cli` -- driver (Phase 1 verbs)

```rust
#[derive(Parser)]
#[command(name = "marquee")]
pub struct Cli { #[command(subcommand)] pub cmd: Cmd }

#[derive(Subcommand)]
pub enum Cmd {
    Render(RenderArgs),
    Validate(ValidateArgs),
    Init(InitArgs),
    Devices,
    Fonts(FontsArgs),
    // Phase 2+: Serve(ServeArgs), Mcp
}

#[derive(Args)]
pub struct RenderArgs {
    pub scene: PathBuf,
    #[arg(long)] pub out: Option<PathBuf>,
    #[arg(long)] pub devices: Vec<String>,        // "all" accepted
    #[arg(long)] pub locales: Vec<String>,
    #[arg(long)] pub frames: Option<FrameRange>,
    #[arg(long)] pub preview: bool,               // 0.25× (§3.2)
}

#[derive(Args)] pub struct ValidateArgs { pub scene: PathBuf }
#[derive(Args)] pub struct InitArgs { pub dir: Option<PathBuf> }

#[derive(Subcommand)]
pub enum FontsCmd { List, Add { subset: String }, Coverage { scene: PathBuf } }

// Native port implementations
pub struct FsSceneStore  { root: PathBuf }   // impl SceneStore
pub struct FsOutputSink  { root: PathBuf }   // impl OutputSink
pub struct FsAssetSource { root: PathBuf }   // impl AssetSource
pub struct FsFontProvider { bundled: &'static [u8], data_dir: PathBuf } // impl FontProvider
// NOTE: never calls fontdb::load_system_fonts() — constraint #4, native included.
```

### Determinism contracts (constraint #3, enforced at type level)

| Rule | Why |
|---|---|
| Every serialized map is `BTreeMap` / `BTreeSet`, never `HashMap` | `HashMap` iteration order is randomized per process; one stray iteration produces non-byte-identical PNGs and no test reliably catches it |
| PRNG for noise/mesh is implemented in-crate (explicit xorshift), not `rand`'s default | `rand`'s algorithm is not a stability guarantee across versions; a minor bump would silently invalidate every golden image |
| `DrawList` derives `PartialEq` | Makes layout assertable without a rasterizer — the payoff of the IR decision |
| Image decode + P3→sRGB happen inside the crate via `image` | Browser-side decode would differ from native decode; hosts supply encoded bytes only |
| `f32` throughout geometry, never `f64` mixed in | Mixed-width intermediate rounding differs by platform ABI |

### Coverage check -- every L3 interaction maps to a contract

| L3 flow | Contract |
|---|---|
| A | `SceneStore::load`, `parse_scene`, `check_invariants`, `Resolver::resolve`, `AssetCache::meta`, `FontProvider::load`, `layout::sheet`, `DrawList::frame_view`, `raster::render`, `encode::png`, `OutputSink::write` |
| B | `DrawList::frame_view`, `SheetGeometry`, `FrameDrawList` |
| C | `FontSet::resolve_cluster`, `ClusterFont`, `GlyphColor`, `DiagnosticCode::GlyphCoverage` |
| D | `check_compliance`, `Outcome::has_errors`, `into_result` |
| E | `apply_patch`, `MergePatch`, `LockSet`, `PatchResult::stripped` |
| F | `Resolver::expand_at`, `Provenance`, `ConcreteValue`, `LaidOutSheet::computed` |
| G | `AssetSource::bytes`, `AssetCache::meta`/`pixels`, `AssetId` |

Deliberately absent: convenience constructors, builder types, `Display` impls, and anything for Phases 2–7 beyond the ports the drivers implement.

## Design Summary

Approved 2026-07-29 at Level 4. Ready for implementation.

### Components and layer assignments

| Component | Crate / module | Layer |
|---|---|---|
| Scene Domain (+ Resolver, DeviceCatalog, LockSet, patch, compliance) | `marquee-scene` | Domain |
| Layout Engine | `marquee-render::layout` | Application |
| Raster Backend + Encoder | `marquee-render::raster`, `::encode` | Infrastructure |
| Host Providers (`AssetSource`, `FontProvider`, `SceneStore`, `OutputSink`) | ports in domain/application, impls in drivers | Ports + Infrastructure |
| CLI Driver | `marquee-cli` | Presentation |
| WASM / server drivers | `marquee-wasm`, `marquee-server` | Presentation (Phase 2+, L2 seam only) |

Dependency direction is strictly inward. `marquee-scene` imports no rasterizer and no I/O. Inside `marquee-render`, `raster/` may import only the `DrawList` IR from `layout/`.

### Key contracts and interfaces

- **Pipeline**: `parse_scene` → `Scene::check_invariants` → `Resolver::resolve` → `layout::sheet` → `DrawList::frame_view` → `raster::render` → `encode::png`
- **Error model**: `Outcome<T> { output: Option<T>, diagnostics: Vec<Diagnostic> }` at every stage; `Diagnostic` carries severity + JSON Pointer + fix hint
- **Ports**: `AssetSource::bytes`, `FontProvider::load`, `SceneStore::{load, save, read_strings}`, `OutputSink::write`
- **IR**: `DrawList { sheet, ops: Vec<DrawOp> }` with `FillPath | Mesh | Glyphs | Noise | Layer | PushClip | PopClip`, `PartialEq` for assertion
- **Preset expansion**: `Resolver::expand_at(scene, path) -> (ConcreteValue, Provenance)` — the same resolver the renderer uses
- **Patch**: `apply_patch(base, MergePatch, LockSet, catalog) -> Outcome<PatchResult>`, RFC 7386 on untyped `Value`, locks stripped pre-apply

### Architectural constraints (beyond the spec's own)

- `raster/` never imports `ResolvedScene` or `Scene` — only `FrameDrawList`
- Sheet slicing operates on the op list, never on pixels
- `validate` is the full pipeline minus raster and encode
- Font provisioning lives in drivers, never on the `FontProvider` port
- Determinism enforced at type level: `BTreeMap`/`BTreeSet` only, in-crate xorshift PRNG, `f32`-only geometry, in-crate image decode

### Domain model decisions

`Scene` is the sole aggregate root. `Frame` is an entity identified by sheet slot. `Pose`, `Position`, `Dimension`, `ColorRef`, `FontRef`, `Inset`, `Seed`, `JsonPointer`, `Coverage` are value objects, each carrying its semantic and concrete forms in one `untagged` enum. `DeviceCatalog` is a read-only registry. `Sheet`, `ResolvedScene`, and `DrawList` are derived, never persisted. **No domain events** — one aggregate, no eventual consistency to model.

### Open questions resolved during design

- *Where do coverage misses and computed values surface?* → Coverage misses are `Diagnostic`s; computed values are `LaidOutSheet::computed`. Two purposes, two structures, one reporting channel per purpose.
- *Does the host decode assets?* → No. Hosts supply encoded bytes; decode is in-crate, or the two targets diverge.
- *Fatal or degrade on a missing asset?* → Placeholder ops plus `Diagnostic::Error`; the driver decides fatality.
- *How does `validate` learn about coverage and overflow?* → It runs layout. Validation reuses the production path up to the expensive stage.
- *Separate `Defaults` type?* → No. One `FrameSpec` for both, all-`Option`.

Spec §13's seven open questions remain open (see below); none block Phase 1. §13.2 and §13.3 are explicitly designed around.

### Requirement spec drift check

Completed 2026-07-29 against `docs/spec.md`. Seven design overrides plus one sequencing note written to that document's `## Links` section: renderer entrypoint shape (§8.6), asset boundary (§8.6), unknown-key collection mechanism (§7), mesh cells as quads not triangles (§5.3), `output.locales` added (§7), `version` required (§7), alpha-flatten backdrop specified (§5.5).

## Open Questions

Carried from spec §13, plus design-session additions. Timing constraint noted where one exists.

1. **Inspector generation** (§13.1) — hand-write ~120 controls vs. generate from `schemars` output with per-field UI hints. Decide before Phase 3.
2. **Emoji rendering in `cosmic-text`** (§13.2) — COLRv0 / bitmap support needs verifying against Noto Color Emoji specifically. Spike in Phase 1. *Designed around, not blocking.*
3. **Font subset distribution** (§13.3) — Noto CJK is ~16 MB/weight: fetch on demand from a pinned release, vendor a subset, or require user-supplied. Fetching implies a network dependency the project otherwise avoids. *Designed around, not blocking.*
4. **`rmcp` maturity** (§13.4) — vs. hand-rolled JSON-RPC over stdio + HTTP. Decide in Phase 6.
5. **Template licensing** (§13.5) — bundled templates should be CC0.
6. **App Preview video** (§13.6) — sibling tool, not a feature. Only scenario that reopens `wgpu`.
7. ~~**Device class requirements** (§13.7)~~ — **resolved 2026-07-31** against [App Store Connect › Screenshot specifications](https://developer.apple.com/help/app-store-connect/reference/app-information/screenshot-specifications/). Apple has indeed consolidated: only the **6.9" iPhone** (1320 × 2868 portrait, 2868 × 1320 landscape) and the **13" iPad** (2064 × 2752, 2752 × 2064) are required, and smaller classes are scaled from them automatically. 6.5" (1284 × 2778) remains as the fallback when 6.9" is absent. 1–10 screenshots, `.png`/`.jpeg`, **no alpha channel** — which is constraint #14 and §5.5 restated by Apple. The two bundled `devices.json` entries carried exactly these numbers and are no longer marked provisional. Re-check before each App Store season; the numbers live only in `devices.json`, so it stays a data edit.

## Constraints

Non-negotiable. Sourced from spec §2 (Design principles) and §3 (Stack) — the spec has no `## Technical Constraints` heading, so these sections carry that authority.

1. **One renderer crate, two targets.** Rust, built for `wasm32-unknown-unknown` and native. Literally the same code — not a shared interface over two implementations.
2. **CPU rasterization only.** `tiny-skia`. No `wgpu`, no GPU rasterization — GPU antialiasing differs across drivers/vendors and would break determinism.
3. **Determinism.** Same JSON + same assets + same version = byte-identical PNG on every platform. Seeded RNG for all procedural noise.
4. **System fonts disabled on both targets.** Including native. `fontdb::load_system_fonts()` is never called. The fallback chain is owned, explicitly ordered — not first-match.
5. **Stable Rust toolchain.** No nightly, no `-Z build-std`. Rules out `wasm-bindgen-rayon` for v1; concurrency is a worker pool of N independent WASM instances.
6. **Render on the client.** The server does no rendering. It hosts files, bridges the filesystem, watches for changes, and serves MCP.
7. **JSON is the source of truth.** Anything the GUI can do, the JSON can express, and vice versa. No parallel API for AI or templates.
8. **Every property directly editable.** No property may be reachable only through a preset, template, or the AI.
9. **Semantic in, concrete on touch.** Named positions / presets / palette tokens expand to numeric form the instant a human grabs a control (§8.2).
10. **AI is undoable and non-load-bearing.** One entry on the same undo stack. The app must never require a network call to render or export.
11. **No `file://` support.** The app is served, always.
12. **No accounts, telemetry, cloud storage, or pro tier. Ever.** No local LLM inference.
13. **Unknown JSON keys warn, never fail.** `serde(deny_unknown_fields)` off, with a collector for reporting. Models hallucinate plausible properties; degrade rather than refuse.
14. **Store compliance is enforced, not advisory.** Exact pixel dimensions, alpha flattened, sRGB, 8-bit, non-interlaced. `validate` exits non-zero.

## Key Files

| Path | Role |
|---|---|
| `docs/spec.md` | Canonical requirement doc (Engineering Spec Draft v0.2) + `## Links` design-override record |
| `.lattice/context/image-marquee.md` | This context anchor doc |

### Implemented — domain layer, 2026-07-31

`cargo test -p marquee-scene`: 121 passing, 0 failing, no warnings. Dependency tree is `serde`, `serde_json`, `schemars` and nothing else — no rasterizer, no filesystem, no `HashMap`.

| Path | Role | Layer |
|---|---|---|
| `Cargo.toml` | Workspace, edition 2024, pinned deps. `serde_json`'s `preserve_order` deliberately off — it replaces sorted `BTreeMap` ordering with insertion order and would break constraint #3 | — |
| `crates/marquee-scene/src/values.rs` | Value objects: parse-validated newtypes, `JsonPointer` with segment-aware `covers`, `Rgba`/`Rgb`, `Dimension`, `Position`, `Pose`, `ColorRef`, `FontRef`, `Inset`, `Rect`, `SizePx` | Domain |
| `crates/marquee-scene/src/diagnostics.rs` | `Outcome<T>`, `Diagnostic`, `Severity`, `DiagnosticCode` | Domain |
| `crates/marquee-scene/src/scene.rs` | Document root: `Scene`, `Meta` (+`locks`/`origins`), `Output`, `Theme`, `SheetSpec`, `FrameSpec`, `Layout`, `SemanticOrigin`, `Scene::json_schema()` | Domain |
| `crates/marquee-scene/src/background.rs` | `Background`'s seven variants, `GradientStop`, `MeshBlob`, `Overlay`, `PatternKind`, `ScrimDirection` | Domain |
| `crates/marquee-scene/src/elements.rs` | `TextBlock`, `BoxSpec`, `TextFill`, `Stroke`, `DeviceElement`, `Glare`, `BezelImage`, `Shadow`/`ShadowPreset`/`ShadowSpec`, `Anchor` | Domain |
| `crates/marquee-scene/src/devices.rs` | `DeviceSpec`, `Bezel`, `Cutout`, `Button`, `DeviceCatalog` (`bundled`, `with_overrides`, `get`, `ids`) | Domain |
| `crates/marquee-scene/devices.json` | Bundled catalog. **Two provisional entries** pending §13.7 — replacing the numbers is a data edit | — |
| `crates/marquee-scene/src/parse.rs` | `parse_scene`, `RawScene`, and the schema-walking unknown-key collector | Domain |
| `crates/marquee-scene/src/validate.rs` | `check_invariants`, `check_compliance`, `ComplianceProfile`, `FlattenPolicy`, `BitDepth` | Domain |
| `crates/marquee-scene/src/patch.rs` | `LockSet`, `MergePatch`, `apply_patch`, `Scene::locks()`, `prune_metadata()`, the shared RFC 7386 merge | Domain |
| `crates/marquee-scene/src/resolve.rs` | `Resolver::{resolve, expand_at}`, `ResolvedScene`, `Provenance`, `ConcreteValue`, `StringTable`, the pose-preset table | Domain |
| `crates/marquee-scene/tests/spec_example.rs` | §7's example document verbatim — the guard on schema-versus-spec drift | — |

### Implemented — application layer (layout, ports, fonts, assets), 2026-07-31

`cargo test --workspace`: 270 passing, 0 failing. `cargo clippy` clean for `marquee-render`. `cargo check -p marquee-render --target wasm32-unknown-unknown` succeeds — constraint #1 holds for everything built so far. New dependencies: `blake3`, `image` (no default features, no `rayon`), `ttf-parser`, `rustybuzz`. **Not** `tiny-skia` — that arrives with layer 3.

| Path | Role | Layer |
|---|---|---|
| `crates/marquee-render/src/ports.rs` | `AssetSource`, `FontProvider`, `FontRequest`, `OutputSink`, `OutputTarget` | Ports (application) |
| `crates/marquee-scene/src/store.rs` | `SceneStore` — the document port, declared in the domain | Ports (domain) |
| `crates/marquee-render/src/layout/ir.rs` | The `DrawList` IR and `frame_view` slicing. `PartialEq` throughout | Application |
| `crates/marquee-render/src/layout/mod.rs` | `layout::sheet`, `LaidOutSheet`, span emission, the `Pass` that carries diagnostics/computed/bounds | Application |
| `crates/marquee-render/src/layout/geometry.rs` | Layout presets, margins, anchors, position and length resolution | Application |
| `crates/marquee-render/src/layout/background.rs` | Seven `Background` kinds and four `Overlay` kinds | Application |
| `crates/marquee-render/src/layout/device.rs` | The flat procedural slab, screen, cutout, buttons, glare, `bezelImage` | Application |
| `crates/marquee-render/src/layout/text.rs` | Cluster fallback, line breaking, `autoFit`, box, fills, stroke | Application |
| `crates/marquee-render/src/layout/shadow.rs` | Shadow preset table and the layer stack that casts one | Application |
| `crates/marquee-render/src/layout/prng.rs` | In-crate xorshift64\*, never `rand` (constraint #3) | Application |
| `crates/marquee-render/src/fonts.rs` | `FontSet`: `cmap` coverage bitsets, the ordered fallback walk, shaping, metrics | Infrastructure (in-crate) |
| `crates/marquee-render/src/assets.rs` | `AssetCache`: content-hash identity, header-only `meta`, decode + P3→sRGB | Infrastructure (in-crate) |
| `crates/marquee-render/fonts/NotoSans-Regular.ttf` + `OFL.txt` | The face the tests measure against; §6.3's bundled Latin sans | — |
| `docs/examples/spec-section-7.json` | §7's example document, read by both crates' tests — one copy, no drift | — |
| `crates/marquee-render/tests/spec_example_layout.rs` | The example laid out end to end: parse → resolve → layout → slice | — |

Not yet created:

| Path | Role |
|---|---|
| `crates/marquee-render/src/raster/` | Infrastructure: the only module touching `tiny-skia` |
| `crates/marquee-render/src/encode.rs` | Compliant PNG encode (flatten, sRGB, 8-bit, non-interlaced) |
| `crates/marquee-cli/` | clap driver + native port impls (`Fs*`) |

Known gaps entering layer 3, deliberately left:

- **Decode limits.** `AssetCache::pixels` decodes whatever the host hands over; a 50 000 × 50 000 PNG would allocate ~10 GB. The ceiling is a product decision (§4.2's `serve` shares the same input path), so it is named here rather than guessed at.
- **`DrawOp::Mesh` is defined and never emitted** — the §5.3 homography is Phase 4 per §12. A posed device draws flat and reports.
- **The §13.2 emoji spike is not run.** It needs a rasterizer; `GlyphColor::{Colr, Bitmap}` is the branch waiting for it in layer 3.
