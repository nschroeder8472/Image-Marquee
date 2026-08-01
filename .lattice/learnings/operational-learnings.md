# Operational Learnings

Experiential patterns from practice. Complements standards (what should be) with experience (what we keep learning).

## Design Patterns

<!-- Decomposition, architecture choices, scope decisions that proved good or bad -->

- 2026-07-29 [design] Plain-data IR between a pure computation stage and an expensive side-effecting one — makes correctness assertable with `assert_eq!` instead of only through the expensive stage's output.
- 2026-07-29 [design] Validation that reuses the production pipeline up to the costly terminal stage is exact — a parallel lightweight checker drifts from what actually ships.
- 2026-07-29 [design] Pair a semantic form and its concrete form in one untagged enum per property — makes "expand to concrete on first human touch" mechanical instead of a special case per field.
- 2026-07-29 [design] Before scoping an editor phase, check what the file watcher already gives you — autosave plus watch can make the external editor a first-class surface and defer an in-app editing UI entirely.
- 2026-07-29 [design] Ship the sequential single-worker version of a parallel feature first — parallelism then extends an existing path instead of being built alongside it.
- 2026-07-29 [design] Reserve the error channel for caller misuse; expected outcomes like conflicts belong in the return type, or a `catch` eventually swallows them.
- 2026-07-31 [design] When a generator is proposed for a large hand-written surface, generate the *manifest* — what exists, with metadata — not the markup; a generic renderer over a small primitive library keeps bespoke cases from fighting the generator.
- 2026-07-31 [design] Before adding a round-trip for interactive data, check what the response you already await could carry — piggybacking is free where a new call queues behind unpreemptable work.
- 2026-07-31 [design] Where a value has a semantic and an expanded form, persist the origin if the UI promises to show it — expansion is lossy and nothing recomputes it.
- 2026-07-31 [implementation] "States only what differs from the defaults" *is* merge-patch semantics — implement the cascade with the patch code rather than a parallel field-by-field merge.

## Implementation Craft

<!-- Coding approaches, library gotchas, design-to-reality gaps -->

- 2026-07-29 [design] RFC 7386 merge patch must be applied to untyped JSON — typed structs lose `null`-means-delete, because `Option<T>` cannot distinguish absent from explicitly null.
- 2026-07-31 [design] A text-editing surface must own its buffer while focused-and-dirty; re-serializing the model into it under the cursor destroys the edit in progress.
- 2026-07-31 [implementation] Serializing `None` as `null` silently breaks any merge-patch-based cascade — `null` means *delete*, so absent fields must be omitted rather than written.
- 2026-07-31 [implementation] RFC 7386 has no array-index semantics — a "patch item N" convenience form must target the element, because a null-padded array replaces the whole list.
- 2026-07-31 [implementation] Rewriting values by walking a serialized document only works where the form carries a marker (a `@` sigil, a prefix). Bare enum-like strings collide across slots — the same word is a layout preset here, a pose there, and ordinary prose in a caption — so they must be expanded from the typed slot, after deserialization.
- 2026-07-31 [implementation] When a phase renders less than the schema can express, emit a diagnostic for the gap. An unimplemented field is not a no-op: it is output that differs from the document, and silence about it ships something that looks wrong for a reason nobody can see.
- 2026-07-31 [implementation] Classify colour profiles by a numeric tag (ICC `rXYZ` primaries), never by the description string — descriptions are free text, localized, vendor-specific and often absent.

## Quality Signals

<!-- Recurring quality issues that keep appearing despite rules -->

- 2026-07-31 [review] A doc comment describing behaviour that was designed but never implemented outlives the intent and reads as a guarantee — write comments against the code that exists.

## Reliability

<!-- Bug root causes, failure modes, fragile areas, boundary condition gaps -->

- 2026-07-29 [design] Byte-reproducibility needs type-level enforcement (ordered maps, pinned PRNG, single float width) — intent plus output-comparison tests catches violations at the hardest possible moment to debug.
- 2026-07-29 [design] Resolve watcher/autosave echo by content hash, not timestamp — and add atomic temp+rename plus a parse-fail retry for truncate-then-write editors.
- 2026-07-29 [design] Where work cannot be preempted, buy responsiveness by bounding work per call (one in-flight, one pending, latest wins) rather than trying to cancel.
- 2026-07-31 [design] Suspend background writers (autosave, sync) for the life of a continuous gesture — a debounce never expires during a slow drag, so writes land mid-gesture anyway.
- 2026-07-31 [review] When a filter can remove the *entire* payload, test the whole-payload case explicitly — tests that exercise only nested cases leave the early-return branch unproven, and under merge-patch semantics an empty result means "delete".
- 2026-07-31 [implementation] Schema-walking a document for unknown keys: filter union branches by applicability first — the `null` arm every optional field carries describes nothing, so it always wins a fewest-complaints contest and hides every nested finding.
- 2026-07-31 [design] Clear an undo stack, announced, when its document is replaced from outside — rebasing inverses onto a foreign document is wrong precisely when the rebased path is what changed.
- 2026-07-31 [implementation] An end-to-end test on the spec's own flagship document found a defect that a full unit suite and a review had both missed: each unit test exercised one slot, and the bug only appears when two slots disagree about what a string means. Keep one test that runs the real document through the whole pipeline.
- 2026-07-31 [implementation] A file-size cap does not bound a decode — compressed formats expand by orders of magnitude, so the limit that protects the allocation is on pixels, checked from the header before anything is allocated.
- 2026-07-31 [review] Nested bisection is a performance trap: an outer search whose predicate runs an inner search multiplies, and profiling either level alone shows nothing alarming. Memoize the measurement both levels share *before* adding the second search — measured here at 48.7 ms → 11.1 ms per sheet.

## Structural Health

<!-- Architectural drift, debt accumulation, coupling issues, migration lessons -->

- 2026-07-29 [design] Split a provider port by payload weight (`meta` vs. `bytes`) when one consumer runs on a hot loop and needs only the cheap half.
- 2026-07-29 [design] When a second language holds the same document, generate its types and forbid derivation there — and CI-verify the generated file regenerates as a no-op, or it silently becomes hand-maintained. *(2026-07-31: recurred. A "cover everything" rule needs the same treatment — CI must derive coverage from the source of truth and demand an explicit exclusion list for gaps, or the rule decays on the next schema addition.)*
- 2026-07-29 [design] Unauthenticated local file-bridge APIs: one path-validation choke point, loopback bind by default, traversal tests on every write handler.
- 2026-07-31 [implementation] For cross-cutting checks that must not decay as a schema grows, walk the serialized document rather than the typed tree — a typed walker stops covering the schema the first time someone adds a field and forgets it.
- 2026-07-31 [review] When a parsed handle is cheap to hold and expensive to rebuild, hold the parsed form. Re-parsing inside the hot call reads as harmless — one line, no allocation in sight — and was half the cost here. Borrowing rather than owning is usually what makes holding it possible.
- 2026-07-31 [design] A port that sees only its own argument cannot satisfy a "every diagnostic carries a document path" contract — it has no document. Raise pathless and stamp at the one call site that knows the path, rather than widening the port's signature with a value it never reads.
