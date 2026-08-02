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

import type { ConcreteValue, Diagnostic, Rect } from '../scene/generated';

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
  | { t: 'resizeSurface'; surfaceId: number; w: number; h: number }
  | { t: 'releaseSurface'; surfaceId: number }
  | { t: 'renderPreview'; req: PreviewRequest }
  | { t: 'renderExport'; req: ExportRequest };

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

export interface HostErrorShape {
  kind: string;
  message: string;
}
