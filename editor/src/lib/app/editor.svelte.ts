/**
 * What the shell is looking at, and every mutation that changes it.
 *
 * The Svelte components below this are presentation: they read these fields and
 * call these methods. Keeping the wiring here rather than in markup is what
 * lets the interesting parts — the boot order, the dirty-frame accumulation,
 * the conflict rules — be tested without a browser.
 *
 * It derives nothing about the document. Frame indices, dirty sets and surface
 * ids are its own bookkeeping; anything about what a scene *means* crosses into
 * WASM through the render session.
 */

import { createCanvasInteraction } from '../canvas';
import type { CanvasInteraction } from '../canvas';
import { createEditModel, createPaletteAction, defaultSource } from '../edit';
import type { EditModel, EditState, InvalidationReason, PaletteAction } from '../edit';
import { createGallery } from '../gallery';
import type { Gallery, GalleryCard, PreparedTemplate } from '../gallery';
import type { PaletteSuggestion } from '../render';
import { frameOf as frameOfPointer } from '../pointer';
import type { ProjectBridge, ProjectInfo, SceneChanged } from '../bridge';
import type { Diagnostic, DeviceSpec, Quad, Rect, Scene } from '../scene/generated';
import type { Autosave, SceneStore } from '../scene';
import { startAutosave } from '../scene';
import { collectUploads, createExportPool } from '../render';
import type {
  ExportAllRequest,
  ExportPool,
  ExportProgress,
  ExportSummary,
  HostError,
  RenderSession,
} from '../render';

/** §3.2's preview scale. An export is 1× and goes through `exportAll`. */
export const PREVIEW_SCALE = 0.25;

/** What a project renders when it declares no locales. Mirrors the CLI. */
const DEFAULT_LOCALE = 'en-US';

/** How many host errors are kept. See `#raise`. */
const HOST_ERROR_LIMIT = 50;

export interface Conflict {
  theirs: Scene;
  revision: string;
}

export interface EditorParts {
  project: ProjectInfo;
  store: SceneStore;
  bridge: ProjectBridge;
  session: RenderSession;
  /**
   * How an export gets its pool. Injected so the editor is testable without
   * spawning real workers — one is created per export and terminated with it,
   * because N warmed WASM instances are not something to hold idle between
   * one export and the next.
   */
  createPool?: () => ExportPool;
}

export class Editor {
  scene = $state<Scene>({ version: 1, frames: [] });
  diagnostics = $state<Diagnostic[]>([]);
  hostErrors = $state<HostError[]>([]);
  /** Set when the document on disk and the document here have diverged. */
  conflict = $state<Conflict | undefined>(undefined);
  exporting = $state<ExportProgress | undefined>(undefined);
  /**
   * Announced when the undo stack was thrown away, and why. Flow Q: the
   * document was replaced from outside it, so every inverse on it refers to a
   * document that no longer exists.
   *
   * Cleared by `dismissHistoryLost`, and by the next edit — the notice is about
   * one event, and one that stayed on screen for the rest of the session would
   * stop being read long before it stopped being true.
   */
  historyLost = $state<InvalidationReason | undefined>(undefined);
  /**
   * The Edit Model's state, mirrored into a rune so the rail re-renders when
   * the selection or the stack moves. The model itself is plain TypeScript —
   * it is testable without a browser precisely because it is not reactive.
   */
  /** Mirrored so the overlay redraws when a preview republishes them. */
  bounds = $state<Readonly<Record<string, Rect>>>({});
  /** The same, for the elements a rectangle cannot describe. Usually empty. */
  outlines = $state<Readonly<Record<string, Quad>>>({});
  editState = $state<EditState>({
    selection: new Set(),
    canUndo: false,
    canRedo: false,
    dragging: null,
  });
  /** What the last export wrote, and what it complained about while writing. */
  lastExport = $state<ExportSummary | undefined>(undefined);
  saving = $state(false);
  device = $state<string>('');

  readonly project: ProjectInfo;
  readonly #store: SceneStore;
  readonly #bridge: ProjectBridge;
  readonly #session: RenderSession;
  readonly #createPool: () => ExportPool;
  readonly #autosave: Autosave;
  /** The single funnel. Every mutation from every surface goes through it. */
  readonly edit: EditModel;
  /** Hit-testing, handles and snapping, over the bounds each preview publishes. */
  readonly canvas: CanvasInteraction;
  /** Named starting points, previewed on this project's own screenshots. */
  readonly gallery: Gallery;
  /** Theming the set from the screenshot it sells. */
  readonly palette: PaletteAction;
  readonly #unsubscribe: (() => void)[] = [];

