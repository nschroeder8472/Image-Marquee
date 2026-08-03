---
feature: depth
requirement_doc: docs/spec.md
created: 2026-08-02
status: complete
---

# Depth (Phase 4)

> Phase 4 — the 3D pose and its homography (§5.3), thickness extrusion, and the contact shadow. Exit criteria per spec §12: **"Parity with the paid tools."**

Sibling designs, all approved and binding here:

- [[image-marquee]] — Phase 1 (Core) plus the complete §7 schema. `Pose`/`PoseAngles`, `ShadowSpec.elevation`, `DeviceElement.thickness`, the `DrawList` IR including `DrawOp::Mesh` and `MeshCell`, and the `layout`/`raster` split are fixed inputs.
- [[editor-shell]] — Phase 2 (WASM + shell). The worker protocol and `PreviewResponse` are fixed inputs.
- [[inspector]] — Phase 3 (Inspector), complete. The rail already ships controls for pose angles, perspective, thickness and contact shadow; they write valid JSON that renders flat. This phase is what makes them live.

## Decisions Log

<!-- Add new at bottom. Never remove. -->

| Date | Decision | Reasoning | Alternatives Considered |
|------|----------|-----------|------------------------|
| 2026-08-02 | Two of the five items §12's Phase 4 row names — **mesh gradients** and the **panorama scope toggle** — are recorded as already delivered in Phase 1 rather than re-scoped here | Verified in the source this session: `layout/background.rs:165` emits seeded mesh blobs in one blurred layer over the base, and `space: "sheet"` / `standalone` / `ImageFit::Panorama` are carried by spans and `frame_view` slicing. `background.rs:231` states why panorama needs no code of its own — it is `cover` handed a sheet-wide rectangle. Scoping work that exists would have produced a phase that looked bigger than it is and a review that could not tell new code from old | Re-open both as Phase 4 capabilities per §12's literal row (matches the spec's table, and the first honest question in each would have been "this already works — what is left?") |
| 2026-08-02 | Editor fidelity on a turned device (**capability 4**) is in scope, though §5.3 does not mention it | §5.3 was written before an editor existed. Phase 3 hit-tests, drags and snaps against `bounds`, and this phase makes the thing those numbers describe stop being an axis-aligned rectangle. Left unowned, tilting a device would quietly make it hard to select — a regression no phase would be responsible for | Renderer-only phase, editor fidelity deferred (smaller and truer to §5.3's text; ships a pose that is awkward to manipulate in the product Phase 3 exists to be). Confirmed with the author before Level 2 |
| 2026-08-02 | **The IR stays frozen.** `layout/project.rs` maps the device's *paths* — bezel, cutout, buttons, extrusion faces become projected polygons — and the screenshot, the one thing that is genuinely a bitmap, is emitted as the `DrawOp::Mesh` Phase 1 already built and already executes. No `LayerEffect::Warp`, no `raster/` change | Phase 1 froze the IR so this phase would touch `layout/` alone, and this is where that pays off. It also keeps every result assertable with `assert_eq!` on plain data rather than only through pixels, and the screenshot is resampled **once**, from source pixels, instead of twice through an intermediate offscreen whose resolution would become a new correctness question at 0.25× preview. Costs: curves are polygonized in layout, and the glare gradient's endpoints are projected while the gradient itself stays linear — a small error on a soft band | Follow §5.3 step 1 literally — add `LayerEffect::Warp { cells }` and have `raster/` render the group offscreen then warp that pixmap (exact for every paint, no polygonization; changes two layers, needs a constraint #5 amendment to [[image-marquee]], resamples everything twice, and leaves `DrawOp::Mesh { asset }` dead code nothing emits) |
| 2026-08-02 | `bounds` for a posed device is the **AABB of the projected quad**. Phase 3's TypeScript is untouched this phase | No contract moves, and capability 4's stated criteria both hold — a tilted device selects, and it drags under the pointer. The cost is honest and bounded: clicking the empty corner of the bounding box selects the device, and the four scale handles sit off the true corners at a visible offset. Recorded as a known fidelity gap rather than hidden | Publish the corner quad — `LaidOutSheet` gains a parallel map, `PreviewResponse` carries it, `canvas/geometry.ts` hit-tests the polygon (handles land where the device actually is; a Phase 1 *and* Phase 2 contract addition plus TypeScript work in an otherwise pure-Rust phase, and two sibling-doc edits under constraint #5). Self-contained follow-on — nothing built here needs rework to adopt it |
| 2026-08-02 | `focal` is a **clearance in the device's own pixel space**, and the camera sits `focal` in front of the *nearest rotated corner* rather than in front of the plane | Makes `d − z ≥ focal > 0` true by construction, so the projective divide cannot degenerate — and it needs to be, because the schema's own declared ranges reach the degenerate case (`rotateY: 45°`, `rotateX: 30°`, `focal: 500` puts a corner of a 1320 × 2868 device behind a camera placed at the plane) and `check_ranges` only *warns*, so out-of-range angles reach layout anyway. Reading `focal` as a clearance also keeps §8.3's 500…4000 range monotone at every device size, and `DeviceSpec` carries no physical dimensions, so a literal millimetre reading was never available | A `w ≤ ε` guard per corner (a defensive branch for a case the design can exclude — and the learnings say to write the invariant down instead, because the test that proves such a branch fires cannot be written); camera in front of the plane with the angles clamped at layout (clamping silently disagrees with the document the author is looking at) |
| 2026-08-02 | **L2's ①A is revised: `LayerEffect::Warp(Quad)`, not `PathData::Polygon`.** The whole flat composition is wrapped in one warped layer; `raster/` renders the group offscreen and maps it onto the quad | Writing the contracts turned up what the L2 recommendation had assumed away. `PathData` has no polygon variant, it is `Copy` at 62 use sites, and its own doc comment says it is *deliberately* not a general path type because "a general path would put curve flattening — a determinism risk — in the IR rather than in one rasterizer". ①A therefore changed the IR *and* argued with the reason the IR looks the way it does. Carrying the target **quad** rather than the cells keeps `LayerEffect` `Copy`, leaves flattening in `raster/`, renders the glare gradient and the cutout ellipse exactly rather than approximately, and lets a 0.25× preview pay a quarter of the cells — the performance item L3 had explicitly deferred. The one thing that gets worse is screenshot sharpness: it is resampled twice | `PathData::Polygon(Arc<[Point]>)` as L2 decided (emission stays in `layout/` alone; breaks `Copy` across the crate, moves flattening into the IR against a written Phase 1 rationale, and still approximates the glare gradient); `LayerEffect::Warp { cells }` as L2's option ①B spelled it (same offscreen mechanism, but a `Vec` in the effect breaks `Copy` too, and it puts a scale-dependent decision in the scale-independent stage) |
| 2026-08-02 | `DrawOp::Mesh` is **not** emitted by this phase, and is not dead either — `raster/`'s per-cell executor generalizes to take any source pixmap, so `DrawOp::Mesh` supplies an asset and `LayerEffect::Warp` supplies the group's offscreen | Keeps one implementation of the cell walk rather than two, and leaves the op Phase 1 built and tested reachable. Removing it would be a contract deletion for no gain | Delete `DrawOp::Mesh` now that nothing emits it (removes a contract Phase 1 approved, and a second consumer is one schema feature away); keep two separate cell walks (the same code twice, drifting) |
| 2026-08-02 | *Implementation, layer 1.* **L4 deviation:** `cells` takes `(src, onto)`, not `(src, onto, scale)` | By the time the executor runs, the quad and the source rectangle are both already in device space — the scale is in the geometry, so the parameter would be one nothing reads. The contract's intent is kept and tested: `PIXELS_PER_CELL` counts device pixels, and `a_warp_follows_the_render_scale` proves a 0.25× preview cuts a quarter-size quad | Pass `scale` and multiply by it (matches the signature literally, and double-counts the scale already present in the geometry) |
| 2026-08-02 | *Implementation, layer 1.* Warped cells are laid onto **a surface of their own** with `BlendMode::Source` and no antialiasing, then composited once through a mask of the quad's outline | Cells must overlap or antialiased edges leave a hairline of background along every join — measured, and visible. But overlapping cells drawn straight onto the target composite translucent content *twice*: a 50% group came out at 75% along every seam, which is the same defect with the sign flipped. Replacing on a private surface makes an overlap free. Replacing needs aliased cells, since a soft edge would overwrite solid pixels with partial ones, so the quad's own outline carries the antialiasing instead. Found in review of this layer | Overlap with source-over onto the target (lighter seams traded for darker ones); no overlap at all (the original hairlines); aliased cells with no mask (no seams, and a jagged outline on the flagship feature of the phase) |
| 2026-08-02 | *Implementation, layer 1.* Two Phase 1 defects fixed in passing, both in the mechanism this phase extends: `DrawOp::translated` carried a `Layer`'s effect unchanged, and `EVERYWHERE` was too wide for `tiny-skia` to accept | The first displaced any rotated group in every frame after the first — `TextBlock.rotation` today, and Flow V's `rotateZ` path tomorrow. The second meant a group whose source region was unbounded got no offscreen and drew nothing, silently; it is the reason the first warp rendered nothing. Both are recorded here rather than in [[image-marquee]] because the fix ships with this phase; both now have regression tests | Route Phase 4's roll around the first (leaves rotated captions broken); special-case the warp around the second (leaves the trap for the next effect that cannot bound its source) |
| 2026-08-02 | *Implementation, layer 2.* **L4 deviation:** `footprint` takes `thickness` | A contact patch is where the slab *meets* the surface, and a slab with depth touches along that depth — the base is a quad, not the bottom edge. Taking the parameter keeps all three depth-aware methods (`side_faces`, `footprint`, `bounds`) the same shape | Flatten the front face onto the ground plane as §5.3's wording suggests (needs no thickness, and casts the shadow of a sheet of paper rather than of a slab) |
| 2026-08-02 | *Implementation, layer 2.* A side face is culled by the sign of its **rotated outward normal**, not by the winding of its projected quad | The winding test is wrong under perspective, and wrong in a way that looks right: the divide makes all four side faces recede *inside* the front face's outline, where they keep a clockwise winding and are then painted over. It reported three visible edges on a pure yaw, including the two that are exactly edge-on. Caught by a test asserting which side shows | Test the projected winding (fewer concepts, and it answers a different question than the one asked); compare each face against the front face's silhouette (correct and far more work for the same answer) |
| 2026-08-02 | *Implementation, layer 3.* An ordinary shadow on a **posed** device is cast from its projected face, not only the contact variant | The elevation gate sent every other shadow to the untilted body's outline, putting a square-on shadow behind a turned device — and §7's own example is exactly that combination: `defaults.device.shadow: "soft"` with `iso-left` and `tilt-right` frames. Found in review of this layer, proven before it was called a defect | Gate on elevation alone as first written (the flagship document ships a shadow that disagrees with the object above it) |
| 2026-08-02 | *Implementation, layer 4.* **Flow X revised.** The contact shadow is cast from the device's own outline compressed onto the ground, not from the slab's base — reverting `footprint` to L4's no-argument signature | The base is the true contact patch and it is a *line*: yaw rotates only in x–z, so for any pose without pitch the base quad has zero screen height. `tilt-left`, `tilt-right` and `flat` cast nothing at all, and capability 3 promises a device that sits on a surface. Found by rendering the phase, not by testing it — 596 tests were green. §5.3's "project the quad onto the ground plane" reads this way too. Recorded plainly as an artistic construction: the compression stands for the viewing angle and is constant, while `elevation` drives distance, softness and weight | Keep Flow X as approved (honest to the design and to geometry; ships a capability that shows nothing on half the presets); project along an assumed light direction (real 3D, but puts a light in the renderer that the schema does not name — the reason the extrusion shading has none) |
| 2026-08-02 | *Implementation, layer 4.* The golden frame grew from 160×160 to 160×200 to hold a warped group | The golden's stated job is one instance of every primitive `raster/` executes, and the warp is a new one — a scratch surface, aliased cells and a mask, all of which a dependency bump could move. Adding a band nobody else draws in keeps a regression in it a localized diff, which is the property the file exists for | Overlay the warp on an existing region (no re-bless of unrelated pixels, and two primitives then share one diff); leave the warp out of the golden (constraint #3's enforcement stops covering the phase's headline feature) |
| 2026-08-02 | *Implementation, layer 4.* **§3.2 measured**, and the phase's cost is ~5%, not the ~10 ms a first reading suggested | Release, §7's example, `iphone-6.9` at 0.25×: layout 1.44 ms for the whole sheet; frame 0 posed **24.41 ms**; the same frame with its pose switched off and nothing else changed **23.12 ms**. The first comparison was against a *different* frame (15.12 ms) and measured the difference between frames, not the cost of the pose. Preview was already far over §3.2's 16.7 ms before this phase — the 18.9 ms in [[image-marquee]] was measured on different code — so the budget is a standing Phase 1 debt this phase adds ~1.3 ms to | Report the frame-to-frame difference as the feature's cost (wrong, and it would have sent the next session optimizing the warp, which the isolation shows is not where the time is) |
| 2026-08-02 | *Review fixes, layer 4.* The golden's warped band is painted in **translucent** stripes, not solid ones | Opaque art cannot tell `BlendMode::Source` from source-over, so the golden covered the warp's geometry while leaving the cell blend — the rule a review had already corrected once — unguarded by the one mechanism that catches dependency drift. Verified both ways: reverting `Style::replacing()` now fails the golden, restoring it passes | Leave the band opaque (one primitive is nominally covered, and the defect that actually occurred would re-bless clean) |
| 2026-08-02 | **Phase 4 complete.** All five components built across four reviewed layers, plus a cross-component pass. §5.3 is honoured end to end: a device turns, shows its depth, and sits on a surface | 596 tests green (baseline 542), `marquee-render` clippy clean, wasm target checks, golden re-blessed with the warp as a new primitive. §7's own example renders two turned frames and one flat one, verified as pixels rather than inferred. Three defects fixed along the way were **pre-existing** — rotated groups displaced by slicing, `EVERYWHERE` too wide for `tiny-skia`, and both now guarded. The two §12 items already delivered in Phase 1 stayed out of scope | Hold `complete` until §3.2's budget is met (the overrun predates this phase by ~10 ms and closing it is Phase 1 debt, not Phase 4 scope) |
| 2026-08-02 | Design approved at Level 4. Status set to `approved` — ready for implementation | L1–L4 all persisted, every V–Z flow maps to at least one contract, and no contract exists without a flow behind it. Requirement-spec drift check complete: four overrides, one alignment and three scope notes written to `docs/spec.md` `## Links`. [[image-marquee]] needs the `LayerEffect::Warp` amendment under constraint #5 — a documentation edit, made when the variant lands | — |

## Open Questions

1. ~~**The composed device cannot be warped by the IR as frozen.**~~ **Resolved 2026-08-02** — see the Decisions Log: paths are projected in layout, the screenshot rides `DrawOp::Mesh`, the IR does not move.
2. ~~**`bounds` is a `Rect`; a posed device is a quad.**~~ **Resolved 2026-08-02** — the AABB of the projected quad, with the fidelity gap recorded.

3. **§8.3's three-state background scope toggle** (*this frame* / *all frames* / *sheet*) is not built as a single control. All three outcomes are reachable — `/frames/*/space` renders as a two-choice enum (`manifest.gen.ts:290`) and Phase 3 ships apply-to-all — but the switch §8.3 describes does not exist. An inspector gap, not a renderer one; out of scope for a Rust-only phase. Recorded in `docs/spec.md` `## Links`.

Known gaps leaving Phase 4, each carried deliberately:

- **`bounds` publishes the AABB** of the projected body, so the four scale handles sit off a tilted device's true corners. Publishing the corner quad is a self-contained follow-on — see the Decisions Log.
- **The contact shadow is an artistic construction**, not physics: the device's outline compressed onto the ground by a constant that stands for the viewing angle. The alternative that is real 3D needs a light direction the schema does not carry.
- **§3.2's preview budget is missed, and was already missed.** Measured on §7's example at 0.25×: 24.41 ms for a posed frame against a 16.7 ms budget, of which ~1.3 ms is this phase. The standing debt is Phase 1's; the levers named there — the four full-group composites, `Images`' per-pixel premultiply — are untouched, and a fifth is now available: a warped group renders its own offscreen.
- **`DrawOp::Mesh` is still never emitted.** Its executor is shared with `LayerEffect::Warp`, so it is exercised rather than dead, but no code path produces one.

Watch item, not a question: `sin_cos`, `hypot` and `to_radians` already cross the wasm/native boundary in `background.rs`, `device.rs` and `ir.rs`, so constraint #3 already rests on those agreeing between targets. A per-cell mesh multiplies how much output depends on them. If the two ever disagree by a ULP, this is the phase where it becomes visible — and the in-crate `prng.rs` is the precedent for what the fix looks like.

<details>
<summary>Original wording of the two questions, kept per this log's own rule</summary>

1. **The composed device cannot be warped by the IR as frozen.** §5.3 step 1 composes bezel, screen, cutout, buttons and glare into one offscreen surface, then step 3 maps *that* through the homography. `DrawOp::Mesh { asset: AssetId, cells, opacity }` warps an **asset bitmap** — it has no way to name a group of ops. Phase 1's promise was that this phase changes `layout/` alone; that promise may not survive. Resolve at Level 2/3.
2. **`bounds` is a `Rect`; a posed device is a quad.** Phase 3's hit-testing, handles and snapping read `LaidOutSheet.bounds: BTreeMap<JsonPointer, Rect>`. What that entry means for a turned device — bounding box, or something wider — is a Phase 3 contract question, and constraint #5 makes it a sibling-doc edit either way. Resolve at Level 3/4.

</details>

## Design: Level 1 -- Capabilities

Approved 2026-08-02.

| # | Capability | Success criterion |
|---|---|---|
| 1 | **A device can stand in 3D.** `rotateY`/`rotateX`/`rotateZ` plus focal length project the device onto a quad, and the whole mockup warps as one object — bezel, screen, cutout, buttons, glare — not a flat sticker with a tilted screenshot inside it. Presets already expand to angles in the resolver. | `pose: "iso-left"` on §7's own example renders turned: the slab's edges converge toward a vanishing point, the screenshot goes with them, and no `UnsupportedFeature` diagnostic is raised. Byte-identical in browser and CLI. |
| 2 | **A turned device reads as a solid slab, not a decal.** Past the pose threshold, the `thickness` side face and its top/bottom edge are drawn, shaded consistently with the turn. | At `rotateY: 25°` the phone shows an edge whose depth tracks `thickness`; at `0°` nothing extra is emitted and the output is byte-identical to Phase 3's. |
| 3 | **A posed device sits on a surface.** The contact shadow projects the device's footprint onto the ground plane, darkened and blurred in proportion to `elevation`. | `shadow: "contact"` casts a shadow whose shape follows the pose rather than a copy of the silhouette, and whose spread responds to `elevation` — a field the renderer currently accepts and never reads. |
| 4 | **Everything the editor does to a flat device still works on a turned one.** Click-select, handles, the tilt gizmo, snapping and nudge all land on the device where it actually appears. | Tilt a device to `iso-left`, then click it on canvas: it selects. Drag it: it moves under the pointer. §3.2's frame budget is measured and reported, not assumed. |

**Explicitly not in Phase 4**, though §12's row names them: **mesh gradients** and the **panorama scope toggle**, both shipped in Phase 1 (see the Decisions Log). Also out: the §13.2 colour-emoji spike (Phase 1 debt, named in [[image-marquee]]), and every Phase 5–7 item.

A fifth candidate — *"the inspector's depth controls stop being dead"* — was **cut**: it is a consequence of capabilities 1–3, not separate work, and stating it separately would let it be marked done while one of them was not. Removing the dead controls is a success criterion of 1–3.

## Design: Level 2 -- Components

Approved 2026-08-02. Clean architecture (default mode — no `.lattice/config.yaml`). Phase 4 is entirely Rust and entirely inside `marquee-render`. **The schema does not move**: `PoseAngles`, `DeviceElement.thickness` and `ShadowSpec.elevation` all exist and are read here for the first time, so §12's "the schema must settle before Phase 3" holds.

### New code

```
crates/marquee-render/src/layout/
  project.rs        NEW  pose angles → projected corners, homography, subdivision
  device.rs         +extrusion faces, +routing the slab through project.rs
  shadow.rs         +ground-plane projection driven by `elevation`
```

Nothing new in `raster/`, `encode/`, `marquee-scene`, `marquee-wasm` or `marquee-cli`.

### Components

| # | Component | Where | Layer | Owns |
|---|---|---|---|---|
| 1 | **Projection** | `layout/project.rs` | Application | The 3D→2D math and nothing else. Pose angles + focal → four projected corners; the homography mapping the device's own rectangle onto that quad; polygonization of a `PathData` under it; cell subdivision for image content; the ground-plane projection the contact shadow needs. Takes numbers, returns numbers — no `DrawOp`, no assets, no `Pass`. |
| 2 | **Device depth** | `layout/device.rs` (extended) | Application | Which of the slab's faces are visible at a given pose, the side-face and top/bottom-edge quads at `thickness` depth, their shading, and routing every op the flat composition already emits through Projection. |
| 3 | **Contact shadow** | `layout/shadow.rs` (extended) | Application | The footprint on the ground plane and how `elevation` drives its offset, spread and blur. Hands the result to the existing `cast`, which already wraps a silhouette in offset/blur/opacity layers. |

Only one of the three is a new module. 2 and 3 extend files that exist — which is the point: Phase 1 froze the IR and the `layout`/`raster` split precisely so this phase would be local.

### Topology

```
      ResolvedScene ──▶ layout::sheet
                             │
                             ▼
                    ┌── layout/device.rs ──────────────────────┐
                    │  compose flat (Phase 1, unchanged)       │
                    │  bezel · screen · cutout · buttons ·glare│
                    │            │                             │
                    │            ▼                             │
                    │   ① layout/project.rs                    │
                    │     corners ← rotateY/X/Z + focal        │
                    │     homography H                         │
                    │     project(path) · cells(rect)          │
                    │            │                             │
                    │            ├─▶ extrusion faces (②)       │
                    │            └─▶ warped ops                │
                    └───────────────┬──────────────────────────┘
                                    │
                    ③ layout/shadow.rs  ── footprint on ground
                                    │
                                    ▼
                              DrawList (IR, frozen)
                                    │
                              raster::render   ← unchanged
```

Dependency direction is unchanged and still inward-only: `project.rs` imports value objects from `marquee-scene` and nothing from `raster/`; `device.rs` and `shadow.rs` depend on `project.rs`; `raster/` depends on the IR alone.

### Domain model (DDD)

No domain change, third phase running. `Scene` remains the sole aggregate.

| Concept | Classification |
|---|---|
| `PoseAngles`, `thickness`, `elevation` | **Already domain**, already in the schema. This phase reads them; it adds nothing. |
| The projection matrix | **Not domain.** A rendering concern, like the shadow-preset table in `layout/shadow.rs` and unlike the pose-preset table in `resolve.rs` — presets are document vocabulary, projection is how pixels get placed. |
| Extrusion faces | **Derived, not persisted.** A function of pose plus `thickness`, recomputed every layout. Nothing in the document names a face. |

### Challenged and cut

| Candidate | Verdict |
|---|---|
| `layout/extrude.rs` as its own module | **Cut, provisionally.** Extrusion is the device's own geometry and its inputs are the device's placement. `device.rs` is 595 lines and `text.rs` is already 908. Revisit if extrusion plus projection wiring pushes it past ~900. |
| A `Pose3d` value object in `marquee-scene` | **Cut.** `PoseAngles` already is that type. A second would exist only to hold a matrix, which is layout's business. |
| A `Perspective` component separate from Projection | **Cut.** Focal length is one divide inside the same math, with one caller. |

## Design: Level 3 -- Interactions

Approved 2026-08-02. Flows continue the sibling lettering — Phase 1 ran A–G, Phase 2 H–M, Phase 3 N–U. Phase 4 is V–Z.

### Flow V -- a posed device, end to end

```
device::emit(element, spec, slot, at)
  │
  ├─ pose := element.pose        presets already expanded by Resolver (Flow F)
  ├─ compose flat                Phase 1, unchanged and untouched:
  │     buttons · body · PushClip(screen) · screen fill · PopClip · cutout · glare
  │
  ├─ rotateY == 0 AND rotateX == 0 ?
  │     rotateZ == 0 too ─▶ emit flat ops verbatim      byte-identical to Phase 3
  │     rotateZ  ≠ 0     ─▶ Layer{ ops, Transform(rotate_about(z, centre)) }
  │                          in-plane rotation is affine — text.rs:624 already
  │                          does exactly this for caption rotation
  │
  └─ otherwise, projective:
       ├─ camera   := project::camera(angles, focal, body)
       ├─ corners  := the body's four corners, rotated and divided → Quad
       ├─ H        := homography mapping the body rect onto that quad
       ├─ extrusion faces (Flow W)          emitted FIRST — behind the front face
       ├─ each flat op ─▶ project::warp(op, H):
       │     FillPath{RoundedRect|Ellipse}  ─▶ polygonized, then mapped
       │     FillPath{Paint::Image}         ─▶ DrawOp::Mesh{ asset, cells, opacity }
       │     PushClip{path}                 ─▶ PushClip{ projected path }
       │     Paint::LinearGradient (glare)  ─▶ endpoints mapped; gradient stays linear
       └─ bounds[at] := AABB( projected quad ∪ extrusion faces )
```

Three properties, each a decision rather than a mechanism:

- **The flat composition is not rewritten.** Projection is a post-pass over ops Phase 1 already emits, so a pose of zero produces the same `Vec<DrawOp>` it does today — "no regression on flat devices" is an `assert_eq!` on the IR, not a golden-image diff.
- **`rotateZ` never goes through the homography.** It is affine, `LayerEffect::Transform` exists, and routing it projectively would polygonize rounded corners for a plain rotation and forfeit the identity shortcut.
- **Only the screenshot becomes a `Mesh`.** It is the one paint that cannot be expressed as a mapped path, and it is what Phase 1 built `DrawOp::Mesh` for.

### Flow V′ -- the projection itself, and why it cannot degenerate

```
device space:  origin at the body's centre, +x right, +y down, z toward the viewer
               units are the body's own pixels, before the placement fit

R      := Rz(rotateZ) ∘ Rx(rotateX) ∘ Ry(rotateY)          applied to the 4 corners
z_max  := max |z| over the rotated corners
d      := focal + z_max                                     ← the camera distance rule
project(p) := ( p.x · d / (d − p.z),  p.y · d / (d − p.z) )
```

**Invariant: `d − z ≥ focal > 0` for every corner, by construction.** The camera sits `focal` in front of the *nearest corner* rather than in front of the plane, so no point can reach or cross it. The schema's own declared ranges reach the degenerate case otherwise — at `rotateY: 45°`, `rotateX: 30°`, `focal: 500`, a corner of a 1320 × 2868 device lands behind a camera placed at the plane — and `check_ranges` only *warns* (constraint #13), so out-of-range angles reach layout anyway.

The alternative was a `w ≤ ε` guard per corner. This excludes the case structurally instead and writes the invariant down, rather than shipping a defensive branch no test can fire.

**Consequence for `focal`'s meaning.** It is a *clearance* in the device's own pixel space, not a lens focal length — which makes the schema's 500…4000 range read monotonically (smaller = stronger perspective) at every device size and every angle. `DeviceSpec` carries no physical dimensions, so a literal millimetre reading was never available.

**Subdivision.** Cell count is derived from the projected quad's size and the largest angle, capped at §5.3's 24 × 24 and floored at 4 × 4. Derived from the document, so deterministic; a flat-ish pose does not pay for 576 cells.

### Flow W -- extrusion (§5.3 step 4)

```
|rotateY| > 4° OR |rotateX| > 4°        the spec's threshold; below it, nothing
  ├─ back := front corners displaced by −thickness along the plane normal, projected
  ├─ for each of the four sides: the quad (front edge, back edge)
  │     visible ⟺ its projected winding faces the camera
  ├─ each visible face ─▶ FillPath{ Quad, Solid(shade(bezel_colour, side)) }
  └─ emitted BEFORE the front face, so the slab occludes its own far edge
```

Shading is a fixed darkening factor per side, not a lighting model — deterministic, and it needs no light direction in the schema.

### Flow X -- contact shadow (§5.3 step 5)

```
shadow spec has elevation > 0
  ├─ footprint := the body's bottom edge, projected onto the ground plane
  │                ground := y of the lowest projected corner
  ├─ silhouette := FillPath{ footprint quad, shadow colour }
  ├─ elevation drives, all from the one field:
  │     offset  further from the device      blur  softer      opacity  weaker
  └─ shadow::cast(spec, silhouette)     ← Phase 1's existing offset/blur/opacity stack
emitted before every other op the device draws
```

`ShadowPreset::Contact` has expanded with `elevation: 1.0` since Phase 1; this is the flow that finally reads it. A flat device with `elevation > 0` still casts the ordinary silhouette shadow — the footprint projection needs a pose to be anything else.

### Flow Y -- the editor sees a turned device

```
layout ─▶ bounds["/frames/N/device"] := AABB of the projected body
       ─▶ PreviewResponse.bounds                     Phase 2 wire, unchanged
canvas hit-test · handles · snapping · nudge         Phase 3, unchanged
tilt gizmo drag ─▶ writes …/pose ─▶ preview ─▶ new bounds     Phase 3 Flow O, unchanged
```

No new message, no new method, no TypeScript. The gizmo already writes `pose` as one object, so a tilt drag was already one command and stays one.

### Flow Z -- what stops being said

```
report_unsupported_pose()  ─▶ DELETED
  the UnsupportedFeature{"3D pose"} warning and its two tests go with it
```

Nothing replaces it. The three things §8.3 named that Phase 3 could not honour — `resize-edge`, source-inset and thickness ranges — are schema questions and stay where [[inspector]] left them.

### Contract additions this level implies

**None at this level.** No signature in [[image-marquee]], [[editor-shell]] or [[inspector]] changes. `bounds` keeps its type and gains a meaning for a case that could not previously arise — a documentation edit to [[inspector]] under constraint #5, not a renegotiation. **No domain events**, fourth phase running. (Level 4 revised this — see the `PathData::Polygon` decision in the log.)

### Named, not solved

1. **Preview cost.** The `DrawList` is scale-independent by design — `render(frame, scale, …)` applies scale in `raster/` — so layout cannot emit fewer cells for a 0.25× preview even though fewer would do. §3.2's budget is already overrun at 18.9 ms. The lever exists (pass the scale into layout) and is deliberately not pulled here; measurement comes first.
2. **`DrawOp::Mesh` carries no `ImageAdjust`.** Device screenshots use the default today, so nothing is lost — but a posed device could not honour brightness/saturation if the schema ever offered them on `device.source`.

## Design: Level 4 -- Contracts

Approved 2026-08-02. Rust only — no TypeScript moves this phase. Signatures and types, no bodies. Every item traces to a V–Z flow; see the coverage check at the end.

### `layout/ir.rs` -- one additive variant

```rust
pub enum LayerEffect {
    Blur { sigma: f32 },
    Opacity(f32),
    Offset(Point),
    Transform(Affine),
    /// §5.3's homography: render the group, then map its own rectangle onto
    /// this quad. Subdivision is `raster/`'s business, for the same reason
    /// curve flattening is — it is the stage that knows the render scale.
    Warp(Quad),
}

impl LayerEffect {
    fn reach(self, inner: Rect) -> Rect;           // existing — gains a Warp arm
    fn source_region(self, target: Rect) -> Rect;  // existing — gains a Warp arm
}
```

`PathData`, `DrawOp`, `MeshCell`, `Quad`, `Affine` and `frame_view` are unchanged. `LayerEffect` stays `Copy`.

### `layout/project.rs` -- new

```rust
/// A device plane turned in 3D and projected back to two dimensions.
///
/// Device space: origin at the body's centre, +x right, +y down, +z toward the
/// viewer, in the body's *natural* pixels — the catalog's, before the placement
/// fit — so one pose reads identically at every device class and every `scale`.
///
/// The camera sits `focal` in front of the nearest rotated corner, which is what
/// makes `d − z ≥ focal > 0` hold by construction (Flow V′).
pub(crate) struct Projection { /* opaque */ }

impl Projection {
    /// `None` when both out-of-plane angles are zero — the caller then emits
    /// Phase 1's ops unchanged, or wraps them in `Transform` for a pure
    /// `rotateZ` (Flow V).
    pub(crate) fn new(angles: PoseAngles, natural: (f32, f32), body: Rect) -> Option<Self>;

    /// The front face in sheet space, clockwise from top-left — what
    /// `LayerEffect::Warp` is handed.
    pub(crate) fn face(&self) -> Quad;

    /// The side faces at `thickness` depth that face the camera, far side
    /// first so painter's order holds (Flow W). Empty below the 4° threshold.
    pub(crate) fn side_faces(&self, thickness: f32) -> Vec<SideFace>;

    /// The body's footprint on the ground plane (Flow X).
    pub(crate) fn footprint(&self) -> Quad;

    /// What the editor hit-tests: the AABB of the front face and every visible
    /// side face (Flow Y).
    pub(crate) fn bounds(&self, thickness: f32) -> Rect;
}

/// One extruded edge. Carries no paint — shading is the device's business.
pub(crate) struct SideFace { pub quad: Quad, pub side: DeviceSide }
```

### `layout/device.rs` -- extended

```rust
/// Wraps the flat composition in the pose. `flat` is exactly what Phase 1
/// emits; this function never rebuilds it.
fn posed(flat: Vec<DrawOp>, projection: &Projection, thickness: f32,
         bezel: Rgba) -> Vec<DrawOp>;

/// The visible side faces as fills, shaded from the bezel colour.
fn extrusion(projection: &Projection, thickness: f32, bezel: Rgba) -> Vec<DrawOp>;

/// A fixed darkening per side. Not a lighting model — no light direction exists
/// in the schema, and inventing one would be a schema decision.
fn shade(base: Rgba, side: DeviceSide) -> Rgba;

// report_unsupported_pose  ─▶ DELETED (Flow Z)
```

### `layout/shadow.rs` -- extended

```rust
/// The contact shadow's silhouette: the body's footprint on the ground plane,
/// with `elevation` driving offset, blur and opacity.
///
/// `None` when the device is flat — a flat device casts the ordinary silhouette
/// shadow `cast` already produces, and `elevation` has nothing to project onto.
pub(crate) fn contact(spec: &ShadowSpec, projection: &Projection) -> Option<Vec<DrawOp>>;

pub(crate) fn concrete(shadow: Option<&Shadow>) -> Option<ShadowSpec>;          // unchanged
pub(crate) fn cast(spec: &ShadowSpec, silhouette: Vec<DrawOp>) -> Vec<DrawOp>;  // unchanged
pub(crate) fn colour(spec: &ShadowSpec) -> Rgba;                                // unchanged
```

### `raster/mod.rs` -- the Warp arm

```rust
impl Renderer<'_> {
    /// Generalized from the existing `DrawOp::Mesh` executor: cells over any
    /// source pixmap rather than only a decoded asset. `DrawOp::Mesh` supplies
    /// an asset; `LayerEffect::Warp` supplies the group's own offscreen.
    fn warp(&mut self, target: &mut Pixmap, source: PixmapRef<'_>, src: Rect,
            onto: Quad, opacity: f32, transform: Transform);

    /// Cells covering `src`, mapped onto `onto`. Count derives from the
    /// projected size **at the render scale**, capped at §5.3's 24×24 and
    /// floored at 4×4 — so a 0.25× preview pays a quarter of the cells.
    fn cells(src: Rect, onto: Quad, scale: f32) -> Vec<MeshCell>;
}
```

Determinism holds as constraint #3 states it: same document, same assets, same version, **same scale** → same bytes. Scale already changes output; it always has.

### Nothing changes in

`marquee-scene` (no schema movement), `marquee-wasm`, `marquee-server`, `marquee-cli`, and the whole `editor/` tree. Capability 4 is delivered by `Projection::bounds` feeding the map Phase 3 already reads.

### Coverage check -- every L3 flow maps to a contract

| Flow | Contract |
|---|---|
| V | `Projection::new` (the `None` arm is the flat/affine path), `posed`, `LayerEffect::Warp`, `LayerEffect::Transform` |
| V′ | `Projection::new`, `Projection::face`, `Renderer::cells` |
| W | `Projection::side_faces`, `SideFace`, `extrusion`, `shade` |
| X | `shadow::contact`, `Projection::footprint`, existing `shadow::cast` |
| Y | `Projection::bounds` → `LaidOutSheet.bounds` (Phase 1 contract, unchanged) |
| Z | deletion of `report_unsupported_pose` |

Deliberately absent: cell-count constants, the shading factors, the 4° threshold and the flattening tolerance — all tuning data, the same status as the shadow-preset table and the layout-preset proportions.

## Design Summary

Approved 2026-08-02 at Level 4. Ready for implementation.

### Components and layer assignments

| Component | Where | Layer |
|---|---|---|
| Projection | `crates/marquee-render/src/layout/project.rs` | Application (new module) |
| Device depth | `crates/marquee-render/src/layout/device.rs` | Application (extended) |
| Contact shadow | `crates/marquee-render/src/layout/shadow.rs` | Application (extended) |

Extended, not new: `layout/ir.rs` gains one `LayerEffect` variant; `raster/mod.rs` generalizes its existing per-cell executor and gains the `Warp` arm. **No schema change** — `marquee-scene` is untouched, and so are `marquee-wasm`, `marquee-server`, `marquee-cli` and the whole `editor/` tree.

### Key contracts and interfaces

- **IR**: `LayerEffect::Warp(Quad)` — additive, `Copy` preserved; `reach` and `source_region` gain an arm each
- **Projection**: `Projection::new(angles, natural, body) -> Option<Self>`, `face()`, `side_faces(thickness)`, `footprint()`, `bounds(thickness)`, plus `SideFace`
- **Device**: `posed(flat, projection, thickness, bezel)`, `extrusion(...)`, `shade(base, side)`; `report_unsupported_pose` deleted
- **Shadow**: `contact(spec, projection) -> Option<Vec<DrawOp>>`, feeding the existing `cast`
- **Raster**: `warp(target, source, src, onto, opacity, transform)` and `cells(src, onto, scale)`

### Architectural constraints (beyond the spec's own)

- The flat composition is never rebuilt — projection is a post-pass, so a pose of zero produces the same `Vec<DrawOp>` Phase 3 produces, and "no regression on flat devices" is an `assert_eq!` on the IR
- `rotateZ` is affine and rides `LayerEffect::Transform`; only `rotateY`/`rotateX` go through the homography
- Subdivision is `raster/`'s, because it is the stage that knows the render scale — the same rule that put curve flattening there
- The camera sits `focal` in front of the nearest rotated corner, so `d − z ≥ focal > 0` holds by construction and the projective divide cannot degenerate
- Extrusion shading is a fixed per-side darkening, not a lighting model — the schema carries no light direction, and inventing one would be a schema decision
- Every Rust change is additive; no approved Phase 1, 2 or 3 signature is edited

### Domain model decisions

No domain change, fourth phase running. `Scene` remains the sole aggregate, and this phase adds nothing to it — `PoseAngles`, `DeviceElement.thickness` and `ShadowSpec.elevation` have been in the schema since Phase 1 and are read here for the first time. The projection matrix is a rendering concern, like the shadow-preset table; extrusion faces are derived and never persisted. **No domain events.**

### Open questions resolved during design

- *Can a procedurally composed device be warped by the frozen IR?* → Not by `DrawOp::Mesh`, which warps an asset. `LayerEffect::Warp(Quad)` restores §5.3's literal reading with one `Copy` variant.
- *Should the projected shapes be paths or pixels?* → Pixels. The path route needed a polygon variant that would have broken `PathData`'s `Copy` and moved curve flattening into the IR, against the rationale written on the type.
- *What unit is `focal`?* → A clearance in device pixels. Millimetres were never derivable — `DeviceSpec` holds no physical dimensions.
- *What stops the projective divide degenerating inside the schema's own declared ranges?* → The camera's placement, by construction. Not a guard.
- *What does `bounds` mean for a turned device?* → The AABB of the projected body, with the corner-quad upgrade recorded as a known gap.

### Requirement spec drift check

Completed 2026-08-02 against `docs/spec.md`. Four design overrides, one alignment and three scope notes written to that document's `## Links` section: subdivision moved to `raster/` and made adaptive, `focal` redefined as a pixel clearance, the extrusion threshold extended to `rotateX`, `elevation` driving three properties rather than one; §5.3 steps 1–3 honoured literally; and notes on §12's stale Phase 4 row, §8.3's unbuilt three-state scope toggle, and capability 4's provenance.

## Constraints

Spec §2/§3 constraints apply in full — see [[image-marquee]] `## Constraints` for all 14. Recorded here as design starts; the ones this phase is defined by are set at Level 1.

## Key Files

| Path | Role |
|---|---|
| `docs/spec.md` | Canonical requirement doc — §5.2, §5.3, §5.4, §12 |
| `.lattice/context/image-marquee.md` | Phase 1 blueprint — schema, IR, layout/raster split |
| `.lattice/context/editor-shell.md` | Phase 2 blueprint — WASM boundary, worker protocol |
| `.lattice/context/inspector.md` | Phase 3 blueprint — the control inventory this phase brings to life |
| `.lattice/context/depth.md` | This context anchor doc |

Built — layer 1, the IR variant and its executor (2026-08-02):

| Path | Role | Layer |
|---|---|---|
| `crates/marquee-render/src/layout/ir.rs` | `LayerEffect::Warp(Quad)`, its `reach`/`source_region`/`translated` arms, `Affine::rebased`, and `EVERYWHERE` made a size `tiny-skia` accepts | Application |
| `crates/marquee-render/src/raster/warp.rs` | NEW — the rect→quad homography, the subdivision, and the cell walk both callers share | Infrastructure |
| `crates/marquee-render/src/raster/mod.rs` | The `Warp` arm of `layer`, and `DrawOp::Mesh` routed onto the shared walk | Infrastructure |

Built — layer 2, the projection (2026-08-02):

| Path | Role | Layer |
|---|---|---|
| `crates/marquee-render/src/layout/project.rs` | NEW — `Projection`, `SideFace`: the rotation, the camera placement that cannot degenerate, the front face, the visible side faces, the footprint and the bounds. Pure arithmetic, no `DrawOp` | Application |

Built — layer 3, the device and its shadow (2026-08-02):

| Path | Role | Layer |
|---|---|---|
| `crates/marquee-render/src/layout/device.rs` | `posed`/`rolled`/`extrusion`/`shade`/`cast_shadow`/`outline`, `Placement.natural`; `report_unsupported_pose` deleted | Application |
| `crates/marquee-render/src/layout/shadow.rs` | `contact` — `elevation` driving distance, softness and weight over the existing `cast` | Application |

Built — layer 4, end to end (2026-08-02):

| Path | Role |
|---|---|
| `crates/marquee-render/tests/golden.rs` + `tests/golden/primitives.png` | 160×200 now; a warped band of stripes is the new primitive under constraint #3 |
| `crates/marquee-render/tests/spec_example_layout.rs` | §7's example: frames 0 and 1 turn, frame 2 inherits `flat`, and the turned frame still carries the whole flat composition |
