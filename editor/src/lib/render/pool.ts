/**
 * §3.3's export pool: N independent WASM instances, one whole frame each.
 *
 * Phase 2 built the sequential export deliberately so that this had something
 * to parallelize. Nothing about a frame's *content* changes here — the same
 * `renderExport` message, the same `encode::png` bytes, the same worker module.
 * What changes is how many of them are in flight.
 *
 * Three properties it owns:
 *
 * * **The preview worker is never in the pool.** §3.3 keeps it dedicated so a
 *   slider drag never queues behind bulk work. These are its own instances,
 *   spawned for the export and terminated with it, and they are never given a
 *   surface — an export frame is bytes, not pixels on a canvas.
 * * **Results are placed by the target they carry, not by arrival.** N workers
 *   finish out of order by construction. Byte-identical output (constraint #3)
 *   is free rather than tested for: every frame is an independent deterministic
 *   render with no cross-frame state, and the seeded PRNG travels inside the
 *   ops.
 * * **N copies of everything.** N instances means N memories, so every font and
 *   every screenshot is uploaded once *per worker*. §3.3 priced this at a few
 *   hundred megabytes for a full CJK set and accepted it; `MAX_WORKERS` is the
 *   lever that keeps it bounded.
 */

import type { FontFaceEntry, OutputTarget, ProjectBridge } from '../bridge';
import type { Diagnostic } from '../scene/generated';
import type { ContactEntry, ToWorker, FromWorker } from './protocol';
import type {
  ExportAllRequest,
  ExportProgress,
  ExportSummary,
  WorkerLike,
} from './session';

/**
 * The most workers this will ever spawn, whatever the machine reports.
 *
 * Not the memory lever — `DECODED_BUDGET` is. This is here because past a
 * point more instances stop paying for themselves: each one re-uploads and
 * re-parses the whole font set, and the machine still has one disk and one
 * main thread to write the results through.
 */
const MAX_WORKERS = 8;

/** Left for the main thread and the dedicated preview worker. */
const RESERVED_CORES = 1;

/** What `hardwareConcurrency` is assumed to be where it is not reported. */
const ASSUMED_CORES = 2;

/**
 * How much decoded RGBA one worker may retain.
 *
 * A 1320 × 2868 screenshot is 14.4 MiB decoded whatever its PNG compressed to,
 * so this is ~8 of them — an export touches each frame once and moves on, which
 * is the access pattern LRU is free on. Bounding it is what makes the number of
 * workers a calculation rather than a guess: before it, per-worker cost grew
 * with the project and no N was defensible.
 */
const DECODED_BUDGET = 128 * 1024 * 1024;

/**
 * How many frame-sized surfaces a render is assumed to want at once: the frame's
 * own pixmap, plus the offscreens Phase 4's effects composite through.
 *
 * **An allowance, not a bound** — the only soft term in the calculation. A group
 * nests up to 24 deep and each level can take an offscreen, so a pathological
 * document exceeds this. Real ones nest two or three, and the alternative is
 * planning every export around a document nobody writes.
 *
 * Multiplied by the caller's own largest frame rather than by a size written
 * here: the catalog is the one place device dimensions live, and a copy of
 * 2064 × 2752 in this file is a copy that goes stale on the next iPad.
 */
const SURFACES_PER_RENDER = 3;

/** Where a caller says nothing about the frames it is about to render. */
const ASSUMED_FRAME_PX = { w: 2064, h: 2752 };

/**
 * Share of the machine's memory this will plan to use.
 *
 * A quarter, because the tab is not alone on the machine and is not alone in
 * the tab: the main thread and the preview worker already hold a copy of every
 * asset before the pool asks for one.
 */
const MEMORY_SHARE = 0.25;

/**
 * What to assume when `navigator.deviceMemory` says nothing.
 *
 * Firefox and Safari do not implement it, so this is the common case rather
 * than the fallback. Deliberately low: guessing small costs time, and guessing
 * large costs the export.
 */
