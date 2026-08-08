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

import type { ConcreteValue, Diagnostic, Provenance, Quad, Rect } from '../scene/generated';
import type { Unsubscribe } from '../scene/store';
import type { AssetEntry, FontFaceEntry, ProjectBridge } from '../bridge';
import type {
  ExportRequest,
  FromWorker,
  PaletteSuggestion,
  PreviewRequest,
  TemplateInfo,
  ToWorker,
} from './protocol';

/** A template wired to the project, with what became of its locks. */
export interface AppliedTemplate {
  /** The document to commit, as one undoable `replaceDocument`. */
  sceneJson: string;
  locksKept: string[];
  /**
   * Locks the new document has no room for — a shorter template over a longer
   * project. Shown before the swap commits: a lock that vanishes silently is
   * worse than a swap that asks first.
   */
  locksDropped: string[];
}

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

/** One semantic value in its concrete form, and what it was before. */
export interface Expanded {
  value: ConcreteValue;
  provenance: Provenance;
}

/**
 * What a finished preview knew, beyond the pixels it painted.
 *
 * The main thread owns no bitmap and no layout, so this is the only way it
 * learns where anything is. It rides back on a response the editor already
 * awaits — a `hit_test` round trip per pointer-move would queue behind an
 * unpreemptable render call and arrive after the pointer had moved on.
 */
export interface PreviewMeta {
  /** Sheet space, so peer snapping reaches across frames (§8.4). */
  bounds: Readonly<Record<string, Rect>>;
  /**
   * The true corners of whatever is turned, keyed as `bounds` is.
   *
   * Sparse: an entry only where an element is posed, rolled or rotated, so an
   * upright document carries nothing extra on every repaint. Everything else
   * reads its rect, which is the box around the same shape.
   */
  outlines: Readonly<Record<string, Quad>>;
  /** Chiefly `autoFit` sizes. Feeds §8.2's expansion without a round trip. */
  computed: Readonly<Record<string, ConcreteValue>>;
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
  /**
   * §8.2's fallback, for a path layout never computed.
   *
   * Takes the document rather than only the path: this session holds no scene,
   * and giving it one so the argument could be dropped would make it a second
   * place the document lives. Rejects where the path has no expandable value —
   * `expand_at` produces one answer or none, and a drag about to start cannot
   * proceed on a partial one.
   */
  expandAt(sceneJson: string, path: string): Promise<Expanded>;
  /**
   * Everything the document can be asked without pixels, for text that is not
   * the document yet. A buffer that will not parse comes back as diagnostics
   * describing why, not as a rejection.
   */
  validate(sceneJson: string): Promise<Diagnostic[]>;
  /** The bundled starting points, for the gallery (§12, Phase 7). */
  templates(): Promise<TemplateInfo[]>;
  /**
   * One template wired to this project's screenshots.
   *
   * Takes the current document because §8.5 says locked properties survive a
   * template swap — the renderer carries their values across and reports the
   * ones whose paths the new document has no room for.
   */
  applyTemplate(
    id: string,
    screenshots: string[],
    currentSceneJson: string | null,
  ): Promise<AppliedTemplate>;
  /** A palette proposed from a screenshot the worker already holds. */
  suggestPalette(asset: string): Promise<PaletteSuggestion>;
  /** A small PNG of one frame of an arbitrary document — the gallery's cards. */
  renderThumbnail(
    sceneJson: string,
    device: string,
    locale: string,
    frame: number,
  ): Promise<Uint8Array>;
  onDiagnostics(listener: (items: Diagnostic[]) => void): Unsubscribe;
  /** Bounds and computed values, off every preview that finishes. */
  onPreviewMeta(listener: (meta: PreviewMeta) => void): Unsubscribe;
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

/** Why every request from here on fails. One string, so callers can match it. */
const STOPPED = 'the preview worker stopped';

class WorkerRenderSession implements RenderSession {
  #seq = 0;
  /** Set once the worker is gone. Nothing is sent to it afterwards. */
  #stopped = false;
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
  readonly #previewMetaListeners = new Set<(meta: PreviewMeta) => void>();
  readonly #awaitingExport = new Map<number, PendingExport>();
  /**
   * Question-shaped requests — `expandAt` and `validate` — waiting for their
   * answer, by sequence number. Separate from `#awaitingExport` because an
   * export resolves with bytes and these resolve with the message itself.
   */
  readonly #awaitingAnswer = new Map<number, PendingAnswer>();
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
    if (this.#stopped) {
      // Nothing would ever paint it, and the in-flight slot it claimed would
      // never be released — so every later request would pile up as `#pending`
      // behind a call that cannot finish.
      return;
    }
    const next: PreviewRequest = { ...request, seq: ++this.#seq };

    if (this.#inFlight !== undefined) {
      // Replaces whatever was waiting — queueing instead is how a drag falls
      // further and further behind the pointer. The *frames* are merged rather
      // than replaced, though: "latest wins" is about the newest scene, not
      // about forgetting what still needs repainting. The caller cleared its
      // dirty set when it asked, so a frame dropped here is never asked for
      // again and simply stays blank for the rest of the session.
      this.#pending = {
        ...next,
        frames: union(this.#pending?.frames, next.frames),
        // The surfaces have to come along with the frames. A merged request
        // that asks for a frame the newest caller did not list a surface for
        // is a `unknown-surface` host error, and the whole request fails.
        surfaces: surfacesFor(this.#pending?.surfaces, next.surfaces),
      };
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
          // The sequential path exports one frame at a time; the review page is
          // a property of a whole run, which the pool owns.
          contact_sheet: false,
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

  async expandAt(sceneJson: string, path: string): Promise<Expanded> {
    const answer = await this.#ask('expanded', (seq) => ({
      t: 'expandAt',
      seq,
      scene_json: sceneJson,
      path,
    }));

    return { value: answer.value, provenance: answer.provenance };
  }

