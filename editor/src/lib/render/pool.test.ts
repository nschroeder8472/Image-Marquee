import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { AssetEntry, OutputTarget, ProjectBridge } from '../bridge';
import type { Diagnostic } from '../scene/generated';
import type { FromWorker, ToWorker } from './protocol';
import { collectUploads, createExportPool, type AssetUpload } from './pool';
import type { WorkerLike } from './session';

/** What the fake worker returns for a `contactSheet` request. */
const SHEET_HTML = '<!doctype html><html><body>contact sheet</body></html>';

/**
 * A worker the test drives.
 *
 * Its own rather than the render session's: a pool worker is never given a
 * surface and is never asked a question, so the helpers that matter here are
 * about exports and about dying, and nothing else.
 */
class FakeWorker implements WorkerLike {
  readonly sent: ToWorker[] = [];
  terminated = false;
  #onMessage: ((event: { data: FromWorker }) => void) | undefined;
  #onError: (() => void) | undefined;

  constructor(options: { announcesReady?: boolean } = {}) {
    if (options.announcesReady ?? true) {
      // A microtask, so the pool has attached its listener first — which is
      // also the real order: a module cannot instantiate synchronously.
      queueMicrotask(() => this.answer({ t: 'ready' }));
    }
  }

  postMessage(message: ToWorker): void {
    this.sent.push(message);
    // The real worker answers this one straight away — it is a pure function
    // over rows the pool already holds, with no rendering behind it. Left
    // unanswered here, every finished run would hang on its last step.
    if (message.t === 'contactSheet') {
      queueMicrotask(() =>
        this.answer({ t: 'contactSheetBuilt', seq: message.seq, html: SHEET_HTML }),
      );
    }
  }

  addEventListener(type: 'message', listener: (event: { data: FromWorker }) => void): void;
  addEventListener(type: 'error', listener: () => void): void;
  addEventListener(
    type: 'message' | 'error',
    listener: (event: { data: FromWorker }) => void,
  ): void {
    if (type === 'message') {
      this.#onMessage = listener;
    } else {
      this.#onError = listener as () => void;
    }
  }

  terminate(): void {
    this.terminated = true;
  }

  answer(message: FromWorker): void {
    this.#onMessage?.({ data: message });
  }

  die(): void {
    this.#onError?.();
  }

  /** The frames it has been asked for, in order. */
  jobs(): Extract<ToWorker, { t: 'renderExport' }>['req'][] {
    return this.sent
      .filter((message): message is Extract<ToWorker, { t: 'renderExport' }> =>
        message.t === 'renderExport',
      )
      .map((message) => message.req);
  }