const ASSUMED_MEMORY_GIB = 4;

/**
 * The messages that load a worker with the state a render needs.
 *
 * Taken out of the protocol rather than described again, so a fifth kind of
 * upload cannot be added to one and forgotten in the other.
 */
export type AssetUpload = Extract<
  ToWorker,
  { t: 'putFont' | 'putAsset' | 'mapAsset' | 'putStrings' }
>;

/**
 * Where one exported frame belongs.
 *
 * Phase 1's `OutputTarget` under the name the design gave it — the same four
 * fields `postExport` already takes, and a second declaration of them is how
 * the two would eventually disagree.
 */
export type ExportTarget = OutputTarget;

/** A frame that finished, before the host has written it. */
export interface ExportResult {
  target: ExportTarget;
  /** Transferred out of the worker, so this buffer is the pool's alone. */
  png: ArrayBuffer;
}

export interface ExportPool {
  /**
   * Spawns the workers and gives each one everything it will need.
   *
   * The uploads are queued ahead of any render in each worker's own message
   * order, so a frame dispatched the instant this resolves still sees them.
   */
  warm(assets: AssetUpload[]): Promise<void>;
  /**
   * Runs one locale's matrix — every device × every frame — across the pool.
   *
   * Results are written as they land, by the target they carry.
   */
  run(
    request: ExportAllRequest,
    onProgress?: (progress: ExportProgress) => void,
  ): Promise<ExportSummary>;
  /**
   * Stops dispatch and terminates. A run in progress resolves with what it
   * managed to write rather than failing — a cancelled export is not an error.
   *
   * Also the pool's disposal: a pool is warmed once and cancelled once.
   */
  cancel(): void;
  /** Workers spawned. Zero until `warm` has been awaited. */
  readonly size: number;
  /**
   * How the size was arrived at. Undefined until `warm` has been awaited.
   *
   * Reported rather than kept private because it is the number a bug report
   * needs: "4 workers, 210 MiB each, device memory assumed" says in one line
   * what would otherwise take a repro.
   */
  readonly sizing: PoolSizing | undefined;
}

export interface ExportPoolOptions {
  /**
   * `'auto'` — the default — sizes the pool from what the uploads actually
   * weigh and what the machine says it has. A number overrides the calculation
   * entirely, because someone who knows their machine beats a rounded power of
   * two. Either way `MAX_WORKERS` and the core count still cap it.
   */
  limit?: number | 'auto';
  /**
   * The largest frame this pool will be asked to render, in pixels.
   *
   * From the caller's device catalog, because that is where device sizes live.
   * Only feeds the scratch allowance — a wrong guess costs accuracy in the
   * sizing, never correctness in a render.
   */
  largestFrame?: { w: number; h: number };
  /**
   * Injected so the pool is testable without a browser, the same seam
   * `createRenderSession` takes its worker through.
   */
  spawn?: () => WorkerLike;
}

/** What the pool spawned, and the arithmetic behind it. */
export interface PoolSizing {
  /**
   * Workers that were actually started — read off the pool after spawning, not
   * the number it set out to create. A count that describes an intention is
   * exactly wrong in the case a report is written about.
   */
  workers: number;
  /** Bytes one worker is expected to hold at its peak. */
  perWorker: number;
  /** What the calculation was allowed to spend. */
  ceiling: number;
  /** True when `navigator.deviceMemory` answered; false when it was assumed. */
  measured: boolean;
  /** False when an explicit `limit` decided the count and the ceiling did not. */
  automatic: boolean;
}

/**
 * The bridge is a constructor argument rather than a `run` parameter because
 * the pool writes what it renders: a summary saying `written: 12` has to have
 * been the thing that wrote them.
 */
export function createExportPool(
  bridge: ProjectBridge,
  options: ExportPoolOptions = {},
): ExportPool {
  return new WorkerExportPool(bridge, options);
}

