import { describe, expect, it, vi } from 'vitest';

import type { AssetEntry, FontFaceEntry, ProjectBridge } from '../bridge';
import type { Diagnostic } from '../scene/generated';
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
    this.answer({ t: 'previewPainted', seq, painted: [0], bounds: {}, computed: {} });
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

    expect(worker.previews()).toHaveLength(2);
    // The three older requests were superseded, not queued.
    expect(worker.previews()[1]?.frames).toEqual([3]);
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
