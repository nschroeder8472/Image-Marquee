import { describe, expect, it, vi } from 'vitest';

import type { AssetEntry, FontFaceEntry, ProjectBridge } from '../bridge';
import type { Diagnostic, Quad } from '../scene/generated';
import type { FromWorker, PreviewRequest, ToWorker } from './protocol';
import { createRenderSession, type WorkerLike } from './session';

/** A worker the test drives: records what it was sent, answers on demand. */
class FakeWorker implements WorkerLike {
  readonly sent: ToWorker[] = [];
  readonly transferred: Transferable[][] = [];
  terminated = false;
  #onMessage: ((event: { data: FromWorker }) => void) | undefined;
  #onError: (() => void) | undefined;

  postMessage(message: ToWorker, transfer: Transferable[] = []): void {
    this.sent.push(message);
    this.transferred.push(transfer);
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

  /** The worker died — nothing it was working on will ever answer. */
  die(): void {
    this.#onError?.();
  }

  /** Every preview request it has been given, in order. */
  previews(): PreviewRequest[] {
    return this.sent
      .filter((message): message is Extract<ToWorker, { t: 'renderPreview' }> =>
        message.t === 'renderPreview',
      )
      .map((message) => message.req);
  }

  paint(seq: number): void {
    this.answer({ t: 'previewPainted', seq, painted: [0], bounds: {}, outlines: {}, computed: {} });
  }

  /** Every question it has been asked — `expandAt` and `validate`. */
  asked(): Extract<ToWorker, { t: 'expandAt' | 'validate' }>[] {
    return this.sent.filter(
      (message): message is Extract<ToWorker, { t: 'expandAt' | 'validate' }> =>
        message.t === 'expandAt' || message.t === 'validate',
    );
  }

  /** The sequence number of the question it was asked last. */
  lastAsked(): number {
    const asked = this.asked();
    const last = asked[asked.length - 1];
    if (!last) {
      throw new Error('nothing has been asked of this worker');
    }
    return last.seq;
  }
}

/**
 * A stand-in bridge. Deliberately built without a cast: the point of a
 * hand-written double is that the compiler tells you when the interface grew a
 * method it does not answer, and `as unknown as` is exactly what silences that.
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
    listAssets: unused('listAssets'),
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

function session(bridge: ProjectBridge = bridgeReturning()) {
  const worker = new FakeWorker();
  return { worker, bridge, session: createRenderSession(worker, bridge) };
}

const preview = (frames: number[]) => ({
  scene_json: '{}',
  scale: 0.25,
  frames,
  device: 'iphone-6.9',
  locale: 'en-US',
  surfaces: frames.map((frame) => [frame, frame + 10] as [number, number]),
});

const asset = (path: string, hash: string): AssetEntry => ({ path, size: 8, hash });

describe('coalescing the preview loop', () => {
  it('sends the first request straight through', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));

    expect(worker.previews()).toHaveLength(1);
  });

  /**
   * A running WASM call cannot be preempted, so responsiveness comes from
   * bounding work per call rather than interrupting it.
   */
  it('holds a second request while the first is in flight', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));

    expect(worker.previews()).toHaveLength(1);
  });

  it('sends the pending request once the first is painted', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));
    worker.paint(worker.previews()[0]!.seq);

    expect(worker.previews()).toHaveLength(2);
    expect(worker.previews()[1]?.frames).toEqual([1]);
  });

  /** Queueing instead is how a drag falls further behind the pointer. */
  it('keeps only the newest request, never a queue', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));
    render.requestPreview(preview([2]));
    render.requestPreview(preview([3]));
    worker.paint(worker.previews()[0]!.seq);

    // One request went out for all three that were waiting, not three.
    expect(worker.previews()).toHaveLength(2);
  });

  /**
   * "Latest wins" is about the newest *scene*, not about forgetting what still
   * needs repainting. The caller clears its dirty set the moment it asks, so a
   * frame dropped here is never asked for again — it simply stays blank for the
   * rest of the session, which is what three frames booting at once produced.
   */
  it('carries the frames of the requests it superseded', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));
    render.requestPreview(preview([2]));
    render.requestPreview(preview([3]));
    worker.paint(worker.previews()[0]!.seq);

    expect(worker.previews()[1]?.frames).toEqual([1, 2, 3]);
  });

  /**
   * The surfaces travel with the frames. Merging one without the other asks the
   * worker to paint a frame it was given no canvas for, which fails the whole
   * request as an `unknown-surface` host error — three frames booting at once
   * produced exactly that.
   */
  it('carries the surfaces of the requests it superseded', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));
    render.requestPreview(preview([2]));
    worker.paint(worker.previews()[0]!.seq);

    const merged = worker.previews()[1]!;
    for (const frame of merged.frames) {
      expect(merged.surfaces.some(([at]) => at === frame), `frame ${frame}`).toBe(true);
    }
  });

  /** A remounted slot arrives under a new id; the older pairing is stale. */
  it('prefers the newest surface where both requests name a frame', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview({ ...preview([1]), surfaces: [[1, 11]] });
    render.requestPreview({ ...preview([1]), surfaces: [[1, 99]] });
    worker.paint(worker.previews()[0]!.seq);

    expect(worker.previews()[1]?.surfaces).toEqual([[1, 99]]);
  });

  /** Numerically: frame 10 must not repaint between 1 and 2. */
  it('orders the merged frames the way they paint', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([10]));
    render.requestPreview(preview([2]));
    worker.paint(worker.previews()[0]!.seq);

    expect(worker.previews()[1]?.frames).toEqual([2, 10]);
  });

  it('does not repeat a frame both requests asked for', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));
    render.requestPreview(preview([1]));
    worker.paint(worker.previews()[0]!.seq);

    expect(worker.previews()[1]?.frames).toEqual([1]);
  });

  it('goes idle when nothing was waiting', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    worker.paint(worker.previews()[0]!.seq);
    render.requestPreview(preview([1]));

    // Idle again, so the next request goes straight through.
    expect(worker.previews()).toHaveLength(2);
  });

  /**
   * `seq` is what makes a superseded response recognizable rather than a
   * mystery repaint.
   */
  it('ignores a response to a request it already moved past', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));
    worker.paint(999);

    // The pending request is still waiting: nothing settled.
    expect(worker.previews()).toHaveLength(1);
  });

  /** A failed call that stays in flight stalls every preview behind it. */
  it('frees the slot when the worker reports a host error', () => {
    const { worker, session: render } = session();

    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));
    worker.answer({
      t: 'hostError',
      seq: worker.previews()[0]!.seq,
      kind: 'unknown-surface',
      message: 'surface 10 was never registered',
    });

    expect(worker.previews()).toHaveLength(2);
  });
});