/**
 * Everything a pool worker needs, fetched once from the server and handed to
 * each worker in turn.
 *
 * The preview worker already holds all of this, and none of it is reachable —
 * a WASM instance's memory is its own. Assets are deduplicated by hash exactly
 * as `ensureAssets` does it, so a screenshot used by four frames crosses once
 * per worker rather than four times.
 */
export async function collectUploads(
  bridge: ProjectBridge,
  faces: FontFaceEntry[],
  locales: string[],
): Promise<AssetUpload[]> {
  const entries = await bridge.listAssets();

  // What to send is decided before anything is fetched, so the fetches can run
  // at once. Sequentially this is one round trip per screenshot at the head of
  // every export, with nothing rendering yet. The order of the result is still
  // the order of the plan — a `mapAsset` must follow the `putAsset` that put
  // the bytes it points at.
  const sent = new Set<string>();
  const plan = entries.map((entry) => {
    const mapped = sent.has(entry.hash);
    sent.add(entry.hash);
    return { entry, mapped };
  });

  const [fonts, tables, assets] = await Promise.all([
    Promise.all(faces.map((face) => bridge.getFontBytes(face.face_id))),
    Promise.all(locales.map((locale) => bridge.getStrings(locale))),
    Promise.all(
      plan.map(({ entry, mapped }) =>
        mapped ? undefined : bridge.getAssetBytes(entry.path),
      ),
    ),
  ]);

  return [
    ...faces.map((face, index) => ({
      t: 'putFont' as const,
      faceId: face.face_id,
      bytes: fonts[index]!,
    })),
    ...locales.map((locale, index) => ({
      t: 'putStrings' as const,
      locale,
      table: tables[index]!,
    })),
    ...plan.map(({ entry, mapped }, index): AssetUpload =>
      mapped
        ? { t: 'mapAsset', path: entry.path, hash: entry.hash }
        : { t: 'putAsset', path: entry.path, hash: entry.hash, bytes: assets[index]! },
    ),
  ];
}

/** One worker and what it is doing. */
interface Slot {
  worker: WorkerLike;
  /** The frame it is rendering, if any. */
  job: Job | undefined;
  /** Terminated, or it terminated itself. Nothing it held will answer. */
  dead: boolean;
  /** Resolved by `ready`, or by death — `warm` must not wait on a corpse. */
  warmed: (() => void) | undefined;
  /** An outstanding `contactSheet` request, settled by the reply or by death. */
  sheet:
    | { seq: number; resolve: (html: string) => void; reject: (error: Error) => void }
    | undefined;
}

interface Job {
  seq: number;
  target: Queued;
  /** What this frame's own render complained about, for the review page. */
  said: Diagnostic[];
}

/** A frame waiting for a worker. `slug` is not known until one has rendered it. */
interface Queued {
  locale: string;
  device: string;
  index: number;
  /** Flow AD: a dead worker's frame returns to the queue exactly once. */
  requeued: boolean;
}

type Outcome =
  | { kind: 'done' }
  | { kind: 'cancelled' }
  | { kind: 'failed'; error: Error };

interface ActiveRun {
  request: ExportAllRequest;
  onProgress: ((progress: ExportProgress) => void) | undefined;
  total: number;
  finished: number;
  written: number;
  diagnostics: Diagnostic[];
  /**
   * Writes in flight. A worker is released the moment its bytes arrive rather
   * than when they land on the server — but the run is not over until they do,
   * or `written` would be a count of writes that were merely started.
   */
  writes: Promise<void>[];
  /** The first write that failed. Reported once, at the end. */
  failure: Error | undefined;
  /**
   * Review-page rows, one per rendered frame.
   *
   * Collected rather than streamed because the page is about the whole run, and
   * frames arrive out of order from N workers — so they are sorted back into
   * the matrix order before the page is built.
   */
  entries: ContactEntry[];
  settle: (outcome: Outcome) => void;
}