  /** Surface ids handed out so far, and which frame each canvas shows. */
  #nextSurface = 0;
  readonly #surfaces = new Map<number, number>();
  /** Frames changed since the last preview request. */
  #dirty = new Set<number>();

  constructor(parts: EditorParts) {
    this.project = parts.project;
    this.#store = parts.store;
    this.#bridge = parts.bridge;
    this.#session = parts.session;
    this.#createPool =
      parts.createPool ??
      (() =>
        createExportPool(parts.bridge, { largestFrame: largestFrame(parts.project) }));
    this.scene = parts.store.scene as Scene;
    this.device = openingDevice(this.scene, parts.project);

    this.edit = createEditModel({
      store: parts.store,
      session: parts.session,
      onHistoryInvalidated: (reason) => {
        this.historyLost = reason;
      },
    });

    this.canvas = createCanvasInteraction(this.edit);

    this.gallery = createGallery(parts.session, {
      // Read off the document each time rather than captured once: a gallery
      // opened after a screenshot is dropped has to preview the set that
      // exists now, not the one that did at boot.
      screenshots: () => this.#screenshots(),
      currentSceneJson: () => JSON.stringify(this.scene),
      device: () => this.device,
      locale: () => this.locale,
    });

    this.palette = createPaletteAction(parts.session, this.edit);

    this.#autosave = startAutosave(parts.store, (scene, revision) => this.#save(scene, revision), {
      onError: (error) => this.#report(error),
    });

    this.#unsubscribe.push(
      parts.store.subscribe((scene, dirtyFrames) => {
        this.scene = scene as Scene;
        for (const frame of dirtyFrames) {
          this.#dirty.add(frame);
        }
        this.requestPreview();
      }),
      parts.session.onDiagnostics((items) => {
        this.diagnostics = items;
      }),
      parts.session.onHostError((error) => this.#raise(error)),
      // Bounds ride back on every finished preview, so the overlay is never
      // hit-testing against a layout older than the pixels underneath it.
      parts.session.onPreviewMeta((meta) => {
        this.canvas.setBounds(meta.bounds);
        this.canvas.setOutlines(meta.outlines);
        this.bounds = meta.bounds;
        this.outlines = meta.outlines;
      }),
      this.edit.subscribe((state) => {
        this.editState = state;
        // The stack has something in it again, so the notice about losing the
        // last one has said what it had to say.
        if (state.canUndo) {
          this.historyLost = undefined;
        }
      }),
      parts.bridge.watchScene((change) => this.#adopt(change)),
    );
  }

  get frameCount(): number {
    return this.scene.frames.length;
  }

  /** Every screenshot the document names, in filmstrip order. */
  #screenshots(): string[] {
    return this.scene.frames
      .map((frame) => frame.device?.source)
      .filter((source): source is string => typeof source === 'string' && source.length > 0);
  }

  /** The cards the gallery shows. Rendering them is why this is awaited. */
  galleryCards(): Promise<readonly GalleryCard[]> {
    return this.gallery.cards();
  }

  /**
   * Applies a template as **one** undoable command.
   *
   * `replaceDocument` rather than a write per path: the swap replaces the whole
   * document, and §2.6's rule is that it lands on the same stack as dragging a
   * slider — one entry, one undo.
   */
  async applyTemplate(id: string): Promise<PreparedTemplate> {
    const prepared = await this.gallery.prepare(id);
    const scene = JSON.parse(prepared.sceneJson) as Scene;

    this.edit.apply({ t: 'replaceDocument', scene });
    return prepared;
  }

  /**
   * Proposes a palette from a screenshot, without writing anything.
   *
   * `null` where no frame names a screenshot yet — reported by the caller
   * rather than guessed at, since there is nothing to read a palette from.
   */
  suggestPalette(assetPath?: string): Promise<PaletteSuggestion> | null {
    const source = assetPath ?? defaultSource(this.edit);
    return source === null ? null : this.palette.suggest(source);
  }

  get locale(): string {
    return this.scene.output?.locales?.[0] ?? DEFAULT_LOCALE;
  }

  get deviceSpec(): DeviceSpec | undefined {
    return this.project.devices.find((spec) => spec.id === this.device);
  }

  /** Diagnostics that name a frame, grouped for the filmstrip's badges. */
  complaintsFor(frame: number): Diagnostic[] {
    return this.diagnostics.filter((item) => frameOf(item) === frame);
  }

  /**
   * A frame's canvas has appeared. Gives it a surface and paints it.
   *
   * Called per slot rather than once for all of them because frames are added
   * and removed while the editor runs, and `transferControlToOffscreen` works
   * once per element — a slot that appears later cannot borrow an older
   * surface.
   *
   * **Idempotent, and it has to be.** Its caller is a component effect, and an
   * effect re-runs for reasons its author did not enumerate. Handing the same
   * canvas over twice is not a wasted repeat: the second `width` write and the
   * second transfer both throw `InvalidStateError`, and the frame stops
   * painting for the rest of the session.
   */
  attach(frame: number, canvas: HTMLCanvasElement): void {
    if (this.#surfaces.has(frame)) {
      return;
    }

    const surfaceId = this.#nextSurface++;
    this.#surfaces.set(frame, surfaceId);

    const size = this.previewSize();
    canvas.width = size.w;
    canvas.height = size.h;

    this.#session.registerSurfaces([{ surfaceId, frame, canvas }]);
    this.#dirty.add(frame);
    this.requestPreview();
  }

  /**
   * The slot is gone. The worker is told, because nothing else would ever free
   * the canvas it was given — every remount arrives as a new element under a
   * new id, so forgetting locally would leave the old one held for the life of
   * the worker.
   */
  detach(frame: number): void {
    const surfaceId = this.#surfaces.get(frame);
    if (surfaceId === undefined) {
      return;
    }

    this.#surfaces.delete(frame);
    this.#session.releaseSurface(surfaceId);
  }

  /** The pixel size of one preview surface, for the current device class. */
  previewSize(): { w: number; h: number } {
    const screen = this.deviceSpec?.screen;
    return screen
      ? { w: Math.round(screen.w * PREVIEW_SCALE), h: Math.round(screen.h * PREVIEW_SCALE) }
      : { w: 0, h: 0 };
  }

  /** Repaints whatever has changed. Coalescing is the session's job. */
  requestPreview(): void {
    // Numerically: the default comparator is lexicographic, and frame 10 would
    // repaint between 1 and 2.
    const frames = [...this.#dirty]
      .filter((frame) => this.#surfaces.has(frame))
      .sort((a, b) => a - b);
    if (frames.length === 0 || !this.device) {
      return;
    }
    this.#dirty = new Set();

    this.#session.requestPreview({
      scene_json: JSON.stringify(this.scene),
      scale: PREVIEW_SCALE,
      frames,
      device: this.device,
      locale: this.locale,
      surfaces: frames.map((frame) => [frame, this.#surfaces.get(frame)!] as [number, number]),
    });
  }

  /**
   * Flow J. The file lands on the server *before* the document mentions it, so
   * `scene.json` on disk never points at something absent — autosave can fire
   * at any moment after the reference is set.
   */
  async dropOnFrame(frame: number, file: File): Promise<void> {
    const bytes = await file.arrayBuffer();
    const path = `shots/${this.locale}/${file.name}`;

    try {
      const entry = await this.#bridge.postAsset(path, bytes.slice(0));
      this.#session.putAsset(entry, bytes);
      this.#store.setFrameSource(frame, entry.path);
    } catch (error) {
      this.#report(error);
    }
  }

  dismissHistoryLost(): void {
    this.historyLost = undefined;
  }

  reorderFrames(from: number, to: number): void {
    this.#store.reorderFrames(from, to);
  }

  duplicateFrame(frame: number): void {
    this.#store.duplicateFrame(frame);
  }

  deleteFrame(frame: number): void {
    this.#store.deleteFrame(frame);
  }

  changeDevice(device: string): void {
    this.device = device;
    const size = this.previewSize();
    for (const [frame, surfaceId] of this.#surfaces) {
      this.#session.resizeSurface(surfaceId, size.w, size.h);
      this.#dirty.add(frame);
    }
    this.requestPreview();
  }

  /**
   * Everything the document can be asked without pixels, for text that is not
   * the document yet — the drawer's gutter.
   */
  validateText(text: string): Promise<Diagnostic[]> {
    return this.#session.validate(text);
  }

  /**
   * Capability 5: compliant PNGs, from the browser, for every device — and
   * since Phase 5, for every **locale** the document declares (§11).
   *
   * Across the pool (§3.3) rather than one frame at a time. The pool is warmed
   * once and reused for each locale's matrix: warming is the expensive step,
   * and the faces and screenshots a worker holds do not change between them.
   */
  async exportAll(): Promise<void> {
    const devices = this.scene.output?.devices ?? [this.device];
    const locales = this.scene.output?.locales ?? [this.locale];
    const perLocale = devices.length * this.frameCount;
    const total = locales.length * perLocale;
    this.exporting = { device: devices[0] ?? '', frame: 0, total };
    this.lastExport = undefined;

    const pool = this.#createPool();
    try {
      const exportOne = await this.#exporter(pool, locales);

      const diagnostics: Diagnostic[] = [];
      let written = 0;
      let done = 0;
      for (const locale of locales) {
        const summary = await exportOne(
          {
            sceneJson: JSON.stringify(this.scene),
            locale,
            devices,
            frameCount: this.frameCount,
          },
          // Counted across the whole export rather than per locale: a bar that
          // restarts three times is not progress.
          (progress) => {
            this.exporting = { device: progress.device, frame: done + progress.frame, total };
          },
        );
        diagnostics.push(...summary.diagnostics);
        written += summary.written;
        done += perLocale;
      }

      // Kept apart from `diagnostics` rather than assigned over it: that field
      // is the running preview's, and the next repaint — one caption edit away
      // — would replace the report on the set that was just written.
      this.lastExport = { written, diagnostics };
    } catch (error) {
      // Carrying the sizing: an export that failed for want of memory looks
      // exactly like one that failed for any other reason, and "6 workers, ~310
      // MiB each, device memory assumed" is the line that tells them apart.
      this.#raise({ kind: 'export', message: `${describe(error)}${poolNote(pool)}` });
    } finally {
      // Also the disposal. N instances holding a full font set is not something
      // to keep alive between one export and the next.
      pool.cancel();
      this.exporting = undefined;
    }
  }

  /** The conflict prompt's two answers. Phase 2 has no undo, so both are
   * explicit rather than one of them happening quietly. */
  keepTheirs(): void {
    const conflict = this.conflict;
    if (!conflict) {
      return;
    }
    this.#store.adopt(conflict.theirs, conflict.revision);
    this.edit.invalidateHistory('conflict-resolved');
    this.conflict = undefined;
  }

  async keepMine(): Promise<void> {
    const conflict = this.conflict;
    if (!conflict) {
      return;
    }
    this.conflict = undefined;
    // Saved against *their* revision: this is a deliberate overwrite, and the
    // server would refuse anything else.
    await this.#save(this.scene, conflict.revision);
  }

  dispose(): void {
    this.edit.dispose();
    this.#autosave.stop();
    for (const stop of this.#unsubscribe) {
      stop();
    }
    this.#session.dispose();
  }

  async #save(scene: Readonly<Scene>, revision: string): Promise<void> {
    this.saving = true;
    try {
      const result = await this.#bridge.putScene(scene as Scene, revision);
      if (result.kind === 'conflict') {
        this.conflict = { theirs: result.theirs, revision: result.revision };
        return;
      }
      this.#store.markSaved(result.revision);
    } finally {
      this.saving = false;
    }
  }

  /**
   * Flow K's other half. A document changed underneath an editor with no
   * unsaved work is adopted silently; one with unsaved work is a conflict,
   * because Phase 2 has no undo and discarding either side is unrecoverable.
   */
  #adopt(change: SceneChanged): void {
    const theirs = parseScene(change.body);
    if (!theirs) {
      return;
    }

    if (this.#store.dirty) {
      this.conflict = { theirs, revision: change.revision };
      return;
    }

    this.#store.adopt(theirs, change.revision);
    this.edit.invalidateHistory('external-adopt');
  }

  /**
   * The pool, or the sequential path when the pool cannot be had.
   *
   * §3.3's pool is the fast path, not the only one. A browser that refuses a
   * module `Worker` — a policy that blocks them, an environment without them —
   * still has the preview session, and Phase 2's one-frame-at-a-time export
   * stays in the codebase for exactly this. The fallback is announced rather
   * than silent: an export that quietly takes eight times as long is a bug
   * report nobody can write.
   */
  async #exporter(pool: ExportPool, locales: string[]): Promise<Exporter> {
    try {
      await pool.warm(await collectUploads(this.#bridge, this.project.font_index, locales));
      return (request, onProgress) => pool.run(request, onProgress);
    } catch (error) {
      this.#raise({
        kind: 'export-pool',
        message: `${describe(error)} — exporting one frame at a time instead`,
      });
      return (request, onProgress) => this.#session.exportAll(request, onProgress);
    }
  }

  #report(error: unknown): void {
    this.#raise({ kind: 'editor', message: describe(error) });
  }

  /**
   * Newest last, oldest dropped. A worker that fails on every repaint would
   * otherwise grow this list for as long as the session lives, and the panel
   * only ever shows the end of it.
   */
  #raise(error: HostError): void {
    this.hostErrors = [...this.hostErrors, error].slice(-HOST_ERROR_LIMIT);
  }
}