describe('uploading only what the worker lacks', () => {
  it('uploads an asset it has not seen', async () => {
    const { worker, session: render } = session();

    await render.ensureAssets([asset('shots/en-US/01.png', 'a'.repeat(64))]);

    expect(worker.sent[0]).toMatchObject({ t: 'putAsset', path: 'shots/en-US/01.png' });
  });

  /** §8.6: a screenshot dropped on four frames uploads once. */
  it('maps a second path onto bytes it already holds', async () => {
    const { worker, session: render } = session();
    const hash = 'a'.repeat(64);

    await render.ensureAssets([asset('shots/en-US/01.png', hash)]);
    await render.ensureAssets([asset('shots/de-DE/01.png', hash)]);

    expect(worker.sent.map((message) => message.t)).toEqual(['putAsset', 'mapAsset']);
  });

  it('sends nothing at all for a path already pointing at those bytes', async () => {
    const { worker, session: render } = session();
    const entries = [asset('shots/en-US/01.png', 'a'.repeat(64))];

    await render.ensureAssets(entries);
    await render.ensureAssets(entries);

    // A reload uploads nothing.
    expect(worker.sent).toHaveLength(1);
  });

  /** Flow J drops a different file on a slot that already has one. */
  it('re-maps a path that now points at different bytes', async () => {
    const { worker, session: render } = session();
    const first = 'a'.repeat(64);
    const second = 'b'.repeat(64);

    await render.ensureAssets([asset('shots/en-US/01.png', first)]);
    await render.ensureAssets([asset('shots/en-US/01.png', second)]);

    expect(worker.sent[1]).toMatchObject({ t: 'putAsset', hash: second });
  });

  it('fetches an asset once, from the bridge', async () => {
    const bridge = bridgeReturning();
    const { session: render } = session(bridge);
    const entries = [asset('shots/en-US/01.png', 'a'.repeat(64))];

    await render.ensureAssets(entries);
    await render.ensureAssets(entries);

    expect(bridge.getAssetBytes).toHaveBeenCalledOnce();
  });

  it('uploads each face once', async () => {
    const bridge = bridgeReturning();
    const { worker, session: render } = session(bridge);
    const faces: FontFaceEntry[] = [
      { face_id: 'bundled:noto-sans-regular', family: 'Noto Sans', weight: 400, italic: false, size: 1 },
    ];

    await render.ensureFonts(faces);
    await render.ensureFonts(faces);

    expect(worker.sent).toHaveLength(1);
    expect(bridge.getFontBytes).toHaveBeenCalledOnce();
  });

  it('uploads each locale table once', async () => {
    const { worker, session: render } = session();

    await render.ensureStrings(['de-DE', 'de-DE', 'fr-FR']);

    expect(worker.sent.map((message) => message.t)).toEqual(['putStrings', 'putStrings']);
  });
});