class WorkerExportPool implements ExportPool {
  readonly #bridge: ProjectBridge;
  readonly #limit: number | 'auto';
  readonly #largestFrame: { w: number; h: number };
  readonly #spawn: () => WorkerLike;
  readonly #slots: Slot[] = [];
  #uploads: AssetUpload[] = [];
  #sizing: PoolSizing | undefined;
  #queue: Queued[] = [];
  #active: ActiveRun | undefined;
  #seq = 0;

  constructor(bridge: ProjectBridge, options: ExportPoolOptions) {
    this.#bridge = bridge;
    this.#limit = options.limit ?? 'auto';
    this.#largestFrame = options.largestFrame ?? ASSUMED_FRAME_PX;
    this.#spawn = options.spawn ?? exportWorker;
  }

  get size(): number {
    return this.#slots.length;
  }

  get sizing(): PoolSizing | undefined {
    return this.#sizing;
  }

  async warm(assets: AssetUpload[]): Promise<void> {
    if (this.#slots.length > 0) {
      throw new Error('an export pool is warmed once');
    }

    this.#uploads = assets;
    const planned = sizeFor(assets, this.#limit, this.#largestFrame);
    try {
      await Promise.all(Array.from({ length: planned.workers }, () => this.#start()));
    } finally {
      // Read off what exists rather than off what was asked for. `spawn` throws
      // outright in an environment without module workers, and a sizing that
      // still claimed four workers would be reported beside a sequential export.
      this.#sizing = { ...planned, workers: this.#slots.length };
      // Nothing reads them again — `#start` is called from here and nowhere
      // else — and until this line the main thread holds a second copy of every
      // font and screenshot beside the N the workers now have.
      this.#uploads = [];
    }

    if (this.#slots.every((slot) => slot.dead)) {
      throw new Error('no export worker could be started');
    }
  }

  async run(
    request: ExportAllRequest,
    onProgress?: (progress: ExportProgress) => void,
  ): Promise<ExportSummary> {
    if (this.#slots.length === 0) {
      throw new Error('an export pool renders nothing until it is warmed');
    }
    if (this.#active) {
      throw new Error('an export pool runs one matrix at a time');
    }

    this.#queue = matrixFor(request);
    const run: ActiveRun = {
      request,
      onProgress,
      total: this.#queue.length,
      finished: 0,
      written: 0,
      diagnostics: [],
      writes: [],
      failure: undefined,
      entries: [],
      settle: () => {},
    };
    this.#active = run;

    const outcome = await new Promise<Outcome>((settle) => {
      run.settle = settle;
      this.#pump();
    });
    this.#active = undefined;

    // Even a cancelled run waits: the summary reports what was written, and a
    // write that was in flight when dispatch stopped still lands.
    await Promise.all(run.writes);

    if (outcome.kind === 'failed') {
      throw outcome.error;
    }
    if (run.failure) {
      throw run.failure;
    }

    // After the writes, and only for a run that finished: a cancelled export
    // has written part of a set, and a review page over half a matrix would
    // describe a delivery nobody is making.
    if (outcome.kind === 'done' && run.entries.length > 0) {
      await this.#publishContactSheet(run);
    }

    return { written: run.written, diagnostics: run.diagnostics };
  }

  cancel(): void {
    this.#queue = [];
    for (const slot of this.#slots) {
      slot.job = undefined;
      slot.dead = true;
      slot.warmed?.();
      slot.warmed = undefined;
      slot.sheet?.reject(new Error('the export was cancelled'));
      slot.sheet = undefined;
      slot.worker.terminate();
    }
    this.#active?.settle({ kind: 'cancelled' });
  }

  /** Spawns one worker, loads it, and resolves when its module is up. */
  #start(): Promise<void> {
    const worker = this.#spawn();
    const slot: Slot = {
      worker,
      job: undefined,
      dead: false,
      warmed: undefined,
      sheet: undefined,
    };
    this.#slots.push(slot);

    worker.addEventListener('message', (event) => this.#receive(slot, event.data));
    worker.addEventListener('error', () => this.#bury(slot, 'the worker stopped'));

    const ready = new Promise<void>((resolve) => {
      slot.warmed = resolve;
    });

    // Before the uploads, so nothing is ever decoded under the default.
    worker.postMessage({ t: 'setAssetBudget', bytes: DECODED_BUDGET });

    for (const upload of this.#uploads) {
      // Copied, not transferred: the same bytes go to every worker, and a
      // transfer would detach the buffer after the first one.
      worker.postMessage(upload);
    }

    return ready;
  }

  #receive(slot: Slot, message: FromWorker): void {
    switch (message.t) {
      case 'ready':
        slot.warmed?.();
        slot.warmed = undefined;
        return;

      case 'diagnostics':
        if (slot.job?.seq === message.seq) {
          this.#active?.diagnostics.push(...message.items);
          // Also kept against the job: the review page marks a frame by the
          // worst thing said about it, and a diagnostic pooled with every other
          // frame's can no longer say which frame it was about. The CLI keeps
          // the same two views for the same reason.
          slot.job.said.push(...message.items);
        }
        return;

      case 'exportPng': {
        const job = slot.job;
        if (job?.seq !== message.seq) {
          return;
        }
        slot.job = undefined;
        if (message.thumbnail && this.#active) {
          this.#active.entries.push({
            locale: job.target.locale,
            device: job.target.device,
            index: job.target.index,
            caption: message.slug || null,
            declared: message.declared,
            actual: message.actual,
            severity: worst(job.said),
            thumbnail: message.thumbnail,
          });
        }
        this.#complete(job, message.slug, message.png);
        this.#pump();
        return;
      }

      case 'contactSheetBuilt': {
        if (slot.sheet?.seq === message.seq) {
          slot.sheet.resolve(message.html);
          slot.sheet = undefined;
        }
        return;
      }

      case 'hostError': {
        const reason = `${message.kind}: ${message.message}`;
        const job = slot.job;
        if (job?.seq === message.seq) {
          // The request was wrong, not the worker — a retry on another instance
          // fails the same way, so the run ends and says why.
          slot.job = undefined;
          this.#active?.settle({ kind: 'failed', error: new Error(reason) });
          return;
        }
        // Unlabelled, or about a message this worker was loaded with: one of
        // its uploads did not take. It would keep rendering, from a state that
        // is missing a face or a screenshot, and say nothing.
        this.#bury(slot, reason);
        return;
      }

      // A pool worker owns no surface and is never asked a question, so the
      // rest of the protocol cannot reach it.
      default:
        return;
    }
  }

  /**
   * A worker that will not answer again.
   *
   * Its frame goes back to the queue once. A second death on the same frame is
   * not a worker problem — something about that frame is killing instances —
   * so the run ends rather than cycling it through the pool.
   */
  #bury(slot: Slot, reason: string): void {
    if (slot.dead) {
      return;
    }
    slot.dead = true;
    slot.warmed?.();
    slot.warmed = undefined;
    // A worker that dies holding a sheet request takes the promise with it.
    // Nothing else settles this one — the reply can no longer arrive — and an
    // export would hang on its last step with every screenshot already written.
    slot.sheet?.reject(new Error(`the worker building the contact sheet stopped: ${reason}`));
    slot.sheet = undefined;
    slot.worker.terminate();

    const job = slot.job;
    slot.job = undefined;
    if (job && !job.target.requeued) {
      job.target.requeued = true;
      this.#queue.unshift(job.target);
    } else if (job) {
      this.#active?.settle({
        kind: 'failed',
        error: new Error(
          `frame ${job.target.index} of ${job.target.device} stopped two workers: ${reason}`,
        ),
      });
      return;
    }

    this.#pump();
  }

  #complete(job: Job, slug: string, png: ArrayBuffer): void {
    const run = this.#active;
    if (!run) {
      return;
    }

    run.finished += 1;
    if (png.byteLength > 0) {
      this.#write(run, { target: { ...position(job.target), slug }, png });
    }

    // `frame` counts what has finished rather than naming an index: results
    // arrive out of order here, and a number that goes backwards on screen
    // reads as a bug in the export.
    run.onProgress?.({
      device: job.target.device,
      frame: run.finished - 1,
      total: run.total,
    });
  }

  #write(run: ActiveRun, result: ExportResult): void {
    run.writes.push(
      this.#bridge.postExport(result.target, result.png).then(
        () => {
          run.written += 1;
        },
        (error: unknown) => {
          run.failure ??= error instanceof Error ? error : new Error(String(error));
        },
      ),
    );
  }

  /** Fills every idle worker, then decides whether the run is over. */
  #pump(): void {
    const run = this.#active;
    if (!run) {
      return;
    }

    for (const slot of this.#slots) {
      if (slot.dead || slot.job) {
        continue;
      }
      const target = this.#queue.shift();
      if (!target) {
        break;
      }
      this.#dispatch(run, slot, target);
    }

    if (this.#slots.some((slot) => slot.job)) {
      return;
    }
    if (this.#queue.length === 0) {
      run.settle({ kind: 'done' });
      return;
    }
    // Frames left and nothing running: every worker is gone.
    run.settle({
      kind: 'failed',
      error: new Error(
        `every export worker stopped with ${this.#queue.length} frame(s) unrendered`,
      ),
    });
  }

  #dispatch(run: ActiveRun, slot: Slot, target: Queued): void {
    const seq = ++this.#seq;
    slot.job = { seq, target, said: [] };
    slot.worker.postMessage({
      t: 'renderExport',
      req: {
        scene_json: run.request.sceneJson,
        device: target.device,
        locale: target.locale,
        frame: target.index,
        seq,
        contact_sheet: true,
      },
    });
  }

  /**
   * Builds the review page in a worker and writes it beside the screenshots.
   *
   * A failure here is reported as a diagnostic rather than thrown: the frames
   * are already on the server and submittable, and losing an export over a
   * page nobody has opened yet would be the wrong trade — the same rule the
   * CLI applies to its own sheet.
   */
  async #publishContactSheet(run: ActiveRun): Promise<void> {
    const slot = this.#slots.find((candidate) => !candidate.dead);
    if (!slot) {
      return;
    }

    // Matrix order, not arrival order: the page groups by locale and device,
    // and rows that arrived as four workers happened to finish would scatter a
    // set across the page.
    const entries = [...run.entries].sort(
      (left, right) =>
        left.locale.localeCompare(right.locale) ||
        left.device.localeCompare(right.device) ||
        left.index - right.index,
    );

    try {
      const html = await this.#buildContactSheet(slot, entries);
      await this.#bridge.postContactSheet(html);
    } catch (error) {
      run.diagnostics.push(sheetFailed(error));
    }
  }

  #buildContactSheet(slot: Slot, entries: ContactEntry[]): Promise<string> {
    const seq = ++this.#seq;
    return new Promise<string>((resolve, reject) => {
      slot.sheet = { seq, resolve, reject };
      slot.worker.postMessage({ t: 'contactSheet', seq, entries });
    });
  }
}