  /** The frame it is working on now, or undefined if it is idle. */
  current(): Extract<ToWorker, { t: 'renderExport' }>['req'] | undefined {
    return this.jobs()[this.#answered];
  }

  /** Everything it was loaded with, budget message included. */
  uploads(): ToWorker[] {
    return this.sent.filter((message) => message.t !== 'renderExport');
  }

  /** Just the state it was loaded with. */
  assets(): ToWorker[] {
    return this.uploads().filter((message) => message.t !== 'setAssetBudget');
  }

  /** Finishes whatever it is working on, with bytes. */
  finish(slug = 'A caption', bytes = 8): void {
    const job = this.current();
    if (!job) {
      throw new Error('this worker has nothing to finish');
    }
    this.#answered += 1;
    this.answer({
      t: 'exportPng',
      seq: job.seq,
      frame: job.frame,
      slug,
      // As the real worker answers: a thumbnail whenever the request asked for
      // one, which the pool always does.
      thumbnail: [0x89, 0x50, 0x4e, 0x47],
      declared: { w: 1320, h: 2868 },
      actual: { w: 1320, h: 2868 },
      png: new ArrayBuffer(bytes),
    });
  }

  complain(items: Diagnostic[]): void {
    const job = this.current();
    if (!job) {
      throw new Error('this worker has nothing to complain about');
    }
    this.answer({ t: 'diagnostics', seq: job.seq, items });
  }

  fail(kind: string, message: string): void {
    const job = this.current();
    this.answer({ t: 'hostError', seq: job?.seq ?? 0, kind, message });
  }

  #answered = 0;
}

/**
 * A stand-in bridge, built without a cast so the compiler reports an interface
 * that grew a method this double does not answer.
 */
function bridgeReturning(overrides: Partial<ProjectBridge> = {}): ProjectBridge {
  const unused = <T>(name: string) =>
    vi.fn((): T => {
      throw new Error(`${name} is not part of this test`);
    });

  return {
    getProject: unused('getProject'),
    getScene: unused('getScene'),
    putScene: unused('putScene'),
    listAssets: vi.fn(async (): Promise<AssetEntry[]> => []),
    getAssetBytes: vi.fn(async () => new ArrayBuffer(8)),
    postAsset: unused('postAsset'),
    listFonts: unused('listFonts'),
    getFontBytes: vi.fn(async () => new ArrayBuffer(16)),
    getStrings: vi.fn(async () => '{}'),
    postExport: vi.fn(async () => {}),
    postContactSheet: vi.fn(async () => {}),
    watchScene: vi.fn(() => () => {}),
    ...overrides,
  };
}

/** What was written, in the order the writes were made. */
function recorder(): { bridge: ProjectBridge; written: OutputTarget[] } {
  const written: OutputTarget[] = [];
  const bridge = bridgeReturning({
    postContactSheet: vi.fn(async () => {}),
    postExport: vi.fn(async (target: OutputTarget) => {
      written.push(target);
    }),
  });
  return { bridge, written };
}

function pooled(
  options: { limit?: number | 'auto'; bridge?: ProjectBridge; workers?: FakeWorker[] } = {},
) {
  const workers = options.workers ?? [];
  const bridge = options.bridge ?? bridgeReturning();
  let spawned = 0;
  const pool = createExportPool(bridge, {
    limit: options.limit ?? 2,
    spawn: () => {
      // Kept in the array either way, so a test can drive workers it did not
      // hand in — which is every test that only cares how many there are.
      const worker = workers[spawned] ?? new FakeWorker();
      workers[spawned] = worker;
      spawned += 1;
      return worker;
    },
  });
  return { pool, workers, bridge };
}

const request = (devices: string[], frameCount: number, locale = 'en-US') => ({
  sceneJson: '{"version":1}',
  locale,
  devices,
  frameCount,
});

/** Lets every pending microtask — the fake's `ready`, a write — settle. */
const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  // Pinned so the pool's size is the test's decision rather than the machine's.
  vi.stubGlobal('navigator', { hardwareConcurrency: 8 });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the export pool', () => {
  it('spawns up to its limit and gives every worker the whole upload set', async () => {
    const { pool, workers } = pooled({ limit: 3 });
    const uploads: AssetUpload[] = [
      { t: 'putFont', faceId: 'bundled:noto-sans-regular', bytes: new ArrayBuffer(4) },
      { t: 'putStrings', locale: 'en-US', table: '{}' },
    ];

    await pool.warm(uploads);

    expect(pool.size).toBe(3);
    for (const worker of workers) {
      expect(worker.assets()).toEqual(uploads);
    }
  });

  /**
   * Unbounded, a worker retains every screenshot it has decoded — ~15 MiB each,
   * for the life of the instance. That is the term the pool's own arithmetic is
   * built on, so it has to be set before anything can be decoded under the
   * renderer's default.
   */
  it('tells every worker its budget before it hands it anything to decode', async () => {
    const { pool, workers } = pooled({ limit: 2 });

    await pool.warm([{ t: 'putAsset', path: 'a.png', hash: 'abc', bytes: new ArrayBuffer(4) }]);

    for (const worker of workers) {
      expect(worker.uploads()[0]).toEqual({
        t: 'setAssetBudget',
        bytes: expect.any(Number) as number,
      });
    }
  });