/**
 * One locale's matrix, however it is being rendered.
 *
 * The pool and the sequential session take the same request and answer with the
 * same summary — which is what makes the fallback a substitution rather than a
 * second export path with its own rules.
 */
type Exporter = (
  request: ExportAllRequest,
  onProgress: (progress: ExportProgress) => void,
) => Promise<ExportSummary>;

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * What the pool decided, in a form a bug report can carry.
 *
 * `perWorker` is exact and `measured` says whether the machine's memory was
 * reported or assumed — which is the difference between "this build sized it
 * wrong" and "this browser would not say".
 */
function poolNote(pool: ExportPool): string {
  const sizing = pool.sizing;
  // No workers means no pool ran — the sequential fallback did, and a note
  // about a pool would describe something that never existed.
  if (!sizing || sizing.workers === 0) {
    return '';
  }
  const mib = Math.round(sizing.perWorker / (1024 * 1024));
  const memory = sizing.measured ? 'reported' : 'assumed';
  const chosen = sizing.automatic ? `device memory ${memory}` : 'count set by hand';
  return ` (${sizing.workers} workers, ~${mib} MiB each, ${chosen})`;
}

/**
 * The biggest frame any export from this project will rasterize.
 *
 * The pool sizes its scratch allowance against it, and the catalog is where
 * device dimensions live — a copy of the largest one in the pool would go stale
 * on the next iPad.
 */
