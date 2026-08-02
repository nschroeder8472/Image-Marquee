/**
 * The only thing in the editor that talks to the worker.
 *
 * Everything that crosses into WASM crosses here: uploads, previews, exports.
 * Concentrating it is what makes "no domain model in TypeScript" checkable — a
 * second caller would be a second place for resolution to leak into.
 *
 * Three rules it owns:
 *
 * * **Latest wins, never queue.** A running WASM call cannot be preempted —
 *   no threads, no cancellation — so responsiveness comes from bounding work
 *   per call rather than interrupting it. At most one request is in flight and
 *   at most one is pending; a new request replaces the pending one.
 * * **Upload once, by content.** An asset the worker already holds under its
 *   hash is not re-sent; a path pointing at known bytes is mapped instead.
 *   That is what makes a reload cheap across sessions rather than only within
 *   one.
 * * **Export is sequential.** One frame at a time at 1×, returning PNG bytes
 *   from `encode::png` — never a canvas encode, which would produce a
 *   different file from the CLI's.
 *
 * One consequence of a single worker: an export and a preview share its message
 * queue, so a preview requested during an export waits behind a whole 1× frame.
 * Phase 2 accepts that — the worker pool that would fix it is Phase 5, and the
 * export path exists so that it has something to parallelize. A UI that runs an
 * export should say it is busy rather than let the preview look wedged.
 */

import type { Diagnostic } from '../scene/generated';
import type { Unsubscribe } from '../scene/store';
import type { AssetEntry, FontFaceEntry, ProjectBridge } from '../bridge';
import type {
  ExportRequest,
  FromWorker,
  PreviewRequest,
  ToWorker,
} from './protocol';

export interface SurfaceBinding {
  surfaceId: number;
  frame: number;
  canvas: HTMLCanvasElement;
}

export interface ExportAllRequest {
  sceneJson: string;
  locale: string;
  devices: string[];
  frameCount: number;
}

export interface ExportProgress {
  device: string;
  frame: number;
  total: number;
}

export interface ExportSummary {
  written: number;
  diagnostics: Diagnostic[];
}

/**
 * The host called the worker wrong — a hash that does not match its bytes, a
 * surface nobody registered, a request that will not deserialize.
 *
 * Separate from diagnostics on purpose: a diagnostic is something about the
 * document that the author can fix, and this is not. It still has to reach
 * someone, or a failed upload is a frame that quietly never appears.
 */
export interface HostError {
  kind: string;
  message: string;
}

export interface RenderSession {
  /**
   * Hands the worker canvases, at boot and afterwards.
   *
   * A frame added or duplicated at runtime brings a new `<canvas>` with it,
   * and `transferControlToOffscreen` works once per element — so there is no
   * way to reuse an existing surface for it. There is no waiting to do first:
   * the worker queues what arrives before its module is instantiated.
   */
  registerSurfaces(surfaces: SurfaceBinding[]): void;
  /**
   * The slot a surface belonged to is gone.
   *
   * Its pair with `registerSurfaces` is what keeps the worker's registry from
   * growing with every frame the author deletes or duplicates — each of those
   * arrives as a new canvas under a new id, and nothing else would ever free
   * the one it replaced.
   */
  releaseSurface(surfaceId: number): void;
  ensureFonts(faces: FontFaceEntry[]): Promise<void>;
  ensureAssets(entries: AssetEntry[]): Promise<void>;
  /**
   * Bytes the page already holds — a file just dropped on a frame.
   *
   * Flow J writes the file to the server first so the document never points at
   * something absent, then sends these bytes straight on. Going through
   * `ensureAssets` instead would download a screenshot the browser is already
   * holding in memory.
   */
  putAsset(entry: AssetEntry, bytes: ArrayBuffer): void;
  ensureStrings(locales: string[]): Promise<void>;
  resizeSurface(surfaceId: number, w: number, h: number): void;
  /** Fire-and-forget. Coalesced: one in flight, one pending, latest wins. */
  requestPreview(request: Omit<PreviewRequest, 'seq'>): void;
  exportAll(
    request: ExportAllRequest,
    onProgress?: (progress: ExportProgress) => void,
  ): Promise<ExportSummary>;
  onDiagnostics(listener: (items: Diagnostic[]) => void): Unsubscribe;
  onHostError(listener: (error: HostError) => void): Unsubscribe;
  dispose(): void;
}

/** The part of `Worker` this module uses, so a test can stand in for one. */
export interface WorkerLike {
  postMessage(message: ToWorker, transfer?: Transferable[]): void;
  addEventListener(type: 'message', listener: (event: { data: FromWorker }) => void): void;
  /** A worker that died. Nothing it was working on will ever answer. */
  addEventListener(type: 'error', listener: () => void): void;
  terminate(): void;
}

export function createRenderSession(
  worker: WorkerLike,
  bridge: ProjectBridge,
): RenderSession {
  return new WorkerRenderSession(worker, bridge);
}