/**
 * The worst thing said about one frame, or `null` where nothing was.
 *
 * The page marks an errored frame so a person can find it among forty
 * thumbnails; a page that drew every frame as clean would be a preflight that
 * never fails, which is worse than none. The CLI computes the same thing from
 * the same severities.
 */
function worst(said: readonly Diagnostic[]): 'error' | 'warning' | null {
  if (said.some((item) => item.severity === 'error')) {
    return 'error';
  }
  return said.some((item) => item.severity === 'warning') ? 'warning' : null;
}

/**
 * A review page that could not be written.
 *
 * A diagnostic rather than a thrown error: the frames are already on the
 * server and submittable, and losing an export over a page nobody has opened
 * would be the wrong trade. The CLI treats its own the same way.
 */
function sheetFailed(error: unknown): Diagnostic {
  return {
    severity: 'warning',
    path: '',
    code: { code: 'invalid-value' },
    message: `the contact sheet could not be written: ${String(error)}`,
    fix_hint: 'the screenshots themselves were exported',
  } as Diagnostic;
}

/** One locale's whole matrix, in the order the sequential path used. */
function matrixFor(request: ExportAllRequest): Queued[] {
  const targets: Queued[] = [];
  for (const device of request.devices) {
    for (let index = 0; index < request.frameCount; index += 1) {
      targets.push({ locale: request.locale, device, index, requeued: false });
    }
  }
  return targets;
}

