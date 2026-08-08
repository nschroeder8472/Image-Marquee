# Image Marquee — Engineering Spec (Draft v0.2)

*A marquee is the lit sign outside a theater that convinces people to come in. That's the job of an App Store screenshot set.*

---

## 1. Purpose

A local-first App Store / Play Store marketing screenshot generator with no paywalls, no watermarks, and no export throttles.

**It is a direct-manipulation editor.** Drop in a screenshot, pick a layout, drag things around, pull sliders until it looks right, export. Every capability is reachable through ordinary UI controls. A user who never touches AI is not a second-class user and is not missing features.

**AI is an optional accelerator that produces a starting point.** The blank canvas is the expensive part; describing what you want is cheaper than building it from defaults.

```
                    ┌─── optional ────────────────────┐
                    │                                 │
raw screenshot ─────┤  "isometric tilted left,        │
                    │   caption 'My Awesome Feature'  │──▶ scene.json draft
                    │   in a red box, top left"       │           │
                    │                                 │           │
                    └─────────────────────────────────┘           ▼
                                                            ┌──────────┐
raw screenshot ──────────── template or blank ─────────────▶│  EDITOR  │──▶ export
                                                            └──────────┘
                                                          sliders, drag, nudge,
                                                          color pickers, undo
```

Both paths land in the same place: a scene the user then edits by hand. The AI writes a first draft of the document; it does not own the document. It can be undone in a single keystroke.

The hard requirement this creates is **§8.2, preset expansion** — the moment a user touches a slider on something the AI or a template set semantically, that value has to become concretely editable without surprising them.

### Non-goals

- Not a design studio. No freeform vector editing, no layers panel, no plugin ecosystem.
- No App Preview *video* generation (different problem, different toolchain).
- No account system, telemetry, cloud storage, or "pro tier." Ever.
- No local LLM inference. The model is external and speaks JSON.
- No `file://` support. The app is served, always. See §4.4.

---

## 2. Design principles

1. **One renderer crate, two compile targets.** The renderer is Rust, built for `wasm32-unknown-unknown` (browser) and native (CLI, CI). Not a shared interface across two implementations — literally the same code. Preview, export, and CI produce identical pixels by construction rather than by discipline.
2. **Render on the client.** The browser does the work. A homelab is frequently a Raspberry Pi or a decade-old laptop; the machine sitting in front of the user is almost always the more capable one. The server hosts files and gets out of the way.
3. **JSON is the source of truth.** The GUI is a structured editor over that document. Anything the GUI can do, the JSON can express, and vice versa — which is what lets an LLM, a template, or a hand-written file all be first-class inputs without a parallel API.
4. **Every property is directly editable.** No property may be reachable only through a preset, a template, or the AI. If the schema has a field, the inspector has a control for it.
5. **Semantic values for authoring, concrete values for editing.** The schema accepts named positions, presets, and palette tokens. The instant a human grabs a control, that value expands to its numeric form (§8.2).
6. **The AI is undoable.** Applying an AI draft is one entry on the same undo stack as dragging a slider. No privileged access, no separate document, no state the editor can't see.
7. **Deterministic.** Same JSON + same assets + same version = byte-identical PNG, on every platform. Seeded RNG for all procedural noise. No system font enumeration, ever (§6.2). No GPU rasterization (§3.2). This is what makes golden-image regression tests and meaningful diffs possible.
8. **Ship the gated features first.** Panorama backgrounds, perspective device mockups, bulk multi-device export, localization, and custom fonts are what competitors put behind the export button. They are v1 scope, not stretch goals.

---

## 3. Stack

| Layer | Choice | Notes |
|---|---|---|
| Renderer | **Rust** → wasm32 + native | One crate, two targets |
| Rasterizer | **`tiny-skia`** | CPU. The renderer behind resvg |
| Text shaping | **`cosmic-text`** (`rustybuzz` + `swash`) | Bidi, CJK, Arabic contextual forms |
| Font database | **`fontdb`** | System fonts explicitly disabled on both targets |
| Schema | **`serde` + `schemars`** | One Rust definition generates JSON Schema and TS types |
| Editor | **Svelte 5** + Vite + TypeScript | Fine-grained reactivity; no memoization discipline needed for drag-heavy UI |
| Server | **Rust + `axum`** | Static host, file bridge, watcher, MCP |
| CLI | **`clap`** | Same binary as the server |
| MCP | `rmcp` (or a thin hand-rolled JSON-RPC layer) | stdio + streamable HTTP |
| Image I/O | **`image`** crate | PNG encode, alpha flatten, sRGB conversion |
| Tests | `cargo test` + `pixelmatch`-style golden comparison | Determinism needs enforcement, not just intent |
| Container | `FROM scratch` / `distroless` | **~20 MB, ~20 MB RSS idle** |

### 3.1 Why Rust/WASM over TypeScript

The earlier draft assumed a TypeScript renderer against the Canvas 2D API, running in the browser and in Node via `skia-canvas`. That worked, but it carried a permanent liability: browser Canvas2D and Node Skia shape text slightly differently, so preview and export could drift by a pixel or two, and the fix was to route all exports through the server — which contradicts §2.2.

One Rust crate compiled to both targets removes the problem rather than managing it. Secondary wins: the Node runtime disappears, the container drops from ~250 MB to ~20 MB, and idle memory on a Pi becomes negligible.

### 3.2 Why CPU and not `wgpu`

GPU rendering is tempting — perspective transforms come free and the homography subdivision in §5.3 would disappear. It's rejected because **GPU antialiasing differs across drivers and vendors.** An RTX 5090 and a Pi's VideoCore will not produce identical pixels, which breaks principle #7 and takes golden-image testing with it.

`tiny-skia` at 0.25× preview (~1650×717) holds 60 fps comfortably. Revisit only if App Preview video ever happens, where the calculus is different.

### 3.3 Concurrency

**Worker pool, N independent WASM instances.** Each worker owns its own module and memory, renders whole frames, and transfers finished pixel buffers back as transferable `ArrayBuffer`s — zero-copy, no `SharedArrayBuffer`, **stable Rust toolchain.**

This matches the workload. Bulk export is 10 frames × 2 devices × N locales — hundreds of fully independent renders. The parallelism is naturally frame-level, not pixel-level.

The alternative, `wasm-bindgen-rayon`, gives fine-grained parallelism *inside* a single render and shares one memory space so fonts load once. It's rejected for v1 because Rust's WebAssembly thread support is still nightly-only, requiring `-Z build-std` to rebuild the standard library with atomics and a pinned nightly to avoid breakage. That's a poor trade for reproducible CI and outside contributors, in exchange for parallelism at the wrong granularity.

Cost accepted: each worker carries its own copy of loaded fonts. Eight workers with a full CJK set is a few hundred MB — fine on the client machines §2.2 already assumes.

**Set COOP/COEP headers from day one anyway.** They're free once the server is mandatory, they cost nothing unused, and they keep the rayon door open as a dependency change rather than a re-architecture.

The preview path runs in its own dedicated worker regardless, so slider drags never touch the main thread.

---

## 4. Deployment

### 4.1 The CLI is the entrypoint