function largestFrame(project: ProjectInfo): { w: number; h: number } | undefined {
  return project.devices.reduce<{ w: number; h: number } | undefined>(
    (largest, spec) =>
      !largest || spec.screen.w * spec.screen.h > largest.w * largest.h
        ? spec.screen
        : largest,
    // A catalog with nothing in it leaves the pool on its own assumption rather
    // than sizing its scratch against a zero-pixel frame.
    undefined,
  );
}

/**
 * The device class to open on.
 *
 * The document's first, not the catalog's: a project targeting `iphone-6.9`
 * that opens showing an iPad is previewing a device it does not export, and the
 * frames are the wrong shape from the first paint. The catalog's first is the
 * fallback for a document that names a device this build does not know.
 */
function openingDevice(scene: Scene, project: ProjectInfo): string {
  const wanted = scene.output?.devices?.[0];
  const known = (id: string | undefined) => project.devices.some((spec) => spec.id === id);

  return (known(wanted) ? wanted : project.devices[0]?.id) ?? '';
}

/**
 * The frame a diagnostic names, from its JSON Pointer.
 *
 * Reading an index out of a pointer is navigation, not derivation — it says
 * nothing about what the document means, only about where in it the renderer
 * was looking. The reading itself belongs to `pointer.ts`, which the store
 * writes through: two regexes for one question drift, and the one that is
 * wrong is whichever nobody is looking at.
 */
export function frameOf(diagnostic: Diagnostic): number | undefined {
  return frameOfPointer(diagnostic.path);
}

/**
 * A watched file is briefly invalid while an editor writes it. The server
 * already retries a failed parse before broadcasting, so this is the second
 * guard rather than the first — and dropping an unreadable frame is better
 * than replacing a good document with nothing.
 *
 * The shape check is not belt-and-braces. The watcher validates the bytes as
 * `serde_json::Value` — *any* well-formed JSON — because a file bridge must
 * round-trip documents it does not understand. So `{}` from a half-finished
 * hand edit is broadcast, and without this it would be adopted as a scene with
 * no `frames`, which is a `TypeError` in every view that iterates them.
 *
 * Deliberately shallow: what a scene *means* is the renderer's to say, and it
 * says so as diagnostics. This only asks whether the views below can read it.
 */
function parseScene(body: string): Scene | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(body);
  } catch {
    return undefined;
  }

  const scene = parsed as Partial<Scene> | null;
  return typeof scene === 'object' && scene !== null && Array.isArray(scene.frames)
    ? (scene as Scene)
    : undefined;
}