  async validate(sceneJson: string): Promise<Diagnostic[]> {
    const answer = await this.#ask('validated', (seq) => ({
      t: 'validate',
      seq,
      scene_json: sceneJson,
    }));

    return answer.diagnostics;
  }

  async templates(): Promise<TemplateInfo[]> {
    const answer = await this.#ask('templatesListed', (seq) => ({ t: 'templates', seq }));

    return answer.items;
  }

  async applyTemplate(
    id: string,
    screenshots: string[],
    currentSceneJson: string | null,
  ): Promise<AppliedTemplate> {
    const answer = await this.#ask('templateApplied', (seq) => ({
      t: 'applyTemplate',
      seq,
      id,
      screenshots,
      current_scene_json: currentSceneJson,
    }));

    return {
      sceneJson: answer.scene_json,
      locksKept: answer.locks_kept,
      locksDropped: answer.locks_dropped,
    };
  }

  /**
   * A small PNG of one frame of an arbitrary document — what the gallery shows.
   *
   * The document is a parameter because a gallery previews a template *before*
   * it is committed: rendering the editor's own scene would show what the user
   * already has. The bytes are the review page's own thumbnail, so the gallery
   * and the contact sheet reduce a frame the same way rather than twice.
   *
   * Rejects where the render produced nothing, which is a template that cannot
   * be drawn — a picker must not offer a card it cannot fill.
   */
  async renderThumbnail(
    sceneJson: string,
    device: string,
    locale: string,
    frame: number,
  ): Promise<Uint8Array> {
    const exported = await this.#exportFrame({
      scene_json: sceneJson,
      device,
      locale,
      frame,
      seq: ++this.#seq,
      contact_sheet: true,
    });

    if (!exported.thumbnail) {
      throw new Error(`frame ${frame} produced no thumbnail`);
    }
    return Uint8Array.from(exported.thumbnail);
  }

  async suggestPalette(asset: string): Promise<PaletteSuggestion> {
    const answer = await this.#ask('paletteSuggested', (seq) => ({
      t: 'suggestPalette',
      seq,
      asset,
    }));

    return answer.suggestion;
  }

  onDiagnostics(listener: (items: Diagnostic[]) => void): Unsubscribe {
    this.#diagnosticListeners.add(listener);
    return () => this.#diagnosticListeners.delete(listener);
  }

  onPreviewMeta(listener: (meta: PreviewMeta) => void): Unsubscribe {
    this.#previewMetaListeners.add(listener);
    return () => this.#previewMetaListeners.delete(listener);
  }

  onHostError(listener: (error: HostError) => void): Unsubscribe {
    this.#hostErrorListeners.add(listener);
    return () => this.#hostErrorListeners.delete(listener);
  }

  dispose(): void {
    this.#pending = undefined;
    this.#diagnosticListeners.clear();
    this.#hostErrorListeners.clear();
    this.#previewMetaListeners.clear();
    this.#abandon();
    this.#exportDiagnostics.clear();
    this.worker.terminate();
  }

  #send(request: PreviewRequest): void {
    this.#inFlight = request.seq;
    this.worker.postMessage({ t: 'renderPreview', req: request });
  }

  /**
   * Sends one question and waits for the message that answers it.
   *
   * Deliberately outside the preview coalescing: a superseded preview is stale
   * pixels nobody wants, but a superseded question is a caller left waiting
   * forever. These queue in the worker behind whatever it is painting, which is
   * why neither of them is on a hot path.
   */
  #ask<T extends FromWorker['t']>(
    expected: T,
    compose: (seq: number) => ToWorker,
  ): Promise<Extract<FromWorker, { t: T }>> {
    if (this.#stopped) {
      return Promise.reject(new Error(STOPPED));
    }
    const seq = ++this.#seq;

    return new Promise((resolve, reject) => {
      this.#awaitingAnswer.set(seq, {
        resolve: (message) => {
          if (message.t !== expected) {
            reject(new Error(`request ${seq} expected ${expected} and got ${message.t}`));
            return;
          }
          resolve(message as Extract<FromWorker, { t: T }>);
        },
        reject,
      });
      this.worker.postMessage(compose(seq));
    });
  }

  #exportFrame(request: ExportRequest): Promise<ExportedFrame> {
    if (this.#stopped) {
      return Promise.reject(new Error(STOPPED));
    }

    return new Promise((resolve, reject) => {
      this.#awaitingExport.set(request.seq, { resolve, reject });
      this.worker.postMessage({ t: 'renderExport', req: request });
    });
  }

  /**
   * The worker died, or was disposed of. Nothing it held will ever answer, so
   * everything waiting on it is failed rather than left to wait forever — an
   * export loop with no way out reports neither success nor failure, which is
   * the worst of both.
   *
   * The flag matters as much as the loop. Failing what is outstanding empties
   * the room; it does not lock the door, and every caller *after* this point
   * would otherwise post into a worker that is gone and wait forever. A drag
   * that never starts, with nothing on screen to say why.
   */
  #abandon(): void {
    this.#stopped = true;

    for (const seq of [...this.#awaitingExport.keys()]) {
      this.#failExport(seq, STOPPED);
    }
    for (const seq of [...this.#awaitingAnswer.keys()]) {
      this.#failAnswer(seq, STOPPED);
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
        // Announced for every response, superseded or not. The worker answers
        // in the order it was asked, so the last one to arrive is the newest —
        // and a superseded response still describes a layout that existed.
        this.#publish({
          bounds: message.bounds,
          outlines: message.outlines,
          computed: message.computed,
        });
        this.#settle(message.seq);
        return;

      case 'exportPng':
        this.#finishExport(message.seq, {
          slug: message.slug,
          png: message.png,
          thumbnail: message.thumbnail,
        });
        return;

      case 'expanded':
      case 'validated':
      case 'templatesListed':
      case 'templateApplied':
      case 'paletteSuggested':
        this.#answer(message.seq, message);
        return;

      case 'hostError':
        // Reported *and* ended. Without the report a failed upload is a frame
        // that quietly never appears; without ending the request, every later
        // preview stalls behind a call that already failed.
        for (const listener of this.#hostErrorListeners) {
          listener({ kind: message.kind, message: message.message });
        }
        this.#failExport(message.seq, `${message.kind}: ${message.message}`);
        this.#failAnswer(message.seq, `${message.kind}: ${message.message}`);
        this.#settle(message.seq);
        return;
    }
  }

  #answer(seq: number, message: FromWorker): void {
    const waiting = this.#awaitingAnswer.get(seq);
    if (!waiting) {
      return;
    }

    this.#awaitingAnswer.delete(seq);
    waiting.resolve(message);
  }

  #failAnswer(seq: number, reason: string): void {
    const waiting = this.#awaitingAnswer.get(seq);
    if (!waiting) {
      return;
    }

    this.#awaitingAnswer.delete(seq);
    waiting.reject(new Error(`request ${seq} failed: ${reason}`));
  }

  #finishExport(
    seq: number,
    produced: { slug: string; png: ArrayBuffer; thumbnail: number[] | undefined },
  ): void {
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

  #publish(meta: PreviewMeta): void {
    for (const listener of this.#previewMetaListeners) {
      listener(meta);
    }
  }
}

interface ExportedFrame {
  slug: string;
  png: ArrayBuffer;
  /** Present only when the request asked for one. */
  thumbnail: number[] | undefined;
  diagnostics: Diagnostic[];
}

interface PendingExport {
  resolve: (frame: ExportedFrame) => void;
  reject: (error: Error) => void;
}

/**
 * Frames from a superseded request and its replacement, in painting order.
 *
 * Numeric, because the default comparator is lexicographic and frame 10 would
 * repaint between 1 and 2.
 */
function union(previous: readonly number[] | undefined, next: readonly number[]): number[] {
  return [...new Set([...(previous ?? []), ...next])].sort((left, right) => left - right);
}

/**
 * Frame→surface pairs from a superseded request and its replacement.
 *
 * The newest wins where both name a frame: a slot that remounted arrives under
 * a new surface id, and the older pairing points at one the worker has already
 * released.
 */
function surfacesFor(
  previous: readonly [number, number][] | undefined,
  next: readonly [number, number][],
): [number, number][] {
  const merged = new Map<number, number>([...(previous ?? []), ...next]);
  return [...merged].sort(([left], [right]) => left - right);
}

interface PendingAnswer {
  resolve: (message: FromWorker) => void;
  reject: (error: Error) => void;
}