  /**
   * N instances means N memories: a transfer would detach the buffer after the
   * first worker, and the second would be loaded with nothing.
   */
  it('gives every worker its own copy of the same bytes', async () => {
    const { pool, workers } = pooled({ limit: 2 });
    const bytes = new ArrayBuffer(64);

    await pool.warm([{ t: 'putFont', faceId: 'a-face', bytes }]);

    expect(bytes.byteLength).toBe(64);
    expect(workers).toHaveLength(2);
  });

  it('renders every device and every frame of the matrix', async () => {
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9', 'ipad-13'], 2));
    await drain(workers);
    await running;

    const asked = workers.flatMap((worker) =>
      worker.jobs().map((job) => `${job.device}#${job.frame}`),
    );
    expect(asked.sort()).toEqual([
      'ipad-13#0',
      'ipad-13#1',
      'iphone-6.9#0',
      'iphone-6.9#1',
    ]);
  });

  it('writes a review page once the whole matrix has landed', async () => {
    const bridge = bridgeReturning();
    const { pool, workers } = pooled({ limit: 2, bridge });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 2));
    await drain(workers);
    await running;

    expect(bridge.postContactSheet).toHaveBeenCalledWith(SHEET_HTML);
  });

  /**
   * Rows arrive in whatever order N workers happen to finish, and the page
   * groups by locale and device — so a set scattered across the page is what
   * arrival order would produce.
   */
  it('hands the page its rows in matrix order rather than arrival order', async () => {
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9', 'ipad-13'], 2));
    await drain(workers);
    await running;

    const asked = workers
      .flatMap((worker) => worker.sent)
      .find((message) => message.t === 'contactSheet');
    const rows = asked?.t === 'contactSheet' ? asked.entries : [];
    expect(rows.map((row) => `${row.device}#${row.index}`)).toEqual([
      'ipad-13#0',
      'ipad-13#1',
      'iphone-6.9#0',
      'iphone-6.9#1',
    ]);
  });

  /**
   * §4.1: the browser and the CLI produce the same page for the same run. A
   * page that drew every frame as clean would be a preflight that never fails,
   * which is worse than not having one.
   */
  it('marks a frame on the page by the worst thing its render said', async () => {
    const { pool, workers } = pooled({ limit: 1 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 2));
    workers[0]?.complain([
      { severity: 'warning', path: '/frames/0/caption', code: { code: 'caption-overflow' }, message: 'tight' } as Diagnostic,
    ]);
    workers[0]?.finish();
    workers[0]?.finish();
    await running;

    const asked = workers[0]?.sent.find((message) => message.t === 'contactSheet');
    const rows = asked?.t === 'contactSheet' ? asked.entries : [];
    expect(rows.map((row) => row.severity)).toEqual(['warning', null]);
  });

  it('writes no review page for a run that was cancelled part way', async () => {
    const bridge = bridgeReturning();
    const { pool, workers } = pooled({ limit: 2, bridge });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 4));
    workers[0]?.finish();
    pool.cancel();
    await running;

    // Half a matrix is not a delivery, and a page describing one would be a
    // preflight for an export nobody is making.
    expect(bridge.postContactSheet).not.toHaveBeenCalled();
  });

  it('reports a failed review page rather than losing the export to it', async () => {
    const bridge = bridgeReturning({
      postContactSheet: vi.fn(async () => {
        throw new Error('disk full');
      }),
    });
    const { pool, workers } = pooled({ limit: 1, bridge });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 1));
    await drain(workers);
    const summary = await running;

    // The frames are already written and submittable.
    expect(summary.written).toBe(1);
    expect(summary.diagnostics.map((item) => item.severity)).toContain('warning');
  });

  it('keeps every worker busy rather than feeding them in turn', async () => {
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    void pool.run(request(['iphone-6.9'], 4));

    expect(workers[0]?.current()).toBeDefined();
    expect(workers[1]?.current()).toBeDefined();
  });

  /**
   * The whole point of the pool: results come back in whatever order the
   * workers finish, and each one still has to land where its own target says.
   */
  it('places a result by the target it carries, not by the order it arrived', async () => {
    const { bridge, written } = recorder();
    const { pool, workers } = pooled({ limit: 2, bridge });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 2));
    const [first, second] = workers;
    // The second frame answers first.
    second?.finish('Second');
    first?.finish('First');
    await running;

    expect(written).toEqual([
      { locale: 'en-US', device: 'iphone-6.9', index: 1, slug: 'Second' },
      { locale: 'en-US', device: 'iphone-6.9', index: 0, slug: 'First' },
    ]);
  });

  it('counts what it wrote, and reports what the renders complained about', async () => {
    const complaint = { severity: 'warning', code: 'x', path: '', message: 'a caption ran long' };
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 2));
    workers[0]?.complain([complaint as unknown as Diagnostic]);
    await drain(workers);
    const summary = await running;

    expect(summary.written).toBe(2);
    expect(summary.diagnostics).toEqual([complaint]);
  });

  /** A frame that rendered nothing has nothing to write — and is not a write. */
  it('does not write a frame that came back empty', async () => {
    const { bridge, written } = recorder();
    const { pool, workers } = pooled({ limit: 1, bridge });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 1));
    workers[0]?.finish('Nothing', 0);
    const summary = await running;

    expect(written).toEqual([]);
    expect(summary.written).toBe(0);
  });

  it('reports progress that only ever moves forward', async () => {
    const seen: number[] = [];
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 4), (progress) => {
      seen.push(progress.frame);
    });
    // Answered out of order on purpose.
    workers[1]?.finish();
    workers[0]?.finish();
    await drain(workers);
    await running;

    expect(seen).toEqual([0, 1, 2, 3]);
  });

  it('gives a dead worker’s frame to another one', async () => {
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 2));
    const abandoned = workers[0]?.current();
    workers[0]?.die();
    await drain(workers);
    await running;

    expect(workers[0]?.terminated).toBe(true);
    expect(workers[1]?.jobs().map((job) => job.frame)).toContain(abandoned?.frame);
  });

  it('fails the export, saying how much was left, when every worker is gone', async () => {
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 4));
    workers[0]?.die();
    workers[1]?.die();

    await expect(running).rejects.toThrow(/every export worker stopped with \d+ frame/);
  });

  /**
   * A frame that kills the instance rendering it kills the next one too. The
   * requeue exists for a worker that died, not for a frame that is fatal.
   */
  it('stops rather than cycling one frame through the whole pool', async () => {
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 1));
    workers[0]?.die();
    await settled();
    workers[1]?.die();

    await expect(running).rejects.toThrow(/stopped two workers/);
  });

  it('fails the export when the worker says the request was wrong', async () => {
    const { pool, workers } = pooled({ limit: 1 });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 1));
    workers[0]?.fail('unknown-device', 'iphone-6.9 is not in this build');

    await expect(running).rejects.toThrow('unknown-device: iphone-6.9 is not in this build');
  });

  /**
   * An upload that did not take leaves an instance that renders from a state
   * missing a face or a screenshot — and says nothing about it afterwards.
   */
  it('retires a worker whose upload failed rather than rendering from it', async () => {
    const { pool, workers } = pooled({ limit: 2 });
    await pool.warm([]);

    void pool.run(request(['iphone-6.9'], 4));
    workers[0]?.answer({ t: 'hostError', seq: 0, kind: 'bad-font', message: 'not a face' });

    expect(workers[0]?.terminated).toBe(true);
  });

  it('reports what it managed to write when it is cancelled', async () => {
    const { bridge, written } = recorder();
    const { pool, workers } = pooled({ limit: 2, bridge });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 6));
    workers[0]?.finish('One');
    pool.cancel();
    const summary = await running;

    expect(summary.written).toBe(1);
    expect(written).toHaveLength(1);
    expect(workers.every((worker) => worker.terminated)).toBe(true);
  });

  it('refuses to run before it is warmed', async () => {
    const { pool } = pooled();

    await expect(pool.run(request(['iphone-6.9'], 1))).rejects.toThrow(/warmed/);
  });

  it('refuses a second matrix while one is running', async () => {
    const { pool } = pooled({ limit: 1 });
    await pool.warm([]);

    void pool.run(request(['iphone-6.9'], 2));

    await expect(pool.run(request(['ipad-13'], 1))).rejects.toThrow(/one matrix at a time/);
  });

  it('fails to warm when no worker will start', async () => {
    const workers = [new FakeWorker({ announcesReady: false })];
    const { pool } = pooled({ limit: 1, workers });
    const warming = pool.warm([]);
    workers[0]?.die();

    await expect(warming).rejects.toThrow(/no export worker/);
  });

  /** A write that never lands is not a frame that was exported. */
  it('surfaces a failed write rather than counting it', async () => {
    const bridge = bridgeReturning({
      postExport: vi.fn(async () => {
        throw new Error('the server refused it');
      }),
    });
    const { pool, workers } = pooled({ limit: 1, bridge });
    await pool.warm([]);

    const running = pool.run(request(['iphone-6.9'], 1));
    workers[0]?.finish();

    await expect(running).rejects.toThrow('the server refused it');
  });
});