class WorkerRenderSession implements RenderSession {
  #seq = 0;
  /** The request the worker is working on, if any. */
  #inFlight: number | undefined;
  /** The one request waiting behind it. A newer request replaces it. */
  #pending: PreviewRequest | undefined;
  readonly #uploadedAssets = new Set<string>();
  readonly #mappedPaths = new Map<string, string>();
  readonly #uploadedFonts = new Set<string>();
  readonly #uploadedLocales = new Set<string>();
  readonly #diagnosticListeners = new Set<(items: Diagnostic[]) => void>();
  readonly #hostErrorListeners = new Set<(error: HostError) => void>();
  readonly #awaitingExport = new Map<number, PendingExport>();
  /**
   * Diagnostics arrive on their own message, ahead of the PNG. Held by
   * sequence number so an export summary reports what its own render found —
   * forwarding them to listeners alone would leave `exportAll` claiming a
   * clean run over a set full of missing screenshots.
   */
  readonly #exportDiagnostics = new Map<number, Diagnostic[]>();
  constructor(
    private readonly worker: WorkerLike,
    private readonly bridge: ProjectBridge,
  ) {
    worker.addEventListener('message', (event) => this.#receive(event.data));
    worker.addEventListener('error', () => this.#abandon());
  }

  registerSurfaces(surfaces: SurfaceBinding[]): void {
    const transferred = surfaces.map(({ surfaceId, canvas }) => ({
      surfaceId,
      // Transferred once per element. From now on the worker owns this
      // surface — which is also why a device-class or frame-count change has
      // to arrive as an explicit `resizeSurface`.
      canvas: canvas.transferControlToOffscreen(),
    }));

    this.worker.postMessage(
      { t: 'init', surfaces: transferred },
      transferred.map(({ canvas }) => canvas),
    );
  }

  async ensureFonts(faces: FontFaceEntry[]): Promise<void> {
    for (const face of faces) {
      if (this.#uploadedFonts.has(face.face_id)) {
        continue;
      }
      const bytes = await this.bridge.getFontBytes(face.face_id);
      this.worker.postMessage({ t: 'putFont', faceId: face.face_id, bytes }, [bytes]);
      this.#uploadedFonts.add(face.face_id);
    }
  }

  /**
   * Sends only what the worker does not already hold.
   *
   * A screenshot dropped on four frames uploads once; a reload uploads
   * nothing, because the index is hashes rather than bytes and the worker's
   * registry is addressed the same way.
   */
  async ensureAssets(entries: AssetEntry[]): Promise<void> {
    for (const entry of entries) {
      if (!this.#uploadedAssets.has(entry.hash)) {
        const bytes = await this.bridge.getAssetBytes(entry.path);
        this.worker.postMessage(
          { t: 'putAsset', path: entry.path, hash: entry.hash, bytes },
          [bytes],
        );
        this.#uploadedAssets.add(entry.hash);
        this.#mappedPaths.set(entry.path, entry.hash);
        continue;
      }

      // The bytes are held; only the path needs pointing at them. This is the
      // re-drop of a file the worker has seen, and the whole reason `mapAsset`
      // exists beside `putAsset`.
      if (this.#mappedPaths.get(entry.path) !== entry.hash) {
        this.worker.postMessage({ t: 'mapAsset', path: entry.path, hash: entry.hash });
        this.#mappedPaths.set(entry.path, entry.hash);
      }
    }
  }

  putAsset(entry: AssetEntry, bytes: ArrayBuffer): void {
    this.worker.postMessage(
      { t: 'putAsset', path: entry.path, hash: entry.hash, bytes },
      [bytes],
    );
    this.#uploadedAssets.add(entry.hash);
    this.#mappedPaths.set(entry.path, entry.hash);
  }

  async ensureStrings(locales: string[]): Promise<void> {
    for (const locale of locales) {
      if (this.#uploadedLocales.has(locale)) {
        continue;
      }
      const table = await this.bridge.getStrings(locale);
      this.worker.postMessage({ t: 'putStrings', locale, table });
      this.#uploadedLocales.add(locale);
    }
  }

  resizeSurface(surfaceId: number, w: number, h: number): void {
    this.worker.postMessage({ t: 'resizeSurface', surfaceId, w, h });
  }

  releaseSurface(surfaceId: number): void {
    this.worker.postMessage({ t: 'releaseSurface', surfaceId });
  }

  requestPreview(request: Omit<PreviewRequest, 'seq'>): void {
    const next: PreviewRequest = { ...request, seq: ++this.#seq };

    if (this.#inFlight !== undefined) {
      // Replaces whatever was waiting. Queueing instead is how a drag falls
      // further and further behind the pointer.
      this.#pending = next;
      return;
    }

    this.#send(next);
  }

  async exportAll(
    request: ExportAllRequest,
    onProgress?: (progress: ExportProgress) => void,
  ): Promise<ExportSummary> {
    const diagnostics: Diagnostic[] = [];
    let written = 0;

    for (const device of request.devices) {
      for (let frame = 0; frame < request.frameCount; frame += 1) {
        const exported = await this.#exportFrame({
          scene_json: request.sceneJson,
          device,
          locale: request.locale,
          frame,
          seq: ++this.#seq,
        });
        diagnostics.push(...exported.diagnostics);

        if (exported.png.byteLength > 0) {
          await this.bridge.postExport(
            {
              locale: request.locale,
              device,
              index: frame,
              // From the renderer, which resolved it. Working the caption out
              // here would be the derivation the boundary rule forbids.
              slug: exported.slug,
            },
            exported.png,
          );
          written += 1;
        }

        onProgress?.({ device, frame, total: request.frameCount });
      }
    }

    return { written, diagnostics };
  }

  onDiagnostics(listener: (items: Diagnostic[]) => void): Unsubscribe {
    this.#diagnosticListeners.add(listener);
    return () => this.#diagnosticListeners.delete(listener);
  }

  onHostError(listener: (error: HostError) => void): Unsubscribe {
    this.#hostErrorListeners.add(listener);
    return () => this.#hostErrorListeners.delete(listener);
  }

  dispose(): void {
    this.#pending = undefined;
    this.#diagnosticListeners.clear();
    this.#hostErrorListeners.clear();
    this.#abandon();
    this.#exportDiagnostics.clear();
    this.worker.terminate();
  }

  #send(request: PreviewRequest): void {
    this.#inFlight = request.seq;
    this.worker.postMessage({ t: 'renderPreview', req: request });
  }

