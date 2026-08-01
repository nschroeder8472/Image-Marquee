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
- 2026-08-01 [implementation] Where a spec names a command you cannot honestly implement yet, ship it explaining the manual step and exiting non-zero — omitting it makes the tool visibly not match its own docs, and guessing at the open question behind it answers that question by accident.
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
- 2026-08-01 [implementation] Check the dependency's newest minor before hand-writing a primitive — the thing about to be implemented may have landed already, and the version bump is the whole feature.
- 2026-08-01 [implementation] When a library lacks a primitive that has to be byte-reproducible, implement the *specified* algorithm rather than pulling one in — a published sequence is the stability guarantee a dependency's private kernel is not.
- 2026-08-01 [implementation] Profile the whole stage before optimising its obvious hot loop — the inner loop everyone suspects can be matched by the per-pass allocation and compositing around it, and tightening it buys almost nothing.
- 2026-08-01 [review] Above a threshold, compute a wide kernel on a power-of-two reduced copy and scale back — the detail is coarser than the pixels carrying it, and a factor derived from the parameter stays reproducible.
- 2026-08-01 [review] Sharing an expensive fixture between tests can cost wall time even as it cuts total work — a once-only initializer serializes what the harness was already running in parallel. Measure the suite, not the work. *(2026-08-01: recurred the same day, different shape. When the expensive thing scales with a parameter, turning that parameter down beats sharing the result — rendering the end-to-end suite at quarter scale is a sixteenth of the pixels through the identical code path, and only the assertions actually about full-size output pay full price.)*

## Quality Signals

<!-- Recurring quality issues that keep appearing despite rules -->

- 2026-07-31 [review] A doc comment describing behaviour that was designed but never implemented outlives the intent and reads as a guarantee — write comments against the code that exists.
- 2026-08-01 [implementation] A library's convenience encoder is written for the common case — where the output has a compliance contract, drive the format crate directly rather than checking its default afterwards.
- 2026-08-01 [review] A branch written for an input you do not have yet needs a fixture reproducing the *missing* property, not just the flag that selects it — otherwise the test proves the easy case and the branch stays broken for the one it exists for.
- 2026-08-01 [review] A comment justifying why something was *not* implemented deserves the scrutiny of code. A plausible-sounding reason ("rotating this changes nothing") outlives the moment and hides a dead control.
- 2026-08-01 [implementation] Write the test that asserts the spec's sentence even when unsure the code honours it. It either passes or it hands you the gap — which is a better outcome than the assumption surviving another layer.
- 2026-08-01 [review] A test that can silently skip itself is not coverage. A platform-conditional early `return` reports "ok" in no time at all, so the one case it guards may never have run anywhere it matters — make the skip loud, or find a mechanism the platform allows.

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
- 2026-08-01 [implementation] Index a procedural texture from the region it covers, not from a running sequence — anything that later slices or tiles the work restarts the sequence at each piece's edge and repeats one tile across the whole set.
- 2026-08-01 [review] An empty work list is an error, not a no-op. Silently dropping input that would not parse turns a typo into a run that reports success and produced nothing — worst where the command exists to gate a pipeline.
- 2026-08-01 [implementation] A stage that degrades correctly for a preview can still be producing something that must never ship. An export path has to decide fatality for itself — degrade-don't-refuse is the right rule for the surface a human is watching, and the wrong one for the files a release pipeline uploads.
- 2026-08-01 [review] Re-measure immediately after a correctness fix. The profile you were holding described different code, and the version that was faster may simply have been skipping work it should have been doing — measured here at 270 ms → 811 ms for the same frame.

## Structural Health

<!-- Architectural drift, debt accumulation, coupling issues, migration lessons -->

- 2026-07-29 [design] Split a provider port by payload weight (`meta` vs. `bytes`) when one consumer runs on a hot loop and needs only the cheap half.
- 2026-07-29 [design] When a second language holds the same document, generate its types and forbid derivation there — and CI-verify the generated file regenerates as a no-op, or it silently becomes hand-maintained. *(2026-07-31: recurred. A "cover everything" rule needs the same treatment — CI must derive coverage from the source of truth and demand an explicit exclusion list for gaps, or the rule decays on the next schema addition.)*
- 2026-07-29 [design] Unauthenticated local file-bridge APIs: one path-validation choke point, loopback bind by default, traversal tests on every write handler. *(2026-08-01: recurred, sharpened. Route paths through it even where the input is a hard-coded constant — the moment a second join exists, "every path is checked" is no longer true and nobody can see which one is the exception. Lexical checks also miss symlinks: canonicalize the nearest existing ancestor, which works for output paths that do not exist yet.)*
- 2026-07-31 [implementation] For cross-cutting checks that must not decay as a schema grows, walk the serialized document rather than the typed tree — a typed walker stops covering the schema the first time someone adds a field and forgets it.
- 2026-07-31 [review] When a parsed handle is cheap to hold and expensive to rebuild, hold the parsed form. Re-parsing inside the hot call reads as harmless — one line, no allocation in sight — and was half the cost here. Borrowing rather than owning is usually what makes holding it possible.
- 2026-07-31 [design] A port that sees only its own argument cannot satisfy a "every diagnostic carries a document path" contract — it has no document. Raise pathless and stamp at the one call site that knows the path, rather than widening the port's signature with a value it never reads.
- 2026-08-01 [implementation] A utility two layers both legitimately need belongs above both, not in whichever one used it first — otherwise the first honest reuse breaks the "this layer imports only X from that one" rule that keeps the layering real.
- 2026-08-01 [review] A named accessor introduced to fix a review finding gets bypassed by the next function that needs the same thing. When adding a sibling to something a review corrected, re-check that the correction still holds — the fix does not defend itself. *(2026-08-01: recurred across a layer boundary. A contract enforced where it was first broken — here "every diagnostic carries a real JSON Pointer" — decays the moment a new layer starts producing the same kind of value, because that layer never saw the original finding. When a new layer begins emitting something an older layer has rules about, go and re-read the rules.)*