All deployment modes are the same binary. The container doesn't wrap a server; it wraps a CLI whose default subcommand is `serve`.

```dockerfile
ENTRYPOINT ["marquee"]
CMD ["serve"]
```

```bash
docker run -p 8787:8787 -v ./projects:/data ghcr.io/<you>/image-marquee
docker run --rm -v $PWD:/data ghcr.io/<you>/image-marquee render scene.json --devices all
docker run -i --rm -v $PWD:/data ghcr.io/<you>/image-marquee mcp
```

CLI and server are both thin callers of the renderer crate. Neither owns logic the other lacks.

**Verbs.** Deliberately few; each takes a whole `scene.json` and does something whole to it:

| Verb | Notes |
|---|---|
| `serve [dir]` | Default `CMD`. Editor + REST + `/mcp` + `/ws` |
| `render <scene>` | `--out --devices --locales --frames --preview` |
| `validate <scene>` | Schema, store compliance, font coverage. Non-zero exit for CI gating |
| `mcp` | stdio transport, for Claude Desktop / Claude Code subprocess launch |
| `init [dir]` | Scaffold a project |
| `fonts` | `list`, `add <noto-subset>`, `coverage <scene>` |
| `devices` | List ids, dimensions, current store requirements |

**Explicit non-goal:** no granular mutation verbs. `marquee set-caption --frame 2 --text "..."` is the beginning of a second, worse UI. Editing happens in the editor or in the JSON.

Three things justify the CLI, each impossible through the server alone:

1. **CI regeneration.** Screenshots go stale on every UI change. `validate` should fail your release pipeline, not App Store Connect three days later. This is also the capability competitors gate behind their most expensive tier.
2. **stdio MCP.** Claude Desktop launches MCP servers as subprocesses over stdin/stdout. That transport cannot be expressed as an HTTP endpoint.
3. **Phase 1 predates the editor.** The renderer ships as a crate with no UI; whatever invokes it for testing *is* the CLI. It falls out of the work rather than adding to it.

### 4.2 Docker (recommended)

Static Rust binary + embedded editor bundle + bundled fonts. `serve` exposes:

| Path | Purpose |
|---|---|
| `/` | Editor SPA (+ COOP/COEP headers) |
| `/api/*` | Project and asset file bridge |
| `/mcp` | MCP endpoint (streamable HTTP) |
| `/ws` | Hot-reload channel for external file edits |

The server does **no rendering**. It reads and writes files and serves the bundle. `/data` holds projects, screenshots, fonts, and exports — greppable, git-committable, rsync-able. Homelab-native.

### 4.3 Single binary

`marquee serve ./my-app-screens` for people who don't want a container. Same binary, same verbs, no isolation. Ships for Linux x86-64/aarch64, macOS, Windows.

### 4.4 No `file://`

Formally unsupported, and the docs should say so in one line without apology. Serving is a hard requirement — from the container, the standalone binary, or any static host. Everything the file-protocol fallback would have needed (canvas taint workarounds, blob-only asset loading, a degraded second code path) is deleted scope.

---

## 5. Rendering core

### 5.1 The Sheet model

The central abstraction, and the reason panorama backgrounds are trivial here and a paid add-on elsewhere.

```
┌─────────────────────────────────────────────────────────┐
│                        SHEET                            │
│   width = frameWidth × frameCount,  height = frameHeight│
│                                                         │
│  ┌─────────┬─────────┬─────────┬─────────┬─────────┐   │
│  │ frame 0 │ frame 1 │ frame 2 │ frame 3 │ frame 4 │   │
│  └─────────┴─────────┴─────────┴─────────┴─────────┘   │
└─────────────────────────────────────────────────────────┘
```

Every element declares a coordinate space:

- `space: "frame"` — relative to its own frame (captions, devices). The default.
- `space: "sheet"` — across the full sheet (background gradients, a photo panorama, a blurred blob, a headline broken across panels).

Export = render the sheet, slice on frame boundaries. Continuity across frames is a property of the geometry, not a feature that needs implementing.

Frames may be marked `standalone: true` to opt out (e.g. frame 1 is a self-contained hero, frames 2–5 share a panorama).

For worker-pool export, sheet-space elements are rendered per-worker with the sheet transform offset applied, so each worker still produces one whole frame independently.

### 5.2 Device mockups — procedural, not asset-based

Modern phones are a rounded-rect slab. Rendering them procedurally rather than compositing licensed bezel PNGs buys arbitrary rotation angles, resolution independence, recolorable frames, no asset licensing question, and no 400 MB frame library.

```json
{
  "id": "iphone-6.9",
  "label": "iPhone 6.9\"",
  "screen":  { "w": 1320, "h": 2868 },
  "bezel":   { "top": 62, "sides": 62, "bottom": 62, "outerRadius": 190, "innerRadius": 132 },
  "thickness": 46,
  "cutout":  { "type": "dynamic-island", "w": 260, "h": 74, "top": 36 },
  "buttons": [ { "side": "left", "top": 640, "h": 200 } ],
  "storeSizes": [ [1320, 2868] ]
}
```

Optional `bezelImage` + explicit screen quad stays supported for anyone wanting photoreal hardware.

### 5.3 Perspective

`tiny-skia` transforms are affine, so the projective mapping is still done by hand — the subdivision approach survives the stack change intact:

1. Compose the device (screen + frame + cutout + buttons + edge highlight) into an offscreen `Pixmap`.
2. Treat it as a plane in 3D. Apply `rotateY` / `rotateX` / `rotateZ` and a perspective divide with configurable focal length, yielding four projected corners.
3. Map the pixmap into that quad via a **homography**, executed as a 24×24 triangle mesh with a per-cell affine transform and clip. At that density projective error is sub-pixel.
4. When `|rotateY| > ~4°`, extrude a `thickness`-deep side face plus a top/bottom edge so the slab reads as solid rather than a decal.
5. Contact shadow: project the quad onto the ground plane, fill dark, blur proportional to `elevation`.

Presets so nobody touches Euler angles by hand: `flat`, `tilt-left`, `tilt-right`, `iso-left`, `iso-right`, `hero-crop`, `lean-back`, `duo-stagger`.

### 5.4 Backgrounds

- `solid`, `linear-gradient`, `radial-gradient`, `conic-gradient`
- `mesh` — N colored radial blobs, heavily blurred, seeded (the "aurora" look)
- `image` — `fit: cover|contain|panorama`, pan/zoom, sheet-space positioning
- `pattern` — dots, grid, diagonal lines, procedural
- Stackable overlays: `noise` (seeded grain), `vignette`, `scrim`, `blur`

### 5.5 Store compliance (enforced, not advisory)

- Exact pixel dimensions for the target device class; reject on mismatch
- **Alpha channel flattened** — App Store Connect rejects PNGs with transparency
- sRGB output; convert if a source screenshot carries a Display P3 profile
- 8-bit RGB, no interlacing
- Warn above 10 frames per device class
- `marquee validate` surfaces all of the above plus font coverage (§6.4) as a preflight report with a non-zero exit code

---

## 6. Fonts and text

The most under-appreciated consequence of the WASM decision, and worth its own section because getting it wrong ships tofu boxes to the App Store.

