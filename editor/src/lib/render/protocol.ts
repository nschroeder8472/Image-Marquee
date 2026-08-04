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

import type { ConcreteValue, Diagnostic, Provenance, Rect } from '../scene/generated';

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
      computed: Record<string, ConcreteValue>;
    }
  | { t: 'exportPng'; seq: number; frame: number; slug: string; png: ArrayBuffer }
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
  computed: Record<string, ConcreteValue>;
}

export interface ExportResponse {
  seq: number;
  frame: number;
  slug: string;
  png: Uint8Array;
  diagnostics: Diagnostic[];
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