describe('exporting', () => {
  /** Answers every export request the worker receives, in order. */
  function answering(worker: FakeWorker, diagnostics: Diagnostic[] = []) {
    const original = worker.postMessage.bind(worker);
    worker.postMessage = (message, transfer) => {
      original(message, transfer);
      if (message.t !== 'renderExport') {
        return;
      }
      const { seq, frame } = message.req;
      queueMicrotask(() => {
        worker.answer({ t: 'diagnostics', seq, items: diagnostics });
        worker.answer({
          t: 'exportPng',
          seq,
          frame,
          slug: `caption ${frame}`,
          // The sequential path never asks for one.
          thumbnail: undefined,
          declared: { w: 1320, h: 2868 },
          actual: { w: 1320, h: 2868 },
          png: new ArrayBuffer(64),
        });
      });
    };
  }

  it('renders every frame of every device, one at a time', async () => {
    const { worker, session: render } = session();
    answering(worker);

    const summary = await render.exportAll({
      sceneJson: '{}',
      locale: 'en-US',
      devices: ['iphone-6.9', 'ipad-13'],
      frameCount: 3,
    });

    expect(summary.written).toBe(6);
  });

  /**
   * The caption comes back from the renderer, which resolved it. Working it
   * out here would be the derivation the boundary rule forbids.
   */
  it('names each written file after the caption the renderer resolved', async () => {
    const bridge = bridgeReturning();
    const { worker, session: render } = session(bridge);
    answering(worker);

    await render.exportAll({
      sceneJson: '{}',
      locale: 'en-US',
      devices: ['iphone-6.9'],
      frameCount: 1,
    });

    expect(bridge.postExport).toHaveBeenCalledWith(
      { locale: 'en-US', device: 'iphone-6.9', index: 0, slug: 'caption 0' },
      expect.anything(),
    );
  });

  it('reports progress as it goes', async () => {
    const { worker, session: render } = session();
    answering(worker);
    const progress = vi.fn();

    await render.exportAll(
      { sceneJson: '{}', locale: 'en-US', devices: ['iphone-6.9'], frameCount: 2 },
      progress,
    );

    expect(progress).toHaveBeenCalledTimes(2);
    expect(progress).toHaveBeenLastCalledWith({ device: 'iphone-6.9', frame: 1, total: 2 });
  });

  /**
   * The summary is what tells someone their set is not submittable. Forwarding
   * diagnostics to listeners alone would leave `exportAll` claiming a clean run
   * over a set full of placeholders.
   */
  it('collects the diagnostics its own renders reported', async () => {
    const complaint: Diagnostic = {
      severity: 'error',
      path: '/frames/0/device/source',
      code: { code: 'missing-asset' },
      message: 'not uploaded',
    };
    const { worker, session: render } = session();
    answering(worker, [complaint]);

    const summary = await render.exportAll({
      sceneJson: '{}',
      locale: 'en-US',
      devices: ['iphone-6.9'],
      frameCount: 2,
    });

    expect(summary.diagnostics).toHaveLength(2);
  });

  /**
   * A host error is the host calling wrong, not a document problem — there is
   * nothing to degrade to and nine more frames would fail the same way. It
   * stops the run and says so, rather than reporting a set nobody wrote.
   */
  it('stops the run and reports it when the worker refuses a frame', async () => {
    const bridge = bridgeReturning();
    const { worker, session: render } = session(bridge);
    const original = worker.postMessage.bind(worker);
    worker.postMessage = (message, transfer) => {
      original(message, transfer);
      if (message.t === 'renderExport') {
        const { seq } = message.req;
        queueMicrotask(() =>
          worker.answer({ t: 'hostError', seq, kind: 'malformed-request', message: 'no' }),
        );
      }
    };

    await expect(
      render.exportAll({
        sceneJson: '{}',
        locale: 'en-US',
        devices: ['iphone-6.9'],
        frameCount: 4,
      }),
    ).rejects.toThrow('malformed-request');
    expect(bridge.postExport).not.toHaveBeenCalled();
  });

  /**
   * Nothing the worker held will ever answer. Leaving the loop waiting reports
   * neither success nor failure, which is the worst of the three outcomes.
   */
  it('fails the export rather than hanging when the worker dies', async () => {
    const { worker, session: render } = session();
    const original = worker.postMessage.bind(worker);
    worker.postMessage = (message, transfer) => {
      original(message, transfer);
      if (message.t === 'renderExport') {
        queueMicrotask(() => worker.die());
      }
    };

    await expect(
      render.exportAll({
        sceneJson: '{}',
        locale: 'en-US',
        devices: ['iphone-6.9'],
        frameCount: 1,
      }),
    ).rejects.toThrow('stopped');
  });
});