### 6.1 The problem

A font file covers a limited set of Unicode codepoints, listed in its `cmap` table. Inter covers Latin, Greek, and Cyrillic — roughly 2,500 glyphs, and exactly zero Japanese. Ask it for 写真 and you get `.notdef` twice: □□.

Browsers hide this. Chrome asks CoreText or DirectWrite or fontconfig "who has U+5199?", gets Hiragino or Noto Sans CJK back, and renders it. That chain is invisible, automatic, and **entirely absent in WASM.** There is no OS to ask. `cosmic-text` renders using exactly the font bytes it was handed.

### 6.2 System fonts are disabled on both targets

`fontdb::load_system_fonts()` works natively. Using it would mean the CLI finds CJK on a dev machine while the WASM build doesn't — same scene, different pixels, destroying the determinism the whole stack was chosen to guarantee.

**So it's disabled natively too.** Both targets see only bundled fonts and `/data/fonts`. This is the point, but it means the fallback chain is now owned rather than inherited.

### 6.3 Design

Bundle a small Latin set (sans, serif, mono) plus **Noto Color Emoji**. Everything else lives in `/data/fonts`, with `marquee fonts add <subset>` fetching Noto subsets on demand.

At load, read each font's `cmap` into a coverage bitset and cache it. At render, walk each caption grapheme by grapheme; if the declared family lacks a codepoint, walk an **explicitly ordered** `fallbacks` list. Ordered, not first-match — `fontdb` iteration order isn't guaranteed stable, and non-determinism creeping back in through the fallback chain would be a miserable bug to trace.

**Emoji deserves early attention.** App Store captions use it constantly ("Private by design 🔒"). Emoji is color — COLR/CPAL or embedded bitmaps, not outlines. `cosmic-text` handles COLRv0 and some bitmap formats, but Noto Color Emoji must be shipped and *verified rendering in color* rather than silently degrading to a monochrome outline. Easy to discover late.

**Localization is the volume problem.** §11 exports every locale in one run, and Noto Sans CJK is ~16 MB per weight. Bundling everything by default isn't viable, which is why fonts are a managed directory rather than an assumption.

Shaping itself is fine — `rustybuzz` handles Arabic contextual forms, Devanagari reordering, and bidi correctly. Coverage is the problem, not layout.

### 6.4 Coverage as a first-class check

```
✗ frame 3 · ja-JP · "写真から日記を書く"
  9 codepoints have no glyph in any loaded font
  → marquee fonts add noto-sans-jp
```

This is the feature, not the consolation prize. Silent tofu in a shipped screenshot is exactly what this architecture should make impossible, and a failing build beats a listing full of boxes. The editor shows the same result as a badge on the frame thumbnail.

Worth noting this is an *advantage* over the browser-based competitors, not merely a cost they avoid. Their exports depend on whatever fonts the user's machine happens to have, so the same design renders differently on a Mac and a PC. Explicit fonts mean identical output everywhere — and it means a custom brand font lives in the project directory instead of being installed on every machine that touches it.

### 6.5 Text features

- Caption blocks with `autoFit` (binary-search size to fit a box within `maxLines`)
- Fills: solid, gradient, or clipped image
- Stroke, drop shadow, letter-spacing, line-height, `balance` (even ragged edges)

---

## 7. The JSON contract

Versioned, generated from the Rust types via `schemars`, published at `/api/schema` and as an MCP resource. Everything except `frames[].device.source` is defaultable — a minimal valid scene is a dozen lines.

```json
{
  "version": 1,
  "meta": { "name": "EasyTranscribe launch", "locale": "en-US" },

  "output": {
    "devices": ["iphone-6.9", "ipad-13"],
    "format": "png",
    "naming": "fastlane"
  },

  "theme": {
    "palette": { "bg": "#0B1020", "accent": "#5B8CFF", "text": "#FFFFFF", "muted": "#9AA6C4" },
    "fonts": {
      "heading": { "family": "Inter", "weight": 700 },
      "body":    { "family": "Inter", "weight": 500 }
    },
    "fallbacks": ["Noto Sans", "Noto Color Emoji"]
  },

  "sheet": {
    "continuous": true,
    "background": {
      "type": "mesh",
      "seed": 4711,
      "base": "@bg",
      "blobs": [
        { "color": "@accent", "at": "10% 20%", "r": "55%" },
        { "color": "#8B5CF6", "at": "70% 80%", "r": "60%" }
      ],
      "overlays": [ { "type": "noise", "opacity": 0.05 } ]
    }
  },

  "defaults": {
    "layout": "caption-top",
    "caption": { "font": "@heading", "size": "auto", "maxLines": 2, "color": "@text" },
    "device": { "pose": "flat", "scale": 0.82, "shadow": "soft" }
  },

  "frames": [
    {
      "caption": { "text": "Every word, captured on device" },
      "subcaption": { "text": "Nothing leaves your iPhone", "color": "@muted" },
      "device": { "source": "shots/en-US/01-record.png", "pose": "iso-left" }
    },
    {
      "layout": "caption-bottom",
      "caption": { "text": "Speaker labels, automatically" },
      "device": { "source": "shots/en-US/02-diarize.png", "pose": "tilt-right" }
    },
    {
      "layout": "hero-crop",
      "caption": { "text": "Summaries you can trust" },
      "device": { "source": "shots/en-US/03-summary.png", "scale": 1.15, "anchor": "top" }
    }
  ]
}
```

**LLM-ergonomics:**

- `@token` references resolve against `theme.palette` / `theme.fonts`. Change one hex, re-theme the set.
- Positions accept CSS-ish strings (`"10% 20%"`, `"center"`, `"top-left"`) as well as `{x, y}` in px.
- `defaults` cascade into every frame; a frame overrides only what differs.
- `"size": "auto"` wherever plausible.
- Unknown keys are a **warning, not a fatal error** — the draft still renders. Models hallucinate plausible-sounding properties; degrade rather than refuse. (`serde(deny_unknown_fields)` off, with a collector for reporting.)

### 7.1 Patch protocol

Iteration uses **RFC 7386 JSON Merge Patch**:

```json
{ "frames": [null, null, { "caption": { "text": "Summaries you trust" } }],
  "theme": { "palette": { "bg": "#05070F" } } }
```

Array-index patching via `null` placeholders is awkward, so the MCP layer also accepts `{"frame": 2, "patch": {...}}` and translates. Full-document replacement is always allowed.

---

## 8. The editor

The primary surface. Everything below works with no network access, no API key, and no AI. Svelte 5 + TypeScript; scene state lives in TS, rendering crosses into WASM.

### 8.1 Layout

- **Left rail** — frame filmstrip. Reorder, drag-drop screenshots onto slots, duplicate, delete.
- **Center** — live canvas. Toggles between *sliced* view (frames with gutters, as the store shows them) and *sheet* view (continuous canvas, for aligning panorama art). Safe-area and thirds guides toggle on.
- **Right rail** — contextual inspector. Where the sliders live.
- **Bottom drawer** — collapsible raw JSON editor, schema-backed autocomplete, live validation, bidirectionally synced. Optional; most users never open it.

