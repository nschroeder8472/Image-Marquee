---
feature: posed-handles
requirement_doc: docs/spec.md
created: 2026-08-07
status: complete
---

# Posed-device handles

> Publish the projected corner quad beside the AABB, so selection, handles and hit-testing land where a turned element actually is.

The first design after §12's delivery plan closed. Not a phase row: it is the fidelity gap [[depth]] recorded on purpose when Phase 4 made `bounds` describe something that is no longer a rectangle.

Sibling designs, all complete and binding here:

- [[image-marquee]] — Phase 1. The IR, the `layout`/`raster` split, `LaidOutSheet`, and all 14 constraints.
- [[editor-shell]] — Phase 2. The wasm boundary, `PreviewResponse`, the preview worker.
- [[inspector]] — Phase 3. `bounds`-driven hit-testing, snapping, direct manipulation, the handle inventory.
- [[depth]] — Phase 4. `Projection`, `face()`, `LayerEffect::Warp` — and the decision this design reopens.
- [[polish]] — Phase 7. Last to touch `layout/device.rs`; added the reflection under the same placement.

## Decisions Log

<!-- Add new at bottom. Never remove. -->

| Date | Decision | Reasoning | Alternatives Considered |
|------|----------|-----------|------------------------|
| 2026-08-07 | This is designed as its own blueprint rather than as an amendment to [[depth]] | Phase 4's log records the corner quad as a *self-contained follow-on* — "nothing built here needs rework to adopt it" — and it crosses four layers Phase 4 deliberately did not touch (the wasm boundary, `canvas/geometry.ts`, the overlay DOM). Amending a `complete` doc would also lose the status lifecycle | Reopen `depth.md` and re-approve it (a doc whose status says the work shipped, describing work that has not) |
| 2026-08-07 | **Open question 1 resolved at Level 1.** Scope is **anything rotated** — posed device, rolled device, rotated text block and its box — not the 3D pose alone | The consumer work is identical whichever producers fill the map: `geometry.ts` and `Overlay.svelte` change once either way. Scoping to the pose would leave a rolled device and a turned caption with the same off-corner handles and nothing owning them — and `depth.md`'s gap note never looked at the roll path, because Phase 4 was about the projection | Posed devices only, matching the gap note literally (smallest diff, and it leaves two producers visibly wrong beside a fixed one); every `bounds` entry becomes a quad (uniform, but re-publishes four points where one rectangle says the same thing and rewrites every existing consumer) |
| 2026-08-07 | **Defect found by the pre-scope check.** A rotated caption publishes the rect it had **before** rotation, not the AABB of the rotated shape — and it is repaired here rather than filed separately | `pass.bounds.insert` runs at `text.rs:97` and `decorate` applies `LayerEffect::Transform(rotate_about(...))` at `:644`; the box does the same at `:592`. So the published rect is neither a superset nor a subset of the drawn shape: a caption turned 45° selects where nothing is drawn and does not select where it is. Unlike the device's AABB this was never a recorded trade — it is a plain defect, and it lives in exactly the code this design rewrites | File it as its own bug (a second change to the same four lines, landing before or after this one, with the same tests); leave it (the design would fix the device and knowingly ship the worse of the three cases) |
| 2026-08-07 | *Level 2.* The quads travel in a **parallel sparse map** — `outlines`, beside `bounds` — rather than by widening `bounds` to a shape type | `bounds` is an approved Phase 1 *and* Phase 2 contract, and every phase since Phase 3 has held the rule that no approved signature is edited; widening it rewrites every Rust and TypeScript consumer for elements that are not turned at all. Sparse also answers §3.2 structurally: the common document publishes an empty map, so a repaint carries zero extra bytes | Widen `bounds` to `Outline { rect, quad: Option<Quad> }` (one map, desync impossible — and it edits two approved contracts and touches every consumer of a field that is read on every `pointermove`) |
| 2026-08-07 | *Level 2.* Two maps keyed alike get a **containment invariant**, not a convention: every key in `outlines` exists in `bounds`, and `quad.bounds()` lies inside the published rect | The parallel map's one real cost is that nothing forces the two to stay in step — the positional-metadata failure this project has already logged. Equality will not serve, because a posed device's rect unions the visible side faces while its quad is the front face alone. Containment is the strongest true statement, and it is one Rust test over any laid-out sheet | State the rule in a comment (a rule you have to know about holds until the next file); assert equality (false by construction for every extruded device) |
| 2026-08-07 | *Level 2.* A posed device publishes its **front face** — `projection.face()` — not a hull of the face and its visible side faces | The hull is a variable-length polygon: not `Quad`, not `Copy`, a new type across the IR, the boundary and the editor, for an extruded strip of roughly 2% of the body width. Deciding it here rather than at Level 4 is the standing rule about reading the type that will hold the result — `Quad` is already `Copy` with 65 uses, and it fits | Convex hull of face plus sides (accurate at every angle, and the type cost lands on three layers for a few pixels); publish the face but hit-test the old AABB (outline and hit area visibly disagree — the exact thing capability 3 exists to end) |
| 2026-08-07 | *Level 3.* Corners are ordered **clockwise from the element's own top-left**, not from the screen's | `corners(half)` already produces that order for the projection, and the roll and text paths match it by building their corners before transforming. Index 0 is then the same physical corner at every angle, so a handle stays on the corner it was placed on instead of jumping the moment a device turns past 90° | Order by screen position (stable to look at, and the scale handle changes which corner of the device it belongs to mid-drag) |
| 2026-08-07 | *Level 3.* A rotated caption's published **rect** changes value — from the pre-rotation rect to the AABB of the drawn shape | The repair from the defect entry above, stated as a flow: it is what the device path has always published, it is what makes the containment invariant true for text, and it fixes the worst case on its own for any consumer that never looks at a quad. Type and meaning are unchanged, so no contract moves | Publish the quad and leave the rect as it is (the invariant is then false for text, and every non-quad consumer keeps the defect) |
| 2026-08-07 | *Level 3.* `outlines` is **always present, often empty** — never an absent or optional field on the wire | An absent field and "nothing on this sheet is turned" must not be the same value, or a stale worker reads as a flat document and the editor cannot tell. The empty map is also the common case, which is what makes §3.2 a non-question | `Option`-wrap it to save bytes on the common path (an empty map is a handful of bytes and the ambiguity is permanent) |
| 2026-08-07 | *Level 4.* **`Quad` moves from `marquee-render::layout::ir` to `marquee-scene::values`**, with `bounds` and `translated`, and the IR re-exports it | It has to cross to TypeScript, and in this project everything that crosses is schema-generated rather than hand-written — which needs `Serialize` and `JsonSchema`, and a home in the crate `emit-schema` can see. `Rect` and `Point` already made exactly this trip and are imported *by* the IR (`ir.rs:13`), so the shape of the answer is precedent rather than invention. The methods travel because `marquee-render` cannot `impl` a foreign type. Re-exporting leaves all 65 use sites untouched | Hand-write the TypeScript type (the one thing this project's generator exists to prevent, and the first thing to drift); define a second serializable quad in the domain and convert (two quad types, and the conversion is where they start disagreeing) |
| 2026-08-07 | *Level 4.* `Affine::map_rect` is re-expressed as `self.map_quad(rect).bounds()` | `map_rect` already builds the four transformed corners and throws them away on the last line (`ir.rs:450`). Naming that half is the whole of what the roll and text producers need, and deriving the box from the shape means the published rect cannot disagree with the published quad for anything that goes through a transform | Add `map_quad` beside `map_rect` and leave both (the same four corners computed twice, by two functions that must agree forever) |
| 2026-08-07 | *Level 4.* `text.rs` gains `turn(block, bounds) -> Option<Affine>`, and `decorate` is handed the transform rather than reading `block.rotation` again | The drawn shape and the published shape come from one decision. Reading the field twice is how a rotation guard and a rotation transform end up disagreeing about the threshold — and `decorate` currently applies its own `.filter(|angle| angle.0 != 0.0)` inline at `:644`, which is exactly the kind of condition that gets copied and then edited on one side | Publish from `emit` and let `decorate` keep reading the field (two readers of one value, with a filter on one of them) |
| 2026-08-07 | *Level 4.* `handleAnchors` returns each handle's point **and an outward direction**, rather than a screen-space position | A handle must stay the same size and standoff on screen at any zoom, and today that is what the CSS `-18px` offsets do. Returning sheet-space points alone would force the component to re-derive which way is "outside" a turned shape; returning positions in client pixels would put the frame↔sheet transform inside a geometry function that is otherwise pure and testable | Return positions already offset in sheet space (the standoff then scales with zoom and the handle drifts into the shape); let the component work out the normals (untested geometry in a `.svelte` file) |
| 2026-08-07 | *Implementation, layer 2.* **`text::emit` returns the glass panel it drew**, and `glass_panel` is deleted | Found while implementing: `glass_panel` read the box's rectangle back out of `pass.bounds`, so the moment a rotated box published the AABB of its turned shape, a glass caption would frost a panel grown to its bounding box. The published rect is *hit-test geometry* and follows the rotation; the panel is a *drawing input* and does not. One field cannot be both, and the rectangle is known inside `emit` and nowhere else | Keep the box's rect unrotated (containment then fails for the box, so either the invariant weakens or a rotated box publishes no quad); recover the rect by un-rotating the published corners inside `glass_panel` (inverse arithmetic re-deriving a value that was exact one function earlier) |
| 2026-08-07 | *Implementation, layer 2.* `publish(pass, at, rect, turn)` is a helper L4 did not name | It is the one place the rule "the published rect is the box around what is **drawn**" lives, and both the block and its box go through it. The alternative was that sentence implemented twice, in the two places that must not disagree | Insert into `bounds`/`outlines` at each call site (two copies of the rule, and the box's copy is the one that was already wrong) |
| 2026-08-07 | *Implementation, layer 4.* `containsPoint` is same-side-of-every-edge, not a winding test | A device turned past 90° projects to a quad wound the other way — a containment test that assumed one direction would stop selecting exactly when the device turns away, which is the case the feature exists for. Proven by a test that reverses the corner order | Assume the documented clockwise order (true of every producer today, and silently false for half the poses the renderer can draw) |
| 2026-08-07 | *Implementation, layer 4.* `Overlay.svelte` draws **one SVG of polygons** for the whole frame, and the unturned case goes through `cornersOf` | No "is it turned" branch exists in the component, so the common path and the turned path cannot drift. A CSS `outline` cannot describe a quad at all, which is what forced the change of element rather than of styling | Keep the CSS outline for unturned elements and add an SVG for turned ones (two renderers for one affordance, differing in colour and thickness the first time either is touched) |
| 2026-08-07 | *Implementation, UI session.* **Verified in the running editor: the quad reaches the browser and the outline draws as the shape.** Hit-testing at the shape's edge is **unconfirmed** — see Open Question 2 | The session ran against a document turned hard on purpose (device at `rotateY -48 / rotateX 22`, caption at 45°), because `iso-left` — the obvious fixture — has a quad that hugs its own bounding box within about 25 screen pixels, so it cannot tell a working hit-test from a broken one. The outline drawing slanted is the evidence that matters most: it means the map crossed the boundary, survived the worker, reached the reactive mirror and was read by the component, which is the join no unit test can reach | Call it verified on the strength of the outline alone (the outline and the hit-test read the same map but through different code — one is not evidence for the other) |
| 2026-08-07 | *Review fix.* **`containsPoint` returns `false` for a shape that produced no side at all.** The critical finding | A collapsed quad is on every side of every point at once, so answering "inside" handed it the entire sheet — and with an area of zero, smallest-area-wins then put it ahead of every real element, so an invisible device won every click anywhere with nothing on screen explaining it. Reachable and confirmed against the pipeline: a device at `"scale": 0` with any rotation publishes four identical corners, posed *and* rolled, and **raises no diagnostic**. A regression from this delta specifically — the rectangular test it replaced matched a single point for a zero-size rect, not the plane. The standing rule that degrade-don't-refuse guarantees out-of-range values reach the consuming stage, so that stage needs a formulation holding at the extremes | Guard in `hitTest` by skipping zero-area shapes (the same fix one layer further from the cause, leaving `containsPoint` wrong for every other caller); clamp the scale upstream (changes what renders, to fix what selects) |
| 2026-08-07 | Design approved at Level 4. Status set to `approved` — ready for implementation | L1–L4 all persisted. Every L3 flow maps to at least one contract and no contract exists without a flow behind it. The one open question was resolved at Level 1. Requirement-spec drift check complete: one additive §8.6 override and four notes written to `docs/spec.md` `## Links`, with no reversals — nothing in the design contradicts the spec | — |

## Open Questions

1. ~~**Does the gap cover roll and text rotation, or only the 3D pose?**~~ Resolved 2026-08-07 at Level 1 — anything rotated. See the Decisions Log.
2. **Open: does a click in the dead corner of a turned element's bounding box still select it?** Reported during the UI session on a caption rotated 45°; the outline drew correctly as a slanted band, and the console was clean on load and reload.

   What has been ruled out, with evidence: the renderer publishes the right quad for that exact document (run through `layout::sheet` directly); the shipped `containsPoint` rejects all four corners of that caption's bounding box and accepts only the band, run against the published numbers; `setOutlines` is wired and the interaction model reads the same object the overlay draws from; the canvas preserves its aspect ratio, so the click→sheet mapping uses one honest factor. The outline drawing slanted proves the map reaches the browser.

   What is not ruled out: where the click actually landed — at 45° the band crosses the square corner to corner, so only four triangular wedges are dead — or something observable only in a live browser. Left open by the author's call ("not bothersome"), and recorded rather than closed so the next reader finds a question instead of an assumption. To settle it: drive the editor with the browser extension, or add a temporary `window` hook and print what the interaction model holds at click time.

## Constraints

Spec §2/§3 constraints apply in full — see [[image-marquee]] `## Constraints` for all 14. The ones this design is defined by:

- **#1: one renderer crate, two targets.** The quad is computed in Rust, once, and travels. Deriving it in TypeScript is the parallel implementation the whole boundary exists to prevent — the same reason Phase 3 put `bounds` on `PreviewResponse` rather than laying the sheet out again in the host.
- **§8.6, as amended by [[inspector]].** Hit-test geometry crosses on the preview response; the main thread owns no bitmap and no layout, and a per-mousemove round trip would queue behind an unpreemptable render.
- **§3.2: the preview holds 60 fps.** Whatever this publishes rides *every* `PreviewResponse`, for every element, on every repaint. Payload growth is a frame-budget question, not a taste one.
- **No approved signature is edited.** Every phase since Phase 3 has held to this; additions are additive and defaulted. `LaidOutSheet.bounds` and `PreviewResponse.bounds` are approved Phase 1 and Phase 2 contracts.
- **#7: JSON is the source of truth.** This publishes derived geometry. It adds no schema leaf, so §2.4's manifest coverage is untouched and no document changes shape.

## Design: Level 1 -- Capabilities

Approved 2026-08-07. Three capabilities. The "state in repo" check is the standing pre-scope rule — there is no §12 row here, but Phase 4 had already built half of this and left it unpublished.

| # | Capability | State in repo before this design |
|---|---|---|
| 1 | **Click a turned element where it is.** The drawn outline selects; the empty corners of the box around it do not. | Absent. `hitTest` is `contains(rect, at)` with smallest-area wins (`canvas/geometry.ts:65`). |
| 2 | **Handles on the true corners.** Scale, rotate and tilt grips sit on the real corners and follow the rotation as it changes. | Absent. `place(rect)` positions handles as percentages of an axis-aligned box (`canvas/Overlay.svelte:71`). |
| 3 | **The selection outline is the shape.** The highlight traces the quad, so what was grabbed and what is lit are one object. | Absent. `.selected` is a CSS `outline` on a rectangle. |

All three apply to the posed device, the rolled device, and the rotated text block with its box.

**Already built, reused not rebuilt.** `Projection::face() -> Quad` returns the front face clockwise from top-left in sheet space, and `quad_of(rect)` turns any rectangle of the device's plane with it (`layout/project.rs:81`). Phase 4 computes both, and `outline()` discards them into `projection.bounds(thickness)` at `device.rs:481`. The maths exists; nothing publishes it.

**Three producers, three different wrongs** — the table that made the scope decision:

| Producer | Publishes today | Failure |
|---|---|---|
| Posed device (`device.rs:488`) | AABB of the projected quad | Superset — selects in empty corners, handles offset |
| Rolled device (`device.rs:489`) | AABB of the rotated body | Superset, same shape of wrong |
| Rotated text block / box (`text.rs:97`, `:592`) | The **unrotated** rect | Neither superset nor subset — selects where nothing is drawn |

**Explicit non-capabilities.**

- **Snapping stays axis-aligned.** A turned element has no axis-aligned edges to line up with, and §8.4's guides are horizontal and vertical lines.
- **The rubber band stays rectangular.** Band-versus-quad intersection for a gesture whose whole affordance is a rectangle buys nothing.
- **No new editable property.** This publishes what layout already computes.
- **No pixel-accurate hit-testing.** The quad is the body, as the AABB was — buttons still sit outside it, exactly as `device.rs:800` already asserts for the flat case.

**Simplicity check.** Merging 1–3 into one "manipulate a turned element where it appears" was considered and rejected: they fail separately and can ship separately — 1 is Rust plus the boundary with no DOM work, 2 and 3 are DOM. Keeping them apart also keeps honest that 1 alone fixes the annoying half.

## Design: Level 2 -- Components

Approved 2026-08-07. Clean architecture, as every phase since Phase 1. Nothing joins the dependency graph: no new crate, no new module, no new op. Four components, all extending existing ones.

| # | Component | Layer | Owns |
|---|---|---|---|
| 1 | **Outline publication** `marquee-render::layout` (`device.rs`, `text.rs`, `mod.rs`) | Application | The true-corner quad for every element whose ops are transformed, produced beside the rect already inserted, and the sparse map on `LaidOutSheet` that carries them. |
| 2 | **Boundary transport** `marquee-wasm::protocol` → `editor/src/lib/render/protocol.ts` | Driver | Getting the map across on `PreviewResponse` and into the editor's mirror. One field, sparse rather than flagged. |
| 3 | **Polygon geometry** `editor/src/lib/canvas/geometry.ts` | Presentation | Point-in-quad, and the single rule every consumer asks: *what shape is this path?* — quad where one was published, rect otherwise. |
| 4 | **Handle placement** `editor/src/lib/canvas/Overlay.svelte` (+ `interaction.ts`'s centre) | Presentation | Drawing the outline as a polygon and pinning handles to corner points instead of CSS percentages of a box. |

```
   marquee-scene     ── untouched. No schema leaf, no aggregate, no domain change.
                          │
   marquee-render    layout/device.rs  ── projection.face() / roll affine ─┐
                     layout/text.rs    ── rotate_about(bounds.center())  ──┤ (1)
                     layout/mod.rs     ── LaidOutSheet.outlines ◀──────────┘
                     raster/           ── untouched: still only the DrawList IR
                          │
                          ▼
   marquee-wasm      PreviewResponse.outlines  (2)      marquee-cli ── ignores it, as it ignores bounds
                          │
                          ▼
   editor            render/protocol.ts ─▶ app/editor.svelte.ts (mirror)
                          │
                          ├──▶ canvas/geometry.ts   ── shape lookup + point-in-quad (3)
                          └──▶ canvas/Overlay.svelte ── polygon + corner handles    (4)
                                    canvas/interaction.ts ── reads the centre, writes nothing new
```

**Challenged and cut.** A shared "quad producer" helper — each of the three emitters already holds the transform it applies (a `Projection`, a roll `Affine`, a text `Affine`), so the helper would be handed the transform anyway. A `hit_test(point)` boundary method — Phase 3 already rejected it, because a round trip per `pointermove` queues behind an unpreemptable render. Any change to `raster/` — the quad is metadata about ops, not an op.

**DDD.** No domain model changes. `marquee-scene` is not opened: this publishes derived geometry, not document state, so no aggregate, entity or value object is in play. `Quad` is already an IR value type — `Copy`, 65 uses across the crates — and is reused unchanged.

**Architecture check.** Dependency direction unchanged: `layout` produces, drivers carry, presentation consumes, nothing flows back. `raster/` still imports only the `DrawList` IR. The CLI ignores `outlines` exactly as it ignores `bounds`, so §4.1 is untouched — this is editor geometry, not driver policy. §3.2 is answered structurally rather than by measurement: the map holds an entry only for an element that is actually turned, so an unturned document adds nothing to any `PreviewResponse`.

## Design: Level 3 -- Interactions

Approved 2026-08-07. Five flows. Capability 1 → Flows 1–4, capability 2 → Flow 5, capability 3 → Flow 5.

### Flow 1 — A turned device publishes its outline

```
layout::device::emit
   │ placement, pose, projection, thickness      (unchanged)
   ├─▶ outline(...)  ─────────────▶ pass.bounds[at]    = AABB      (unchanged)
   └─▶ shape(...)    ─────────────▶ pass.outlines[at]  = Quad      (new, Option)
              posed   → projection.face()
              rolled  → body's four corners through rotate_about(degrees, body.center())
              neither → None, nothing inserted
```

The rect stays what it is: still what snapping and the rubber band read, and for a posed device still the union with the visible side faces. Only the *hit shape* becomes the quad.

**Corner order is the element's own space** — clockwise from top-left, which `corners(half)` already guarantees for the projection and which the roll path matches by building its corners before transforming them. Not cosmetic: index 0 is then the same physical corner at every angle, so a handle stays on the corner it was placed on instead of jumping when the device turns past 90°.

### Flow 2 — A rotated caption publishes its outline (the defect path)

```
layout::text::emit
   │ bounds = the unrotated rect     (unchanged — glyph layout, box_ops and decorate all measure from it)
   │
   ├─ block.rotation is None ──▶ pass.bounds[at] = bounds, no outline        (unchanged)
   └─ block.rotation = θ ─────▶ affine = rotate_about(θ, bounds.center())
                                  pass.outlines[at]      = affine over bounds' four corners
                                  pass.outlines[at/box]  = affine over the box rect's corners
                                  pass.bounds[at]        = that quad's AABB   ← was the unrotated rect
```

The published rect changes value, not type or meaning: from "the rect before rotation" — neither a superset nor a subset of what is drawn — to the AABB of the drawn shape, which is what the device path has always published. It is what makes the containment invariant true for text, and it is the repair on its own for any consumer that never looks at a quad.

### Flow 3 — The outlines reach the editor

```
layout::sheet ──▶ LaidOutSheet.outlines
      │
      ▼
Session::render_preview ──▶ PreviewResponse.outlines ──▶ worker `previewPainted`
      │
      ▼
render/session.ts ──▶ editor.svelte.ts:  this.outlines = meta.outlines   (reactive mirror)
                                          this.canvas.setOutlines(meta.outlines)
```

The field is **always present, often empty** — an absent field and "nothing is turned" must not be the same value, or a stale worker reads as a flat document. The overlay reads the editor's reactive mirror, never `interaction.outlines`: the interaction model is deliberately non-reactive, so reading it from a `$derived` computes once at mount when no preview has landed. `Overlay.svelte:31` already carries that comment for `bounds`; the second field inherits the rule rather than rediscovering it.

### Flow 4 — A click lands on a turned element

1. `sheetPoint(event)` — unchanged; the frame↔sheet transform is untouched.
2. `hitTest` asks one question per path — **what shape is this?**, the published quad if there is one and the rect otherwise — then tests containment against that shape.
3. Smallest-area-wins is unchanged, with the area taken from the same shape (a quad's own area, not its box). A caption inside a device still beats the device.
4. The rubber band is untouched: rect against rect, per the Level 1 non-capability.

### Flow 5 — Handles are drawn and grabbed

```
Overlay, per element in this frame
   │ shape = outlines[path] ?? corners of bounds[path]     ← one code path draws both
   │
   ├─ outline  ─▶ polygon through the four corners        (selected and hover alike)
   └─ handles  ─▶ pinned to points derived from the corner list, in the element's own space:
                     scale  → corner 2
                     rotate → outside the midpoint of edge 0→1
                     tilt   → outside the midpoint of edge 3→2   (device only)

grab(kind, path, event) ──▶ interaction.beginHandleDrag(kind, path, sheetPoint(event))   (unchanged)
                                 │
                                 └─ centre for scale and rotate = the shape's centroid, not rect.center
```

A rectangle yields its own four corners in the same order, so an unturned element takes the identical path — there is no "turned" branch in the overlay, which is what keeps the two cases from drifting apart. `bindingFor` is untouched: what each handle *writes* does not change, only where it sits. The move binding is delta-only and never reads the shape.

## Design: Level 4 -- Contracts

Approved 2026-08-07. Rust for the crates, TypeScript for the editor. Every addition is additive; no approved signature from Phases 1–7 is edited.

### The type that crosses (`marquee-scene/src/values.rs`)

`Quad` lives in `marquee-render::layout::ir` today, with no `Serialize` and no `JsonSchema` — as written it cannot cross. `Rect` and `Point` solved this by living in the domain and being imported *by* the IR (`ir.rs:13`), and everything crossing to TypeScript is schema-generated rather than hand-written (`emit-schema.rs`). So the type moves, and its two methods move with it: an `impl` on a foreign type is not available to `marquee-render`.

```rust
/// Four corners, clockwise from the shape's own top-left.
///
/// Here rather than in the renderer's IR for the same reason `Rect` and `Point`
/// are: it crosses to TypeScript, so its schema has to be generated.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Quad(pub [Point; 4]);

impl Quad {
    pub fn bounds(&self) -> Rect;                       // moved, unchanged
    pub fn translated(self, dx: f32, dy: f32) -> Self;  // moved, unchanged
    /// A rectangle's own corners, in that order — the identity case every
    /// consumer needs so an unturned element takes the same path.
    pub fn of(rect: Rect) -> Self;
}
```

`marquee-render::layout::ir` re-exports it, so all 65 existing use sites are untouched.

### C1 — Outline publication (`marquee-render`)

```rust
// layout/ir.rs — map_rect becomes `self.map_quad(rect).bounds()`, so one
// function produces the shape and the box that contains it.
impl Affine {
    /// The transformed rectangle's four corners, in order.
    pub fn map_quad(self, rect: Rect) -> Quad;
}

// layout/mod.rs
pub struct LaidOutSheet {
    pub draw_list: DrawList,
    pub computed: BTreeMap<JsonPointer, ConcreteValue>,
    pub bounds: BTreeMap<JsonPointer, Rect>,
    /// True corners of every element whose ops are transformed, keyed as
    /// `bounds` is. **Sparse**: an entry only where the element is turned, so
    /// an upright document publishes nothing. Every key here also exists in
    /// `bounds`, and its `bounds()` lies inside the rect published there.
    pub outlines: BTreeMap<JsonPointer, Quad>,
}

// layout/device.rs — beside `outline`, which keeps its signature and meaning
/// The device's true corners, or `None` where it is square-on.
fn shape(placement: &Placement, projection: Option<&Projection>, pose: Option<PoseAngles>) -> Option<Quad>;

// layout/text.rs
/// The block's rotation as a transform, or `None` when it is upright.
///
/// One place decides it: `decorate` is handed the transform rather than reading
/// `block.rotation` a second time, so the shape that is drawn and the shape that
/// is published cannot disagree.
fn turn(block: &TextBlock, bounds: Rect) -> Option<Affine>;
```

### C2 — Boundary (`marquee-wasm`, `emit-schema`)

```rust
pub struct PreviewResponse {
    // … existing fields unchanged …
    /// Always present, often empty — see the Decisions Log.
    pub outlines: BTreeMap<String, Quad>,
}

// marquee-scene/src/bin/emit-schema.rs
struct GeneratedTypes {
    // … scene, diagnostic, bounds, computed, provenance, device …
    outline: Quad,
}
```

`serialize_maps_as_objects(true)` is already set (`shim.rs:213`), so this arrives as an object rather than a JS `Map` — the trap this project logged once.

### C3 — Polygon geometry (`editor/src/lib/canvas/geometry.ts`)

```ts
/** Regenerated from the Rust schema — a newtype over `[Point; 4]`. */
export type Quad = [Point, Point, Point, Point];

/** The four corners of anything selectable, clockwise from its own top-left. */
export type Corners = Quad;

/**
 * The shape a path presents to the pointer: its published quad where there is
 * one, its rect's own corners otherwise. `undefined` where neither exists.
 */
export function shapeOf(
  path: string,
  bounds: Readonly<Record<string, Rect>>,
  outlines: Readonly<Record<string, Quad>>,
): Corners | undefined;

export function cornersOf(rect: Rect): Corners;
export function containsPoint(shape: Corners, at: Point): boolean;
export function areaOf(shape: Corners): number;
export function centroid(shape: Corners): Point;

/** Widened by one argument. Smallest-area-wins is unchanged. */
export function hitTest(
  bounds: Readonly<Record<string, Rect>>,
  outlines: Readonly<Record<string, Quad>>,
  at: Point,
): string | null;

/** Unchanged — the band stays rectangular (Level 1 non-capability). */
export function hitTestRegion(bounds: Readonly<Record<string, Rect>>, band: Rect): string[];

/**
 * A handle's anchor: where it sits, and which way is away from the shape.
 *
 * The direction is what keeps a handle the same size on screen at any zoom —
 * the component offsets along it in client pixels, so the anchor itself stays
 * in sheet space and stays testable.
 */
export interface Anchor {
  readonly at: Point;
  readonly out: Point;
}

export interface HandleAnchors {
  readonly scale: Anchor;
  readonly rotate: Anchor;
  readonly tilt: Anchor;
}

export function handleAnchors(shape: Corners): HandleAnchors;
```

`snap`, `frameRectFor`, `contains`, `intersects`, `right`, `bottom` and `isFrame` are unchanged.

### C4 — Interaction and transport (`editor/src/lib/`)

```ts
// render/protocol.ts
| {
    t: 'previewPainted';
    seq: number;
    painted: number[];
    bounds: Record<string, Rect>;
    outlines: Record<string, Quad>;
    computed: Record<string, ConcreteValue>;
  }

export interface PreviewResponse {
  // … existing fields …
  outlines: Record<string, Quad>;
}

// canvas/interaction.ts
export interface CanvasInteraction {
  // … existing members unchanged …
  setOutlines(outlines: Readonly<Record<string, Quad>>): void;
  readonly outlines: Readonly<Record<string, Quad>>;
}
```

Internally, `Binding.apply` gains the centre as a parameter rather than deriving it from `from` — `apply(from, centre, delta, start, at, opening)` — so scale and rotate turn about the shape's centroid. `bindingFor` is otherwise untouched: what each handle writes does not change. `app/editor.svelte.ts` gains `outlines = $state<Readonly<Record<string, Quad>>>({})`, mirrored beside `bounds` at the same place (`:174`).

**No failure types.** Every function here is total: a missing key yields `undefined` and falls back to the rect, which is what an unturned element publishes anyway.

**Traceability.** Flow 1 → `shape()` + `LaidOutSheet.outlines`. Flow 2 → `turn()` + `Affine::map_quad`. Flow 3 → `PreviewResponse.outlines` + `previewPainted` + `setOutlines`. Flow 4 → `hitTest` + `shapeOf` + `containsPoint` + `areaOf`. Flow 5 → `handleAnchors` + `cornersOf` + `centroid`. No contract exists without a flow behind it.

**The invariant, as a test rather than a comment.** Over any laid-out sheet: every key in `outlines` exists in `bounds`, and `outlines[k].bounds()` is contained by `bounds[k]`.

## Design Summary

Approved 2026-08-07 at Level 4. The first design after §12's delivery plan closed — the fidelity gap [[depth]] recorded on purpose, plus a defect found while scoping it.

**Components and layers.** No new crate, module or op. `marquee-render::layout` gains a sparse `outlines` map on `LaidOutSheet` and one producer per turned element (Application); `marquee-wasm` carries it on `PreviewResponse` (Driver); `canvas/geometry.ts` gains polygon geometry and `Overlay.svelte` pins handles to corner anchors (Presentation). `marquee-scene` is opened only to receive `Quad`, which has to live where the schema emitter can see it.

**Key contracts.** `Quad` in `marquee-scene::values` with `bounds`, `translated` and `of`; `Affine::map_quad`, with `map_rect` re-expressed through it; `LaidOutSheet.outlines` and `PreviewResponse.outlines`; `shape()` in `device.rs` and `turn()` in `text.rs`; `shapeOf`, `containsPoint`, `areaOf`, `centroid`, `handleAnchors` and a widened `hitTest` in `geometry.ts`; `setOutlines` on `CanvasInteraction`.

**Architectural constraints held.** `raster/` is untouched and still imports only the `DrawList` IR — the quad is metadata about ops, not an op. No schema leaf is added, so §2.4's CI-verified manifest coverage is unaffected and no document changes shape. Nothing is derived in TypeScript that Rust already knows. §3.2 is answered structurally: the map is sparse, so an upright document publishes nothing. `bounds` keeps its type, its meaning and its key set; only a rotated caption's *value* is corrected.

**Domain model.** Unchanged. This publishes derived geometry, not document state — no aggregate, entity or policy. `Quad` joins `Rect` and `Point` in `values.rs` as a geometry value type, immutable and `Copy`, by the same reasoning that put them there.

**Open questions resolved during design.** One: the scope covers anything rotated, not the 3D pose alone.

**Known gaps, recorded rather than deferred silently.** The posed device publishes its front face, so the extruded side strip — roughly 2% of the body width — is outside the hit shape; today it is inside only because the AABB over-covers everything else too. Snapping and the rubber band stay axis-aligned by decision, so a turned element still snaps by its box. **Edge-accurate hit-testing is unconfirmed in the running app** — Open Question 2, with everything that has been ruled out written beside it.

**Drift check.** Complete. One additive §8.6 override, three notes and one defect note written to `docs/spec.md` `## Links`; no reversals, because nothing here contradicts the spec.

## Key Files

| Path | Role |
|---|---|
| `docs/spec.md` | Canonical requirement doc — §5.3, §8.4, §8.6 |
| `.lattice/context/depth.md` | Phase 4 blueprint — records this gap and the rejected alternative |
| `.lattice/context/posed-handles.md` | This context anchor doc |

### Written

| Path | Component | Layer |
|---|---|---|
| `crates/marquee-scene/src/values.rs` | `Quad` with `of`, `bounds`, `translated` and the four derives — 4 tests | Domain |
| `crates/marquee-scene/src/lib.rs` | `Quad` in the `values` re-export | Domain |
| `crates/marquee-scene/src/bin/emit-schema.rs` | `outline: Quad` in `GeneratedTypes` | Domain (tooling) |
| `crates/marquee-render/src/layout/ir.rs` | ① `pub use marquee_scene::Quad`; `Affine::map_quad`, with `map_rect` derived from it | Application |
| `crates/marquee-render/src/layout/mod.rs` | ① `outlines` on `Pass` and `LaidOutSheet`; `with_glass` takes the panel from `emit` — 2 tests | Application |
| `crates/marquee-render/src/layout/device.rs` | ① `shape()` — 3 tests | Application |
| `crates/marquee-render/src/layout/text.rs` | ① `turn()`, `publish()`, `box_ops` returns its panel, `glass_panel` deleted — 5 tests | Application |
| `crates/marquee-wasm/src/protocol.rs` | ② `PreviewResponse.outlines` | Driver |
| `crates/marquee-wasm/src/session.rs` | ② both construction sites — 2 tests | Driver |
| `editor/src/lib/scene/generated.ts` | regenerated — `Quad` | Presentation (generated) |
| `editor/src/lib/render/protocol.ts` | ② `previewPainted` and `PreviewResponse` | Presentation |
| `editor/src/worker/preview.ts` | ② passes the map on | Presentation |
| `editor/src/lib/render/session.ts` | ② `PreviewMeta.outlines` | Presentation |
| `editor/src/lib/app/editor.svelte.ts` | ② the reactive mirror | Presentation |
| `editor/src/lib/canvas/geometry.ts` | ③ `Corners`, `cornersOf`, `shapeOf`, `containsPoint`, `areaOf`, `centroid`, `handleAnchors`, widened `hitTest` — 20 tests | Presentation |
| `editor/src/lib/canvas/interaction.ts` | ④ `setOutlines`, the centroid centre — 2 tests | Presentation |
| `editor/src/lib/canvas/Overlay.svelte` | ④ the polygon layer and anchored handles | Presentation |
| `editor/src/lib/canvas/Overlay.test.ts` | ④ the reactive join, through a mounted component — 8 tests | Presentation |

### Planned

| Path | Component | Layer |
|---|---|---|
| `crates/marquee-scene/src/values.rs` | `Quad` moved here, plus `of` | Domain |
| `crates/marquee-scene/src/bin/emit-schema.rs` | `outline: Quad` in `GeneratedTypes` | Domain (tooling) |
| `crates/marquee-render/src/layout/ir.rs` | ① re-export `Quad`; `Affine::map_quad`, with `map_rect` derived from it | Application |
| `crates/marquee-render/src/layout/mod.rs` | ① `LaidOutSheet.outlines` and the `Pass` field behind it | Application |
| `crates/marquee-render/src/layout/device.rs` | ① `shape()` — the face quad, or the rolled body's corners | Application |
| `crates/marquee-render/src/layout/text.rs` | ① `turn()`; outlines for the block and its box; the published rect becomes the drawn shape's AABB | Application |
| `crates/marquee-wasm/src/protocol.rs` | ② `PreviewResponse.outlines` | Driver |
| `crates/marquee-wasm/src/session.rs` | ② carries the map through | Driver |
| `editor/src/lib/scene/generated.ts` | regenerated — `Quad` | Presentation (generated) |
| `editor/src/lib/render/protocol.ts` | ② `previewPainted` and `PreviewResponse` | Presentation |
| `editor/src/worker/preview.ts` | ② passes the map on | Presentation |
| `editor/src/lib/render/session.ts` | ② splits it out beside `bounds` | Presentation |
| `editor/src/lib/app/editor.svelte.ts` | ② the reactive mirror, beside `bounds` | Presentation |
| `editor/src/lib/canvas/geometry.ts` | ③ `shapeOf`, `containsPoint`, `areaOf`, `centroid`, `handleAnchors`, widened `hitTest` | Presentation |
| `editor/src/lib/canvas/interaction.ts` | ④ `setOutlines`; centroid as the centre for scale and rotate | Presentation |
| `editor/src/lib/canvas/Overlay.svelte` | ④ polygon outline and anchored handles | Presentation |