describe('diagnostics and disposal', () => {
  /**
   * A hash that does not match its bytes, or a surface nobody registered.
   * Unreported, it is a frame that quietly never appears.
   */
  it('forwards a host error to whoever is listening', () => {
    const { worker, session: render } = session();
    const seen = vi.fn();
    render.onHostError(seen);

    worker.answer({ t: 'hostError', seq: 0, kind: 'malformed-request', message: 'bad hash' });

    expect(seen).toHaveBeenCalledWith({ kind: 'malformed-request', message: 'bad hash' });
  });

  it('forwards diagnostics to whoever is listening', () => {
    const { worker, session: render } = session();
    const seen = vi.fn();
    render.onDiagnostics(seen);

    worker.answer({ t: 'diagnostics', seq: 1, items: [] });

    expect(seen).toHaveBeenCalledWith([]);
  });

  it('stops forwarding to a listener that unsubscribed', () => {
    const { worker, session: render } = session();
    const seen = vi.fn();
    render.onDiagnostics(seen)();

    worker.answer({ t: 'diagnostics', seq: 1, items: [] });

    expect(seen).not.toHaveBeenCalled();
  });

  it('terminates the worker when disposed', () => {
    const { worker, session: render } = session();

    render.dispose();

    expect(worker.terminated).toBe(true);
  });
});

describe('expanding one path', () => {
  it('asks with the document as well as the path, holding no scene of its own', () => {
    const { worker, session: render } = session();

    void render.expandAt('{"version":1}', '/frames/0/device/pose');

    expect(worker.asked()[0]).toMatchObject({
      t: 'expandAt',
      scene_json: '{"version":1}',
      path: '/frames/0/device/pose',
    });
  });

  it('answers with the concrete value and what it came from', async () => {
    const { worker, session: render } = session();

    const expanding = render.expandAt('{}', '/frames/0/device/scale');
    worker.answer({
      t: 'expanded',
      seq: worker.lastAsked(),
      value: { number: 0.82 },
      provenance: { preset: 'iso-left' },
    });

    await expect(expanding).resolves.toEqual({
      value: { number: 0.82 },
      provenance: { preset: 'iso-left' },
    });
  });

  /**
   * `expand_at` reports an unexpandable path as a host error by design. Without
   * the rejection the caller waits forever, and the drag it was opening never
   * starts — a stall with nothing on screen to explain it.
   */
  it('fails the caller when the worker reports the path cannot be expanded', async () => {
    const { worker, session: render } = session();

    const expanding = render.expandAt('{}', '/frames/0/nothing');
    worker.answer({
      t: 'hostError',
      seq: worker.lastAsked(),
      kind: 'malformed-request',
      message: "'/frames/0/nothing' has no value that can be expanded",
    });

    await expect(expanding).rejects.toThrow('has no value that can be expanded');
  });

  it('fails the caller when the worker dies underneath the question', async () => {
    const { worker, session: render } = session();

    const expanding = render.expandAt('{}', '/frames/0/device/scale');
    worker.die();

    await expect(expanding).rejects.toThrow('the preview worker stopped');
  });

  it('fails the caller when the session is disposed with a question outstanding', async () => {
    const { session: render } = session();

    const expanding = render.expandAt('{}', '/frames/0/device/scale');
    render.dispose();

    await expect(expanding).rejects.toThrow('the preview worker stopped');
  });
});

/**
 * Failing what is outstanding empties the room; it does not lock the door.
 * Everything asked *after* the worker is gone has to fail too, or it posts into
 * nothing and waits forever.
 */