/**
 * The half of the calculation that is exact is `perWorker` — the uploads are in
 * hand and the budget is what the pool itself will send. The half that is a
 * guess is the ceiling. These pin the behaviour of both, and especially that the
 * guess errs downward.
 */
describe('deciding how many workers to spawn', () => {
  const gib = (n: number) => vi.stubGlobal('navigator', { hardwareConcurrency: 32, deviceMemory: n });

  it('fits the workers inside a share of what the machine reports', async () => {
    gib(8);
    const { pool } = pooled({ limit: 'auto' });

    await pool.warm([]);

    const sizing = pool.sizing!;
    expect(sizing.measured).toBe(true);
    expect(sizing.workers * sizing.perWorker).toBeLessThanOrEqual(sizing.ceiling);
  });

  it('spawns fewer on a small machine than on a large one', async () => {
    gib(1);
    const small = pooled({ limit: 'auto' });
    await small.pool.warm([]);
    gib(8);
    const large = pooled({ limit: 'auto' });
    await large.pool.warm([]);

    expect(small.pool.size).toBeLessThan(large.pool.size);
  });

  /**
   * Firefox and Safari do not implement `deviceMemory`, which is most of the
   * browsers this will meet. Guessing small costs time; guessing large costs
   * the export — so the absence has to be visible, not averaged over.
   */
  it('says so when the machine did not report its memory', async () => {
    vi.stubGlobal('navigator', { hardwareConcurrency: 32 });
    const { pool } = pooled({ limit: 'auto' });

    await pool.warm([]);

    expect(pool.sizing?.measured).toBe(false);
    expect(pool.size).toBeGreaterThanOrEqual(1);
  });

  /** The uploads are the part of the cost that is known exactly. */
  it('counts what every worker will be holding', async () => {
    gib(8);
    const { pool } = pooled({ limit: 'auto' });
    const bare = pooled({ limit: 'auto' });
    await bare.pool.warm([]);

    await pool.warm([{ t: 'putFont', faceId: 'cjk', bytes: new ArrayBuffer(16 * 1024 * 1024) }]);

    expect(pool.sizing!.perWorker - bare.pool.sizing!.perWorker).toBe(16 * 1024 * 1024);
  });

  /** Someone who knows their machine beats a rounded power of two. */
  it('lets an explicit limit override the calculation', async () => {
    gib(0.25);
    const { pool } = pooled({ limit: 3 });

    await pool.warm([]);

    expect(pool.size).toBe(3);
    expect(pool.sizing?.automatic).toBe(false);
  });

  /**
   * Every worker gets a copy of the uploads, and until `warm` returns the main
   * thread is still holding the originals — a term easy to leave out precisely
   * because it belongs to the code doing the arithmetic.
   */
  it('takes the main thread’s own copy off the ceiling', async () => {
    gib(8);
    const heavy = pooled({ limit: 'auto' });
    const light = pooled({ limit: 'auto' });
    const uploads: AssetUpload[] = [
      { t: 'putFont', faceId: 'cjk', bytes: new ArrayBuffer(300 * 1024 * 1024) },
    ];

    await heavy.pool.warm(uploads);
    await light.pool.warm([]);

    const sizing = heavy.pool.sizing!;
    expect(sizing.workers * sizing.perWorker + 300 * 1024 * 1024).toBeLessThanOrEqual(
      sizing.ceiling,
    );
    expect(heavy.pool.size).toBeLessThan(light.pool.size);
  });

  /**
   * The uploads are discarded once every worker holds a copy, which is only
   * safe because nothing can ask for them again. This is that guarantee.
   */
  it('refuses to warm twice', async () => {
    const { pool } = pooled({ limit: 2 });
    await pool.warm([]);

    await expect(pool.warm([])).rejects.toThrow(/warmed once/);
  });

  /**
   * The sizing is what a bug report carries, and the fallback path is the one it
   * is written about: an environment with no `Worker` spawns nothing, and a
   * count describing the intention would be reported beside a sequential export.
   */
  it('reports the workers it started, not the ones it planned', async () => {
    const failing = createExportPool(bridgeReturning(), {
      limit: 4,
      spawn: () => {
        throw new Error('Worker is not defined');
      },
    });

    await expect(failing.warm([])).rejects.toThrow('Worker is not defined');

    expect(failing.sizing?.workers).toBe(0);
  });

  /** Sizing is against the frames the caller will actually rasterize. */
  it('sizes its scratch against the largest frame it was told about', async () => {
    gib(8);
    const bridge = bridgeReturning();
    const small = createExportPool(bridge, {
      limit: 'auto',
      largestFrame: { w: 100, h: 100 },
      spawn: () => new FakeWorker(),
    });
    const large = createExportPool(bridge, {
      limit: 'auto',
      largestFrame: { w: 2064, h: 2752 },
      spawn: () => new FakeWorker(),
    });

    await small.warm([]);
    await large.warm([]);

    expect(small.sizing!.perWorker).toBeLessThan(large.sizing!.perWorker);
  });

  it('never spawns nothing, however little the machine admits to', async () => {
    gib(0.25);
    vi.stubGlobal('navigator', { hardwareConcurrency: 1, deviceMemory: 0.25 });
    const { pool } = pooled({ limit: 'auto' });

    await pool.warm([{ t: 'putFont', faceId: 'huge', bytes: new ArrayBuffer(64 * 1024 * 1024) }]);

    expect(pool.size).toBe(1);
  });
});

