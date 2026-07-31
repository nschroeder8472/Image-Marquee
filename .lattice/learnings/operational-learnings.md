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

## Implementation Craft

<!-- Coding approaches, library gotchas, design-to-reality gaps -->

- 2026-07-29 [design] RFC 7386 merge patch must be applied to untyped JSON — typed structs lose `null`-means-delete, because `Option<T>` cannot distinguish absent from explicitly null.

## Quality Signals

<!-- Recurring quality issues that keep appearing despite rules -->

## Reliability

<!-- Bug root causes, failure modes, fragile areas, boundary condition gaps -->

- 2026-07-29 [design] Byte-reproducibility needs type-level enforcement (ordered maps, pinned PRNG, single float width) — intent plus output-comparison tests catches violations at the hardest possible moment to debug.
- 2026-07-29 [design] Resolve watcher/autosave echo by content hash, not timestamp — and add atomic temp+rename plus a parse-fail retry for truncate-then-write editors.
- 2026-07-29 [design] Where work cannot be preempted, buy responsiveness by bounding work per call (one in-flight, one pending, latest wins) rather than trying to cancel.

## Structural Health

<!-- Architectural drift, debt accumulation, coupling issues, migration lessons -->

- 2026-07-29 [design] Split a provider port by payload weight (`meta` vs. `bytes`) when one consumer runs on a hot loop and needs only the cheap half.
- 2026-07-29 [design] When a second language holds the same document, generate its types and forbid derivation there — and CI-verify the generated file regenerates as a no-op, or it silently becomes hand-maintained.
- 2026-07-29 [design] Unauthenticated local file-bridge APIs: one path-validation choke point, loopback bind by default, traversal tests on every write handler.