describe('once the worker is gone', () => {
  it('fails a question asked after it died, rather than waiting forever', async () => {
    const { worker, session: render } = session();
    worker.die();

    await expect(render.expandAt('{}', '/frames/0/device/scale')).rejects.toThrow(
      'the preview worker stopped',
    );
  });

  it('fails a validate asked after it died', async () => {
    const { worker, session: render } = session();
    worker.die();

    await expect(render.validate('{}')).rejects.toThrow('the preview worker stopped');
  });

  it('sends it nothing, rather than posting into a worker that cannot answer', () => {
    const { worker, session: render } = session();
    worker.die();

    void render.expandAt('{}', '/frames/0/device/scale').catch(() => {});

    expect(worker.asked()).toHaveLength(0);
  });

  /**
   * A preview claims the in-flight slot and is released by the response. With
   * no response coming, every later request would queue as `#pending` behind a
   * call that can never finish.
   */
  it('drops a preview requested after it died instead of claiming the in-flight slot', () => {
    const { worker, session: render } = session();
    worker.die();

    render.requestPreview(preview([0]));

    expect(worker.previews()).toHaveLength(0);
  });

  it('fails an export requested after it died', async () => {
    const { worker, session: render } = session();
    worker.die();

    await expect(
      render.exportAll({ sceneJson: '{}', locale: 'en-US', devices: ['iphone-6.9'], frameCount: 1 }),
    ).rejects.toThrow('the preview worker stopped');
  });
});

describe('validating a buffer that is not the document', () => {
  it('answers the caller with what the text complained about', async () => {
    const { worker, session: render } = session();
    const complaint: Diagnostic = {
      code: { code: 'malformed-json' },
      message: 'expected `,`',
      path: '',
      severity: 'error',
    };

    const validating = render.validate('{ "version": 1,, }');
    worker.answer({ t: 'validated', seq: worker.lastAsked(), diagnostics: [complaint] });

    await expect(validating).resolves.toEqual([complaint]);
  });

  /**
   * The drawer's buffer is not on the canvas. Announcing its complaints would
   * replace the running preview's diagnostics with a half-typed paste's.
   */
  it('does not announce them to the listeners watching the preview', async () => {
    const { worker, session: render } = session();
    const seen = vi.fn();
    render.onDiagnostics(seen);

    const validating = render.validate('{}');
    worker.answer({ t: 'validated', seq: worker.lastAsked(), diagnostics: [] });
    await validating;

    expect(seen).not.toHaveBeenCalled();
  });
});

describe('what a finished preview knew', () => {
  const bounds = { '/frames/0/device': { x: 10, y: 20, w: 300, h: 600 } };
  const outlines: Record<string, Quad> = {
    '/frames/0/device': [
      { x: 40, y: 20 },
      { x: 310, y: 90 },
      { x: 280, y: 620 },
      { x: 10, y: 550 },
    ],
  };
  const computed = { '/frames/0/caption/size': { number: 44 } };

  it('publishes bounds and computed values to whoever is listening', () => {
    const { worker, session: render } = session();
    const seen = vi.fn();
    render.onPreviewMeta(seen);

    render.requestPreview(preview([0]));
    worker.answer({
      t: 'previewPainted',
      seq: worker.previews()[0]!.seq,
      painted: [0],
      bounds,
      outlines,
      computed,
    });

    expect(seen).toHaveBeenCalledWith({ bounds, outlines, computed });
  });

  it('stops publishing to a listener that unsubscribed', () => {
    const { worker, session: render } = session();
    const seen = vi.fn();
    render.onPreviewMeta(seen)();

    render.requestPreview(preview([0]));
    worker.paint(worker.previews()[0]!.seq);

    expect(seen).not.toHaveBeenCalled();
  });

  /**
   * Layer 4 hit-tests against these. The worker answers in the order it was
   * asked, so the last set to arrive is the newest — but that ordering is what
   * makes publishing a superseded response safe, and it is worth an assertion
   * rather than a sentence beside the code. A stale set landing last means a
   * click resolving to the element that used to be under the pointer.
   */
  it('leaves the newest bounds in hand when a superseded response arrives first', () => {
    const { worker, session: render } = session();
    const seen = vi.fn();
    render.onPreviewMeta(seen);
    render.requestPreview(preview([0]));
    render.requestPreview(preview([1]));

    const [superseded] = worker.previews();
    worker.answer({
      t: 'previewPainted',
      seq: superseded!.seq,
      painted: [0],
      bounds: { '/frames/0/device': { x: 0, y: 0, w: 1, h: 1 } },
      outlines: {},
      computed: {},
    });
    worker.answer({
      t: 'previewPainted',
      seq: worker.previews()[1]!.seq,
      painted: [1],
      bounds,
      outlines,
      computed,
    });

    expect(seen).toHaveBeenCalledTimes(2);
    expect(seen).toHaveBeenLastCalledWith({ bounds, outlines, computed });
  });
});