### 8.2 Preset expansion

The central interaction problem. An AI draft or template sets `pose: "iso-left"`. The user drags the tilt slider. What happens?

**Rule:** semantic values resolve to concrete values on first human touch, silently and losslessly.

```
pose: "iso-left"     ──user drags tilt──▶   pose: { rotateY: -22, rotateX: 6, rotateZ: 0, focal: 2000 }
```

The inspector shows `iso-left` in the preset dropdown with a "modified" dot and a revert arrow. The dropdown stays usable to snap back to a known-good pose.

Same rule for `"size": "auto"` (expands to computed px on manual resize), `@palette` tokens (expand to hex with a relink affordance), and named positions (`"top-left"` → `{x, y}` on drag). Without this, hand-editing an AI draft feels like fighting the tool — the failure mode of every template-driven generator.

### 8.3 Control inventory

**Device**

| Control | Type | Range |
|---|---|---|
| Source screenshot | File picker / drop | — |
| Source inset | Sliders, 4-side | 0–200 px *(trim status bars)* |
| Pose preset | Dropdown | flat, tilt-left/right, iso-left/right, lean-back, hero-crop, duo-stagger |
| Tilt (Y) | Slider + numeric | −45° … 45° |
| Pitch (X) | Slider + numeric | −30° … 30° |
| Roll (Z) | Slider + numeric | −180° … 180° |
| Perspective | Slider | 500 … 4000 mm focal *(low = dramatic, high = near-orthographic)* |
| Scale | Slider + numeric | 0.2 … 2.0 |
| Position | Canvas drag, arrow nudge, numeric X/Y | frame or sheet space |
| Thickness | Slider | 0 … 80 px |
| Bezel color / width | Color picker, slider | — |
| Corner radius | Slider | — |
| Screen glare | Opacity + angle | — |
| Shadow | Preset → offset X/Y, blur, spread, opacity, color | — |

**Text block** — text area, family, weight, size (auto toggle + slider), line height, letter spacing, alignment, max lines, color or gradient, stroke, drop shadow, rotation, opacity.

**Box** *(the container behind a text block — this is how you get "text in a red box")* — fill color, fill opacity, corner radius, padding (4-side, linked/unlinked), border width/color, shadow, `fit: hug | fixed | full-width`.

**Position** — named region dropdown (`top-left` … `bottom-right`) expanding to free X/Y on drag, plus margin sliders.

**Background** — type dropdown, then type-specific controls: solid (color); gradient (draggable stops, angle dial, linear/radial/conic); mesh (per-blob color/position/radius, add & remove, seed, reroll); image (file, fit, pan, zoom, blur, brightness, saturation); pattern (spacing, thickness, color, angle). Stackable overlays each with sliders: noise (opacity, grain scale), vignette (intensity, radius, softness), scrim (direction, strength), blur.

**Scope toggle** on every background: *this frame* / *all frames* / *sheet*. This is the panorama control — a two-state switch rather than a mode you plan for up front.

**Global** — device class, frame count, palette editor, font set + fallback order, guide toggles, snap, grid size.

### 8.4 Direct manipulation

- Click to select, drag to move, corner handles to scale, edge handles to resize boxes, rotate handle above the selection.
- A **tilt gizmo** on selected devices: drag to set rotateY/rotateX together, shift-drag to constrain, double-click to reset.
- Snapping to frame center, thirds, safe area, and peer elements across adjacent frames, with alignment guides. `alt` bypasses.
- Arrow keys nudge 1 px, `shift`+arrow 10 px.
- Multi-select via rubber-band drag or `shift`-click; align and distribute. *(Deliberately not called "marquee selection" — that term is the product name now, and the collision would confuse docs and code.)*
- **Copy style / paste style** and **apply to all frames** for backgrounds and text styling — the two operations that make an 8-frame set tractable by hand.

### 8.5 Editing infrastructure

- Command-pattern undo/redo over the scene document. Slider drags coalesce into one command on release.
- Per-property **lock** toggles. Locked properties survive template swaps, "apply to all," and AI regeneration.
- Autosave to `scene.json` on a debounce; the raw file is watched for external edits.

### 8.6 The WASM boundary

Scene state stays in TypeScript — undo/redo, inspector bindings, and the JSON drawer all live there naturally. The renderer is a pure function:

```
render(scene_json: &str, scale: f32, frame: Option<usize>) -> Pixmap
```

**Asset bitmaps upload once and cache by content hash.** Parsing a few KB of scene JSON per frame is microseconds; re-shipping a 6 MB screenshot across the boundary on every slider tick is not. Fonts cache the same way.

Preview renders at 0.25× in a dedicated worker with dirty-region tracking; slider drags must hold 60 fps. Export renders at 1× across the worker pool.

---

## 9. AI assist (optional)

Scope: **produce or modify a scene draft.** No runtime role, no rendering role, no presence in the UI beyond one panel.

### 9.1 In-app

A collapsible "Draft with AI" panel. The user selects a frame (or all), types a description, and gets a proposed diff as a **before/after preview with Apply / Discard**. Apply pushes one entry onto the undo stack.

```
"for this screenshot, isometric tilted left, caption
 'My Awesome Feature' in a red box in the top left"
```

→

```json
{ "frames": [ {
    "device":  { "pose": "iso-left" },
    "caption": {
      "text": "My Awesome Feature",
      "position": "top-left",
      "box": { "fill": "#E03131", "radius": 16, "padding": [20, 28] }
    } } ] }
```

…which the user then tunes: tilt to −24°, a deeper red, nudge 12 px right.

Locked properties are excluded from the patch. Hand-tune frame 2, then ask for a darker palette across the set, and frame 2's locked values survive.

**Bring your own key**, stored in `/data/config.json`. No key, no panel — and nothing lost elsewhere. The app must never require a network call to render or export.

### 9.2 MCP server

For driving from Claude Code / Claude Desktop rather than the panel.

| Tool | Purpose |
|---|---|
| `get_schema` | JSON Schema + compact enum cheat-sheet |
| `list_devices` | Ids, dimensions, current store requirements |
| `list_templates` | Named starting points |
| `list_fonts` | Families, weights, and coverage |
| `analyze_screenshot` | Dimensions, dominant colors, light/dark, detected UI accent — lets the model theme to match the app instead of guessing |
| `draft_scene` | Description + screenshot paths → validated scene |
| `patch_scene` | Merge-patch an existing scene, honoring locks |
| `render` | Scene → PNGs; `preview: true` returns downsampled base64 |
| `validate` | Schema, compliance, and font coverage; errors with JSON Pointer paths |
| `export` | Full-resolution across devices/locales |

`render(preview: true)` matters less than when AI was the main loop, but it's cheap and keeps the model from proposing something visually broken before the human sees it.

### 9.3 Claude Skill

```
image-marquee/
  SKILL.md                      # when to use, workflow, 3 worked examples
  references/
    schema.json
    layouts.md                  # every layout/pose with a rendered thumbnail
    design-heuristics.md
    compliance.md
  scripts/
    render.sh                   # CLI shim when MCP isn't available
```

`design-heuristics.md` should be opinionated — it's the difference between a useful draft and a generic one:

- Frames 1–3 carry the entire pitch; most users never scroll further.
- Captions: 3–6 words. If it needs a comma, it needs cutting.
- Frame 1 states the value, not the feature. "Every word, captured on device" beats "Recording screen."
- Contrast ≥ 4.5:1 between caption and whatever is behind it; add a scrim rather than dimming the art.
- Keep captions out of the top ~8% and bottom ~6% — cropping varies by store surface.
- One accent color, sampled from the app's own UI. Two at most.
- Don't tilt frame 1. Perspective on the hero reads as decoration; flat reads as confidence.
- Alternate caption-top / caption-bottom; never more than two consecutive identical layouts.

---

## 10. Project layout on disk

```
my-app-screens/
  scene.json
  theme.json                    # optional, shared across scenes
  shots/
    en-US/  01-record.png  02-diarize.png
    de-DE/  ...
  strings/
    en-US.json  de-DE.json  ja-JP.json
  assets/  logo.svg  texture.jpg
  fonts/   Inter-Bold.ttf  NotoSansJP-Bold.ttf
  out/
    en-US/iphone-6.9/  1_record.png  2_diarize.png
    en-US/ipad-13/     ...
```

`out/` mirrors fastlane's `deliver` structure when `output.naming: "fastlane"`, so `fastlane deliver` picks it up with zero glue. Fonts live *in the project* — clone the repo and every machine renders identically, with no font installation anywhere.

---

## 11. Localization

`scene.json` holds layout; strings live in `strings/{locale}.json` keyed by `frames[n].caption.key`. Screenshots resolve per-locale from `shots/{locale}/`. One export run produces every locale × device combination, warning when a translated caption blows past `maxLines` at minimum acceptable size — the failure mode that makes localized sets look broken — and failing on missing glyph coverage (§6.4).

---

## 12. Delivery phases

| Phase | Scope | Output |
|---|---|---|
| **1. Core** | Rust renderer crate (backgrounds, text, flat devices), sheet slicing, `serde`/`schemars` schema, CLI (`render`, `validate`, `init`, `devices`). **Spike: emoji rendering (§13.2)** | `marquee render scene.json` produces compliant PNGs; CI can gate on `validate`. Color emoji confirmed rendering, or a known workaround |
| **2. WASM + shell** | wasm-bindgen boundary, asset caching, Svelte shell, drag-drop, live preview, filmstrip, axum `serve` | A working tool for someone willing to accept defaults |
| **3. Inspector** | **Gate: decide hand-written vs. schema-generated controls (§13.1).** Then full control inventory (§8.3), direct manipulation, snapping, undo/redo, preset expansion | **The actual product.** Everything hand-editable |
| **4. Depth** | 3D pose + homography, thickness extrusion, contact shadows, mesh gradients, panorama scope toggle | Parity with the paid tools |
| **5. Scale** | Font management + coverage checks, localization, worker-pool bulk export, fastlane layout, preflight report | Ready for a real multi-locale launch |
| **6. AI assist** | Draft panel with BYOK, diff-preview/apply, locks, MCP server (`rmcp` vs. hand-rolled, §13.4), Claude Skill | Faster starts, nothing load-bearing |
| **7. Polish** | Template gallery, palette extraction, glass/reflection overlays, contact-sheet HTML | Pleasant |

**Phase 3 is the bulk of the work and the reason to build this at all** — and it's unglamorous inspector plumbing, so it's worth being honest that it dwarfs everything else. Phase 4 is the interesting engineering. Phase 6 is mostly wiring once the schema is stable.

The schema must settle before phase 3 starts: the inspector mirrors it, and reshaping it afterward means rewriting every control.

Every open question in §13 that has a timing constraint is named in the phase row that owns it. If you add an open question later, put it in a phase row too — an unattached note doesn't get done.

---

## 13. Open questions

1. **Inspector generation.** Hand-write ~120 controls, or generate them from the `schemars` output with per-field UI hints? Generation is more up-front work but keeps "if the schema has a field, the inspector has a control" from rotting. Decide before phase 3.
2. **Emoji rendering in `cosmic-text`.** COLRv0 and bitmap support needs verifying against Noto Color Emoji specifically, early. Spike this in phase 1 — it's cheap to test and expensive to discover in phase 5.
3. **Font subset distribution.** Shipping Noto CJK is ~16 MB/weight. Fetch on demand from a pinned release, vendor a subset, or require the user to supply it? Fetching implies a network dependency the project otherwise doesn't have.
4. **`rmcp` maturity** vs. hand-rolling JSON-RPC over stdio and HTTP. The Rust MCP ecosystem is younger than the TS one; a thin hand-rolled layer may be less total work than tracking a moving crate.
5. **Template licensing.** Bundled templates should be CC0 so people can ship commercial apps from them without thinking about it.
6. **App Preview video** — genuinely useful, genuinely a different program. Sibling tool, not a feature. (This is also the only scenario that would reopen the `wgpu` question.)
7. **Device class requirements** — Apple has been consolidating toward requiring only the largest iPhone and iPad sizes with automatic downscaling. Confirm current rules before hardcoding, and treat `devices` as the single place that knowledge lives.

---

## Links

