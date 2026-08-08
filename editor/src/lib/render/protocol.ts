/**
 * The worker protocol, and the request shapes the WASM session takes.
 *
 * Hand-written, and spelled `snake_case` on purpose: these cross into Rust
 * through `serde`, which uses the field names the structs declare. Renaming
 * half the boundary to camelCase would put `fix_hint` and `sceneJson` in one
 * object.
 *
 * Everything here is a plain structure or an `ArrayBuffer`. No framework type
 * crosses, and no pixels do — a finished preview stays in the worker, on the
 * canvas the worker owns.
 */

import type { ConcreteValue, Diagnostic, Provenance, Quad, Rect } from '../scene/generated';

export interface PreviewRequest {
  scene_json: string;
  /** §3.2's preview runs at 0.25. An export goes through `ExportRequest`. */
  scale: number;
  /** The host's dirty set, not the whole sheet. */
  frames: number[];
  device: string;
  locale: string;
  /** Frame index → the surface registered for it. */
  surfaces: [number, number][];
  seq: number;
}

export interface ExportRequest {
  scene_json: string;
  device: string;
  locale: string;
  frame: number;
  seq: number;
  /**
   * Encode a review-page thumbnail from this frame's pixmap while it exists.
   *
   * Per frame because that is what an export is here: the pool drives one call
   * per frame, so there is no single response a finished page could ride on.
   * The rows are collected and the page asked for once, at the end.
   */
  contact_sheet: boolean;
}

/** One row of the review page, as `contact::Entry` spells it. */
export interface ContactEntry {
  locale: string;
  device: string;
  index: number;
  caption: string | null;
  declared: { w: number; h: number };
  actual: { w: number; h: number };
  severity: 'error' | 'warning' | null;
  thumbnail: number[];
}

export type ToWorker =
  | { t: 'init'; surfaces: { surfaceId: number; canvas: OffscreenCanvas }[] }
  | { t: 'putFont'; faceId: string; bytes: ArrayBuffer }
  | { t: 'putAsset'; path: string; hash: string; bytes: ArrayBuffer }
  | { t: 'mapAsset'; path: string; hash: string }
  | { t: 'putStrings'; locale: string; table: string }
  /**
   * How much decoded RGBA this instance may retain.
   *
   * The host sets it because the host is the one that knows how many instances
   * there are — §3.3's pool divides a ceiling among N workers, and a screenshot
   * decodes to ~15 MiB whatever its file compressed to. Sent before any render,
   * and never after: it changes what is *kept*, not what is produced.
   */
  | { t: 'setAssetBudget'; bytes: number }
  | { t: 'resizeSurface'; surfaceId: number; w: number; h: number }
  | { t: 'releaseSurface'; surfaceId: number }
  | { t: 'renderPreview'; req: PreviewRequest }
  | { t: 'renderExport'; req: ExportRequest }
  /**
   * One path expanded to its concrete form — §8.2's fallback for slots layout
   * never computed. The hot path reads `computed` off the last preview instead,
   * because a drag cannot begin without a numeric starting position and this
   * queues behind whatever the worker is painting.
   */
  | { t: 'expandAt'; seq: number; scene_json: string; path: string }
  /**
   * The review page, from rows the pool collected across a whole run.
   *
   * Built in the worker rather than here for the reason §4.1 gives: a second
   * implementation of the page is a second thing that can disagree with what
   * the CLI writes, and this artifact exists to be compared.
   */
  | { t: 'contactSheet'; seq: number; entries: ContactEntry[] }
  /** The bundled starting points (§12, Phase 7). Compiled in, so no upload. */
  | { t: 'templates'; seq: number }
  /**
   * One template wired to this project's screenshots.
   *
   * `current_scene_json` is what keeps §8.5's locked properties alive across
   * the swap; `null` for a project with no document yet.
   */
  | {
      t: 'applyTemplate';
      seq: number;
      id: string;
      screenshots: string[];
      current_scene_json: string | null;
    }
  /** A palette read off a screenshot the worker already holds. */
  | { t: 'suggestPalette'; seq: number; asset: string }
  /** Text the drawer holds, which is not yet the document. */
  | { t: 'validate'; seq: number; scene_json: string };

export type FromWorker =
  | { t: 'ready' }
  /**
   * Acknowledgment only — pixels never cross. `bounds` and `computed` ride
   * along because the main thread owns no bitmap and no layout; Phase 3's
   * inspector hit-tests and snaps against them, and carrying them on a
   * response the editor already awaits costs no extra round trip.
   */
  | {
      t: 'previewPainted';
      seq: number;
      painted: number[];
      bounds: Record<string, Rect>;
      outlines: Record<string, Quad>;
      computed: Record<string, ConcreteValue>;
    }
  | {
      t: 'exportPng';
      seq: number;
      frame: number;
      slug: string;
      png: ArrayBuffer;
      /** Present only when the request asked for one. */
      thumbnail: number[] | undefined;
      declared: { w: number; h: number };
      actual: { w: number; h: number };
    }
  | { t: 'contactSheetBuilt'; seq: number; html: string }
  | { t: 'templatesListed'; seq: number; items: TemplateInfo[] }
  | {
      t: 'templateApplied';
      seq: number;
      scene_json: string;
      locks_kept: string[];
      locks_dropped: string[];
    }
  | { t: 'paletteSuggested'; seq: number; suggestion: PaletteSuggestion }
  | { t: 'diagnostics'; seq: number; items: Diagnostic[] }
  | { t: 'expanded'; seq: number; value: ConcreteValue; provenance: Provenance }
  /**
   * Its own message rather than `diagnostics`, which every listener treats as
   * the running preview's. These belong to a buffer the author is typing into
   * and describe a document that is not on screen — announcing them would
   * replace the canvas's complaints with a half-finished paste's.
   */
  | { t: 'validated'; seq: number; diagnostics: Diagnostic[] }
  /** The host called the worker wrong. Never a scene problem. */
  | { t: 'hostError'; seq: number; kind: string; message: string };

/** What `MarqueeSession.render_preview` hands back, before it is split up. */
export interface PreviewResponse {
  seq: number;
  painted: number[];
  diagnostics: Diagnostic[];
  bounds: Record<string, Rect>;
  outlines: Record<string, Quad>;
  computed: Record<string, ConcreteValue>;
}

export interface ExportResponse {
  seq: number;
  frame: number;
  slug: string;
  png: Uint8Array;
  thumbnail?: Uint8Array;
  declared: { w: number; h: number };
  actual: { w: number; h: number };
  diagnostics: Diagnostic[];
}

/** One starting point, as the gallery lists it. */
export interface TemplateInfo {
  id: string;
  name: string;
  description: string;
  /** SPDX identifier — `CC0-1.0` for everything bundled (§13.5). */
  license: string;
  frames: number;
}

/** Where a proposed palette entry came from, so the UI can say why. */
export type SlotSource = 'dominant' | 'accent' | 'contrast';

export interface PaletteSlot {
  /** `#RRGGBB`, as the document stores it. */
  color: string;
  source: SlotSource;
}

/** The four entries §7's own example names. */
export interface PaletteSuggestion {
  bg: PaletteSlot;
  text: PaletteSlot;
  accent: PaletteSlot;
  muted: PaletteSlot;
}

/** What `MarqueeSession.expand_at` hands back. */
export interface ExpandResponse {
  value: ConcreteValue;
  provenance: Provenance;
}

/** What `MarqueeSession.validate` hands back. */
export interface ValidateResponse {
  diagnostics: Diagnostic[];
}

export interface HostErrorShape {
  kind: string;
  message: string;
}