function position(target: Queued): Omit<ExportTarget, 'slug'> {
  return { locale: target.locale, device: target.device, index: target.index };
}

/**
 * How many workers to spawn, and the arithmetic behind it.
 *
 * Two halves, and they are not equally trustworthy — which is the thing to keep
 * in mind before tuning either. `perWorker` is **almost exact**: the uploads are
 * in hand and their byte lengths are known, and the decoded budget is what this
 * file will tell each worker. Only `SCRATCH_PER_WORKER` is an allowance, and it
 * is the smallest of the three terms.
 *
 * `ceiling` is a **guess** — `navigator.deviceMemory` is Chromium-only, rounded
 * down to a power of two and capped at 8, and it reports the device's RAM
 * rather than what this tab may have. It is used because every one of those
 * distortions points the same way: it under-reports, so the guess is
 * conservative by construction rather than by luck.
 */
function sizeFor(
  uploads: AssetUpload[],
  limit: number | 'auto',
  largestFrame: { w: number; h: number },
): PoolSizing {
  const reported = deviceMemoryGib();
  const ceiling = (reported ?? ASSUMED_MEMORY_GIB) * 2 ** 30 * MEMORY_SHARE;
  const scratch = largestFrame.w * largestFrame.h * 4 * SURFACES_PER_RENDER;
  const held = uploadBytes(uploads);
  const perWorker = DECODED_BUDGET + scratch + held;

  // Copy zero comes off the top. Every worker gets its own copy of the uploads,
  // and until `warm` returns the main thread is still holding the originals it
  // sent — a term easy to leave out precisely because it belongs to the code
  // doing the arithmetic.
  const affordable =
    limit === 'auto' ? Math.floor((ceiling - held) / perWorker) : limit;
  const workers = Math.max(
    1,
    Math.min(cores() - RESERVED_CORES, affordable, MAX_WORKERS),
  );

  return {
    workers,
    perWorker,
    ceiling,
    measured: reported !== undefined,
    automatic: limit === 'auto',
  };
}

/** What every worker is handed, and therefore holds a copy of. */
function uploadBytes(uploads: AssetUpload[]): number {
  return uploads.reduce(
    (total, upload) => total + ('bytes' in upload ? upload.bytes.byteLength : 0),
    0,
  );
}

/**
 * RAM in GiB, where the browser will say.
 *
 * Chromium only. `undefined` in Firefox and Safari, which is the majority of
 * the cases this will meet — hence a fallback chosen to be safe rather than a
 * fallback chosen to be typical.
 */
function deviceMemoryGib(): number | undefined {
  const reported = (globalThis.navigator as { deviceMemory?: number } | undefined)?.deviceMemory;
  return typeof reported === 'number' && reported > 0 ? reported : undefined;
}

function cores(): number {
  return globalThis.navigator?.hardwareConcurrency ?? ASSUMED_CORES;
}

/**
 * The same module the preview worker runs, with no surfaces registered.
 *
 * An export needs no canvas — `renderExport` answers with PNG bytes — so the
 * one thing separating these instances from the preview's is that nothing ever
 * sends them an `init`.
 */
function exportWorker(): WorkerLike {
  return new Worker(new URL('../../worker/preview.ts', import.meta.url), {
    type: 'module',
  }) as unknown as WorkerLike;
}