- Design blueprint: `.lattice/context/image-marquee.md` — L1–L4 approved 2026-07-29. Scope: Phase 1 (Core) at contract depth plus the complete §7 schema; Phases 2–7 bounded at component level only.
- Design override: `render(scene_json: &str, scale: f32, frame: Option<usize>) -> Pixmap` (§8.6) — changed from a single renderer entrypoint to a four-stage pipeline (`Resolver::resolve` → `layout::sheet` → `DrawList::frame_view` → `raster::render`). Reason: the layout/raster split makes geometry unit-testable without pixels and confines `tiny-skia` to one module. The §8.6 single-call shape survives as a convenience façade in the WASM driver, not as the crate's only entrypoint.
- Design override: asset boundary (§8.6 "asset bitmaps upload once and cache by content hash") — changed from uploading decoded bitmaps to uploading **encoded file bytes**, with decode and P3→sRGB conversion inside the renderer crate. Reason: a host-side decode means the browser's decoder and `image`'s decoder can disagree, breaking §2.7 byte-identical output. Content-hash caching and upload-once are unchanged.
- Design override: unknown-key collection (§7 "`serde(deny_unknown_fields)` off, with a collector for reporting") — changed from serde-level collectors to walking the generated JSON Schema over `serde_json::Value` before typed deserialization. Reason: gives path-accurate diagnostics and reuses the schema already published at `/api/schema`, instead of requiring `#[serde(flatten)] extra` on ~40 structs where a new type silently omits it. Warn-not-fail behavior is unchanged.
- Design override: perspective mesh (§5.3 step 3, "24×24 triangle mesh with a per-cell affine transform and clip") — changed from triangles to **24×24 quad cells**, each with an affine transform and a quad clip (`MeshCell { src, transform, clip }`). Reason: `tiny-skia`'s pattern-shader-plus-clip path takes a quad directly; triangles would double the cell count for identical sub-pixel projective error.
- Design override: `output.locales` — **added** to the §7 schema (absent from the example, which carries only `meta.locale`). Reason: §11 requires one export run to produce every locale × device combination, which needs a declared locale list rather than a single active locale.
- Design override: `version` — **required**, not defaultable, narrowing §7's "everything except `frames[].device.source` is defaultable." Reason: defaulting a schema version means an unversioned document silently adopts whatever the current build assumes, which is the one migration failure that cannot be recovered from.
- Design override: alpha flattening (§5.5 "alpha channel flattened") — **specified** as `FlattenPolicy::Onto(Rgb)`, an explicit composite color supplied by the driver, rather than an unstated default. Reason: the spec mandates the outcome without naming the backdrop; leaving it implicit would make export output depend on `tiny-skia`'s default, which §2.7 forbids.
- Design blueprint: `.lattice/context/editor-shell.md` — Phase 2 (WASM + shell), L1–L4 approved 2026-07-29. Consumes the Phase 1 contracts unchanged.
- Design override: preview pixel transport (§3.3 "transfers finished pixel buffers back as transferable `ArrayBuffer`s") — changed for the **preview path** to a worker-owned `OffscreenCanvas` via `transferControlToOffscreen`, so preview pixels never cross to the main thread at all. Reason: removes a transfer and a main-thread paint from every frame, which is the cheapest way to hold the §3.2 60 fps bar. §3.3's mechanism still stands for **export**, which returns PNG bytes rather than pixels. Consequence: the worker owns surface sizing, so device-class and frame-count changes need an explicit `resizeSurface` message.
- Design override: raw JSON drawer (§8.1 lists it as part of the editor layout) — **reassigned to Phase 3**. Reason: §12 scopes Phase 2 to shell, drag-drop, preview and filmstrip, and §8.5's autosave-plus-watch already makes an external editor a first-class editing surface. The drawer also wants undo/redo beside it, which §12 places in Phase 3.
- Design override: Phase 2 scope (§12's Phase 2 row lists no export) — **added** sequential 1× browser export in a single worker. Reason: makes "a working tool" literally true without pulling Phase 5's worker pool forward; Phase 5 then adds parallelism to an existing path. `canvas.toBlob` is explicitly not used — export encodes via `encode::png` so browser output stays byte-identical to the CLI's.
- Design override: dirty tracking (§8.6 "dirty-region tracking") — narrowed to **frame-level** for Phase 2. Reason: a filmstrip-only edit surface produces no sub-frame changes, so within-frame regions have nothing to exploit until the inspector exists.
- Design override: `/api/*` (§4.2 "Project and asset file bridge") — **specified** as 12 concrete routes including `/api/schema`, `/api/assets` (hash index), `/api/fonts`, and `/api/export`, with `ETag`/`If-Match` revision semantics on `/api/scene`. Reason: §8.5's autosave-plus-watch is a genuine write race; resolving it requires revisions, hash-based echo suppression, and atomic temp+rename on the server.
- Design override: `serve` bind address — **specified** as `127.0.0.1` by default, with `--host` required (and a printed warning) to expose. Reason: `/api/*` is an unauthenticated read/write filesystem API, and §1's "no account system, ever" means scope plus loopback binding is the entire protection. Not a change to the no-accounts stance — a consequence of it.
- Design note: `serve` in Phase 2 exposes `/`, `/api/*`, and `/ws` but not `/mcp` — §4.2's route table is complete only as of Phase 6.
- Design note: `DrawOp::Mesh` and the homography path are defined in the Phase 1 IR but implemented in Phase 4 per §12. Defining the op now keeps the IR stable across that phase boundary; it is not a scope change to Phase 1.
- Design override: text stack (§3 "Text shaping: **`cosmic-text`** (`rustybuzz` + `swash`)", "Font database: **`fontdb`**") — changed to **`rustybuzz` and `ttf-parser` called directly**, with no `cosmic-text` and no `fontdb`. Reason: `cosmic-text`'s contribution is font matching and fallback through `fontdb`, which §6.2 disables on both targets and §6.3 replaces with an owned, explicitly ordered chain; keeping it would ship a dependency whose main feature is switched off, with two line-breaking implementations overlapping. Shaping is still `rustybuzz`, exactly as §3 intends, and glyph rasterization is still `swash`'s job in the raster layer. Coverage, metrics and the fallback walk are `ttf-parser` plus a `cmap` bitset per face.
- Design note: layout-preset geometry (the proportions behind `caption-top`, `caption-bottom`, `hero-crop`) and the shadow-preset table are implementation tuning data, recorded in `.lattice/context/image-marquee.md`. App Store Connect specifies image *dimensions*, never composition, so there is no external authority for these proportions. The spec names the presets; it does not fix their numbers.
- Open question **§13.7 resolved** 2026-07-31 against Apple's [App Store Connect screenshot specifications](https://developer.apple.com/help/app-store-connect/reference/app-information/screenshot-specifications/): only the 6.9" iPhone (1320 × 2868) and 13" iPad (2064 × 2752) are required, with smaller classes scaled automatically and 6.5" (1284 × 2778) as the fallback. Both bundled `devices.json` entries already carried these dimensions and are no longer marked provisional. Apple's own "no alpha channels or transparencies" wording confirms §5.5.
- Design decision: asset input is bounded at **20 MB per encoded file** and **64 megapixels decoded** (~256 MB of RGBA), both checked from the header before any allocation. Reason: a file-size cap alone does not bound a decode — a uniform 50 000² PNG compresses to a few kilobytes and expands to ~10 GB. Oversized assets are refused with a diagnostic rather than downscaled, because silently resizing an input is the failure §5.5 exists to prevent.
- Design blueprint: `.lattice/context/inspector.md` — Phase 3 (Inspector), L1–L4 approved 2026-07-31. Amends the Phase 1 and Phase 2 contracts additively; no approved signature is edited.
- Design override: §13.1 inspector generation ("hand-write ~120 controls, or generate them from the `schemars` output with per-field UI hints") — **answered with a third option**: the build emits a *manifest* (leaf path, type, validity range, widget kind, label, group, order), not markup, and a generic renderer maps entries onto ~14 hand-written control primitives, with bespoke controls registered as path overrides. Reason: keeps the inventory schema-derived — so §2's "every property directly editable" cannot decay silently as the schema grows — without a hint vocabulary that expands until it *is* a UI framework. Coverage is CI-verified: every schema leaf has a control or an explicit exclusion.
- Design override: §8.3 control ranges (tilt −45…45, perspective 500…4000 mm, scale 0.2…2.0, and the rest of the inventory table) — **relocated** from UI control ranges to validity ranges in the Rust schema, enforced by `check_invariants` and read by the manifest generator. The TS hints sidecar keeps only widget kind, label, group, order and unit. Reason: a range is a validity fact about the domain, and duplicating it in the UI lets the two disagree.
- Design override: §8.2 preset expansion ("the inspector shows `iso-left` in the preset dropdown with a modified dot and a revert arrow") — **specified** as `Meta.origins: BTreeMap<JsonPointer, SemanticOrigin>` persisted in the scene document. Reason: expansion overwrites the semantic string and nothing recomputes it, so the origin must be recorded; a session-only map loses the affordance on reload or on the external edits §8.5 makes a first-class editing path.
- Design override: §8.5 per-property locks — **placed** in the document as `Meta.locks: BTreeSet<JsonPointer>`, where the Phase 1 design had modeled `LockSet` as a side input to `apply_patch`. Reason: locks must survive template swaps and AI regeneration, so they are document state; `apply_patch` keeps its parameter but the driver now derives it from the document being patched.
- Design override: §8.6 WASM boundary (render-only) — **extended** with hit-test geometry: `LaidOutSheet.bounds: BTreeMap<JsonPointer, Rect>` in sheet space, carried back on every `PreviewResponse` alongside `computed`. Reason: the Phase 2 design put preview pixels in a worker-owned `OffscreenCanvas`, so the main thread can neither read pixels nor compute layout, and computing bounds in TypeScript is the parallel implementation the stack exists to prevent. A `hit_test(point)` round-trip per mousemove would queue behind an unpreemptable render call.
- Design note: §8.3's control inventory is delivered **complete in Phase 3**, including pose angles, perspective, thickness, contact shadow and mesh-blob controls that §12 renders in Phase 4. Those controls write valid JSON and the preview draws flat until Phase 4. Reason: §2's "every property directly editable" is only literally true at the end of this phase if the inventory is whole, and splitting it would ask the §13.1 gate twice.
- Design blueprint: `.lattice/context/depth.md` — Phase 4 (Depth), L1–L4 approved 2026-08-02. Scope: the 3D pose and its homography, thickness extrusion, and the contact shadow. Adds one variant to the Phase 1 IR; edits no approved signature.
- Design override: §5.3 step 3 subdivision ("a 24×24 triangle mesh with a per-cell affine transform and clip", already changed to quad cells in Phase 1) — cell count is now **adaptive, 4×4 to 24×24, chosen in `raster/` at the render scale** rather than fixed in `layout/`. Reason: the `DrawList` is deliberately scale-independent, so a count fixed at layout time makes a 0.25× preview pay a 1× export's cell cost. The stage that knows the scale is the one that can choose, which is the same argument that put curve flattening in the rasterizer.
- Design override: §5.3 / §8.3 perspective ("500 … 4000 mm focal") — `focal` is a **clearance in the device's own pixel space**, with the camera placed `focal` in front of the nearest rotated corner rather than in front of the plane. Reason: `DeviceSpec` carries screen pixels and no physical dimensions, so millimetres were never derivable; the clearance reading keeps §8.3's range monotone at every device size and makes the projective divide non-degenerate by construction. It has to be — `check_ranges` only warns (constraint #13), so out-of-range angles reach the renderer, and the schema's own declared extremes (`rotateY: 45°`, `rotateX: 30°`, `focal: 500`) put a corner of a 1320 × 2868 device behind a camera placed at the plane.
- Design override: §5.3 step 4 extrusion threshold ("when `|rotateY| > ~4°`") — **`|rotateY| > 4°` OR `|rotateX| > 4°`**. Reason: a device pitched 20° with no yaw shows its bottom edge; the spec's condition names one axis and describes both.
- Design override: §5.3 step 5 contact shadow ("fill dark, blur proportional to `elevation`") — `elevation` drives **offset, blur and opacity** together. Reason: one field, three consequences; a shadow that softens without also weakening and moving reads as a smudge rather than a lift.
- Design override: §5.3 step 5's "project the quad onto the ground plane" — the shadow is cast from the **device's own outline compressed toward the ground**, by a constant standing for the viewing angle, and is recorded as an artistic construction rather than physics. Reason: the slab's true contact patch is its base, and a device standing upright touches the ground along a *line* — yaw rotates only in x–z, so for any pose without pitch that patch has zero height on screen and `tilt-left`, `tilt-right` and `flat` would cast nothing at all. The alternative that is real geometry needs a light direction the §7 schema does not carry, which is the same reason the extrusion shading uses fixed per-face factors instead of a lighting model. Found by rendering the phase rather than by testing it.
- Design alignment: §5.3 steps 1–3 ("compose the device into an offscreen `Pixmap` … map the pixmap into that quad via a homography") — honoured **literally**, via `LayerEffect::Warp(Quad)`: `raster/` renders the composed group offscreen and maps it onto the projected quad. Phase 1's IR had made this look impossible, because `DrawOp::Mesh` warps an asset bitmap and cannot name a group of ops. Additive to the Phase 1 contract; no approved signature is edited.
- Design note: §12's Phase 4 row lists five items, of which **mesh gradients** and the **panorama scope toggle** were delivered in Phase 1 — `layout/background.rs` emits seeded mesh blobs, and `space: "sheet"` / `standalone` / `ImageFit::Panorama` are carried by spans and `frame_view` slicing. Phase 4 is the remaining three: pose, extrusion, contact shadow.
- Design note: §8.3's **three-state background scope toggle** (*this frame* / *all frames* / *sheet*) is **not built as a single control**. All three outcomes are reachable — `/frames/*/space` renders as a two-choice enum in the rail, and Phase 3 ships apply-to-all as a bulk operation — but the switch §8.3 describes does not exist. Recorded as an inspector gap, not a renderer one; Phase 4 is Rust-only by design.
- Design note: Phase 4 adds editor fidelity on a turned device as a capability, which §5.3 does not mention — it exists because Phase 3 does. `LaidOutSheet.bounds` publishes the **axis-aligned bounding box** of the projected body, so a tilted device selects and drags; publishing the corner quad, so handles land on the true corners, is recorded as a known gap in `.lattice/context/depth.md`.
- Design blueprint: `.lattice/context/scale.md` — Phase 5 (Scale), L1–L4 approved 2026-08-02. Scope: per-locale assets, font distribution and colour emoji, and the worker-pool bulk export.
- Open question **§13.2 resolved** 2026-08-02: colour glyphs are rendered from **COLR v0 and v1 only**, walked through `ttf-parser`'s existing `colr` module into the paths, paints, clips and layers `raster/` already has. Embedded bitmaps (`CBDT`/`sbix`) and SVG-in-OpenType continue to report `UnsupportedFeature`, now told apart from one another. Reason: Noto Color Emoji's current release is COLRv1 at ~1.6 MB, so one paint-graph walk covers the bundled face and every modern Noto build with no new dependency; SVG would put a full SVG renderer inside a crate that must stay byte-reproducible.
- Open question **§13.3 resolved** 2026-08-02: font subsets are **fetched on demand from a pinned release and verified by hash** before being placed, by `marquee-cli` alone. Reason: it is what makes §6.4's `→ marquee fonts add noto-sans-jp` lead somewhere. The HTTP client is confined to one provisioning verb behind a `Fetch` seam, so the renderer stays offline by construction and §2's "never a network call to render or export" is unaffected; a pinned hash means a re-cut upstream release fails loudly instead of silently changing output.
- Design override: §6.3 bundled faces ("a small Latin set (sans, serif, mono) plus Noto Color Emoji") — **sans and emoji are compiled in; serif, mono and every CJK subset are fetched**. Reason: the distinction that matters is which absence degrades silently. A missing serif family reports through the coverage check and names the subset to add; a missing emoji face draws an outline where a colour glyph belongs, which is precisely the failure §6.3 was written to prevent.
- Design override: §11 per-locale screenshots ("screenshots resolve per-locale from `shots/{locale}/`") — **specified as an explicit `{locale}` placeholder** written in the path and expanded at resolve time, rather than an implicit per-locale directory search. Reason: substitution is a rewrite into the `ResolvedScene`, so the document keeps what the author wrote, the inspector shows it, `apply_patch` round-trips it, and one document stays portable across locales. Opting in also keeps every document written before the convention valid.
- Design note: §12's Phase 5 row lists six items, of which **four were delivered in Phase 1** — coverage checks (`GlyphCoverage`, surfaced by `validate` and `fonts coverage`), the fastlane layout (`out/{locale}/{device}/N_slug.png`), the preflight report (`validate` plus the exit-code contract), and §11's translated-caption overflow warning (`CaptionOverflow`). Phase 5 is the remaining two plus the colour-emoji debt §13.2 carried since Phase 1.
- Design note: §12's "worker-pool bulk export" is scoped to the **browser**, per §3.3's design. `marquee render` stays single-threaded; native parallelism is a different mechanism and a separate dependency decision.
- Design note: §8.6 dirty-region tracking remains **frame-level** in Phase 3. Phase 2 narrowed it "until the inspector exists"; the inspector now exists and the design still marks whole frames, relying on 0.25× preview plus latest-wins coalescing to hold §3.2's 60 fps bar. Within-frame regions are the lever if that bar is missed in practice — deferred, not dropped.
- Design blueprint: `.lattice/context/polish.md` — Phase 7 (Polish), L1–L4 approved 2026-08-04. Scope: the template gallery, palette extraction, glass and reflection, and the contact-sheet HTML. Adds one variant to the Phase 1 IR and two defaulted schema fields; edits no approved signature.
- Design override: §12's Phase 7 row — "glass/reflection **overlays**" — neither is an `Overlay`. Glass is `BoxSpec.glass`, reflection is `DeviceElement.reflection`, and §5.4's overlay list (`noise`, `vignette`, `scrim`, `blur`) is unchanged. Reason: `with_overlays` is handed a rectangle and runs before any element is emitted, so an overlay cannot know where the device or the caption box is — and both effects are defined entirely by that position. A reflection joins the family the contact shadow already occupies; a glass panel is a property of the box it frosts.
- Design decision: glass gets a **true backdrop blur** by having `layout/` re-emit the ops beneath the panel into a box-clipped, blurred `Layer`, rather than by reading already-drawn pixels. Reason: `raster/` is stateless by the Phase 1 decision that `frame_view` slicing and every layer offscreen depend on. `PushClip`/`PopClip` and `LayerEffect::Blur` already exist, so this needs no new op; the cost is that the ops under a glass panel appear twice in the draw list.
- Design override: §12's "contact-sheet HTML" — **specified**, since §12's table cell is the only place the spec names it. A local review page (not a store-listing mock), grouped by locale × device, embedding thumbnails encoded from the export's own pixmaps at a fixed `THUMB_SCALE`, carrying no timestamp, run id or absolute path, built in `marquee-render::contact` and written by **both** drivers per §4.1. Reason: §5.5 already makes `validate` the textual preflight gate; this is its visual half, and an artifact people diff must not change on every run. Full-size PNGs were rejected on arithmetic — ten frames × two devices × four locales is ~120 MB held in memory.
- Open question **§13.5 resolved** 2026-08-04: bundled templates are **CC0-1.0**, carried as an SPDX `license` field on every `Template` rather than as a LICENSE file. Reason: §13.5's point is that someone shipping a commercial app should not have to think about it, which only holds if the answer travels with the template — through `list_templates`, through the gallery, and through any `/data/templates/*.json` a user adds.
- Design decision: a template supplies a **style cycle**, not a frame count — frames come from the project's screenshots. Reason: `draft_scene` already hardcodes exactly this rule (alternating layouts by index), so the catalog generalizes what shipped in Phase 6 rather than inventing a second convention. A fixed frame count would either discard screenshots or leave empty frames.
- Design alignment: §8.5 "locked properties survive template swaps" — honoured literally. `Template::apply` takes the current document so locks, their values and their `meta.origins` carry across, and returns the locks it had to prune because their positional paths no longer resolve. A swap onto a shorter document reports what it dropped rather than dropping it silently.
- Design override: §8.6 WASM boundary — **extended** with `templates()`, `apply_template()` and `suggest_palette()`, plus a `contact_sheet` flag on `ExportRequest` and the page on `ExportResponse`. Reason: the sheet's thumbnails come from pixmaps that exist only inside the export call, so a separate method would re-render the whole matrix to get them back. Additive; no existing method is edited.
- Design note: §12's Phase 7 row lists four items, of which **palette extraction is half delivered** — `marquee-render/src/analyze.rs` has extracted dominant colours, luminance and accent since Phase 6, for §9.2's `analyze_screenshot`. Phase 7 adds the domain policy that turns a summary into `bg`/`text`/`accent`/`muted` under a WCAG AA contrast rule, and the editor surface that writes them. `DeviceElement.glare` (§5.2) likewise already draws the screen sheen.
- Design blueprint: `.lattice/context/posed-handles.md` — L1–L4 approved 2026-08-07. Scope: true-corner outlines for turned elements, so selection, handles and hit-testing land where a posed device, a rolled device or a rotated caption actually is. Adds no schema leaf and edits no approved signature.
- Design override: §8.6 WASM boundary — **extended** with `outlines`, a sparse map of four-corner quads keyed as `bounds` is, carried on `PreviewResponse` beside it. Reason: since Phase 4 the published rectangle has described something that is no longer a rectangle, and the main thread can neither lay the sheet out nor read pixels to find out. Additive and sparse — an upright document publishes an empty map, so §3.2's preview budget is answered structurally rather than by measurement. Every key in `outlines` also exists in `bounds`, and its own AABB lies inside the rect published there.
- Design note: this is **not a §12 row** — the delivery plan closed at Phase 7. It is the fidelity gap `.lattice/context/depth.md` recorded deliberately when Phase 4 made `bounds` an axis-aligned box around a projected quad, and whose own log names the fix as a self-contained follow-on.
- Design note: `Quad` **moves from `marquee-render::layout::ir` to `marquee-scene::values`**, with `bounds()` and `translated()`, and the IR re-exports it. Reason: it now crosses to TypeScript, and everything that crosses is generated from the schema rather than hand-written — which needs `Serialize` and `JsonSchema`, and a home the schema emitter can see. `Rect` and `Point` already live there and are imported by the IR for the same reason. All 65 existing use sites are untouched.
- Design note: **defect found while scoping, repaired here.** A rotated text block published the rectangle it had *before* rotation (`layout/text.rs`, where `bounds` is inserted above the `Transform` that `decorate` applies), so a caption turned 45° was selectable where nothing was drawn and not selectable where it was. Its published rect becomes the AABB of the drawn shape — what the device path has always published. §8.4's "edge handles to resize boxes" remains unimplemented, as Phase 3 recorded: `BoxSpec` carries `fit`, not a width.