describe('collecting what a worker needs', () => {
  it('sends bytes for the first path at a hash and a mapping for the rest', async () => {
    const bridge = bridgeReturning({
      listAssets: vi.fn(async (): Promise<AssetEntry[]> => [
        { path: 'shots/en-US/a.png', size: 8, hash: 'abc' },
        { path: 'shots/en-US/b.png', size: 8, hash: 'abc' },
        { path: 'shots/en-US/c.png', size: 8, hash: 'def' },
      ]),
    });

    const uploads = await collectUploads(bridge, [], []);

    expect(uploads.map((upload) => upload.t)).toEqual(['putAsset', 'mapAsset', 'putAsset']);
  });

  it('carries every face and every locale table', async () => {
    const bridge = bridgeReturning();

    const uploads = await collectUploads(
      bridge,
      [{ face_id: 'a-face', family: 'Noto Sans', weight: 400, italic: false, size: 128 }],
      ['en-US', 'ja-JP'],
    );

    expect(uploads.filter((upload) => upload.t === 'putFont')).toHaveLength(1);
    expect(uploads.filter((upload) => upload.t === 'putStrings')).toHaveLength(2);
  });
});

/** Answers every outstanding frame until the pool has nothing left to ask. */
async function drain(workers: FakeWorker[]): Promise<void> {
  for (let pass = 0; pass < 64; pass += 1) {
    const busy = workers.filter((worker) => !worker.terminated && worker.current());
    if (busy.length === 0) {
      return;
    }
    for (const worker of busy) {
      worker.finish(`Frame ${worker.current()?.frame ?? 0}`);
    }
    await settled();
  }
  throw new Error('the pool never ran out of work');
}