  #exportFrame(request: ExportRequest): Promise<ExportedFrame> {
    return new Promise((resolve, reject) => {
      this.#awaitingExport.set(request.seq, { resolve, reject });
      this.worker.postMessage({ t: 'renderExport', req: request });
    });
  }

  /**
   * The worker died. Nothing it held will ever answer, so everything waiting
   * on it is failed rather than left to wait forever — an export loop with no
   * way out reports neither success nor failure, which is the worst of both.
   */
  #abandon(): void {
    for (const seq of [...this.#awaitingExport.keys()]) {
      this.#failExport(seq, 'the preview worker stopped');
    }
    this.#inFlight = undefined;
    this.#pending = undefined;
  }

  #receive(message: FromWorker): void {
    switch (message.t) {
      // Nothing to do with it. The worker queues messages that arrive before
      // its module is instantiated, so no caller here has to wait — but a
      // silent drop would read as a message the protocol forgot.
      case 'ready':
        return;

      case 'diagnostics':
        if (this.#awaitingExport.has(message.seq)) {
          this.#exportDiagnostics.set(message.seq, message.items);
        }
        this.#announce(message.items);
        return;

      case 'previewPainted':
        this.#settle(message.seq);
        return;

      case 'exportPng':
        this.#finishExport(message.seq, { slug: message.slug, png: message.png });
        return;

      case 'hostError':
        // Reported *and* ended. Without the report a failed upload is a frame
        // that quietly never appears; without ending the request, every later
        // preview stalls behind a call that already failed.
        for (const listener of this.#hostErrorListeners) {
          listener({ kind: message.kind, message: message.message });
        }
        this.#failExport(message.seq, `${message.kind}: ${message.message}`);
        this.#settle(message.seq);
        return;
    }
  }

  #finishExport(seq: number, produced: { slug: string; png: ArrayBuffer }): void {
    const waiting = this.#awaitingExport.get(seq);
    if (!waiting) {
      return;
    }

    waiting.resolve({ ...produced, diagnostics: this.#exportDiagnostics.get(seq) ?? [] });
    this.#forget(seq);
  }

  #failExport(seq: number, reason: string): void {
    const waiting = this.#awaitingExport.get(seq);
    if (!waiting) {
      return;
    }

    waiting.reject(new Error(`export of request ${seq} failed: ${reason}`));
    this.#forget(seq);
  }

  #forget(seq: number): void {
    this.#awaitingExport.delete(seq);
    this.#exportDiagnostics.delete(seq);
  }

  /** One request finished; whatever was waiting for it goes now. */
  #settle(seq: number): void {
    if (this.#inFlight !== seq) {
      // A response to a superseded request. `seq` is what makes that
      // recognizable rather than a mystery repaint.
      return;
    }

    this.#inFlight = undefined;
    const pending = this.#pending;
    this.#pending = undefined;
    if (pending) {
      this.#send(pending);
    }
  }

  #announce(items: Diagnostic[]): void {
    for (const listener of this.#diagnosticListeners) {
      listener(items);
    }
  }
}

interface ExportedFrame {
  slug: string;
  png: ArrayBuffer;
  diagnostics: Diagnostic[];
}

interface PendingExport {
  resolve: (frame: ExportedFrame) => void;
  reject: (error: Error) => void;
}
