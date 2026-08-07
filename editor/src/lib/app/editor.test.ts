import { describe, expect, it, vi } from 'vitest';

import type { AssetEntry, ProjectBridge, ProjectInfo, SceneChanged } from '../bridge';
import type { ExportPool, RenderSession } from '../render';
import { createSceneStore } from '../scene';
import type { Diagnostic, DeviceSpec, Scene } from '../scene/generated';
import { Editor, PREVIEW_SCALE, frameOf } from './editor.svelte';

const REVISION = 'a'.repeat(64);
const THEIRS = 'b'.repeat(64);

const DEVICE = {
  id: 'iphone-6.9',
  label: 'iPhone 16 Pro Max (6.9")',
  screen: { w: 1320, h: 2868 },
  bezel: { width: 0, radius: 0, color: { r: 0, g: 0, b: 0, a: 1 } },
  thickness: 8,
  buttons: [],
  storeSizes: [{ w: 1320, h: 2868 }],
} as unknown as DeviceSpec;

function sceneOf(...captions: string[]): Scene {
  return {
    version: 1,
    output: { devices: ['iphone-6.9'], locales: ['en-US'] },
    frames: captions.map((text) => ({ caption: { text } })),
  };
}

/** A render session that records what it was asked, and answers nothing. */
function fakeSession() {
  const watchers: { diagnostics: ((items: Diagnostic[]) => void)[] } = { diagnostics: [] };
  const session = {
    registerSurfaces: vi.fn(),
    releaseSurface: vi.fn(),
    ensureFonts: vi.fn(async () => {}),
    ensureAssets: vi.fn(async () => {}),
    putAsset: vi.fn(),
    ensureStrings: vi.fn(async () => {}),
    resizeSurface: vi.fn(),
    requestPreview: vi.fn(),
    // Typed from the port rather than inferred: an inferred zero-argument,
    // empty-diagnostics signature makes `mockImplementation((request, onProgress) => …)`
    // and a `mockResolvedValue` carrying a diagnostic both unspellable.
    exportAll: vi.fn<RenderSession['exportAll']>(async () => ({ written: 0, diagnostics: [] })),
    expandAt: vi.fn<RenderSession['expandAt']>(async () => {
      throw new Error('expandAt is not part of this test');
    }),
    validate: vi.fn<RenderSession['validate']>(async () => []),
    renderThumbnail: vi.fn<RenderSession['renderThumbnail']>(async () => new Uint8Array([0x89])),
    templates: vi.fn<RenderSession['templates']>(async () => []),
    applyTemplate: vi.fn<RenderSession['applyTemplate']>(async () => ({
      sceneJson: '{}',
      locksKept: [],
      locksDropped: [],
    })),
    suggestPalette: vi.fn<RenderSession['suggestPalette']>(async () => ({
      bg: { color: '#000000', source: 'dominant' },
      text: { color: '#FFFFFF', source: 'contrast' },
      accent: { color: '#5B8CFF', source: 'accent' },
      muted: { color: '#888888', source: 'contrast' },
    })),
    onDiagnostics: vi.fn((listener: (items: Diagnostic[]) => void) => {
      watchers.diagnostics.push(listener);
      return () => {};
    }),
    onHostError: vi.fn(() => () => {}),
    onPreviewMeta: vi.fn(() => () => {}),
    dispose: vi.fn(),
  } satisfies RenderSession;

  return { session, watchers };
}

/**
 * An export pool that answers whatever the test tells it to.
 *
 * Injected rather than left to the real factory: without it every export test
 * would reach for a `Worker` that does not exist here, take the sequential
 * fallback, and quietly stop testing the path the editor actually uses.
 */
function fakePool() {
  return {
    warm: vi.fn(async () => {}),
    run: vi.fn<ExportPool['run']>(async () => ({ written: 0, diagnostics: [] })),
    cancel: vi.fn(),
    size: 2,
    // Writable so a test can put it in the state the fallback path leaves it in.
    sizing: { workers: 2, perWorker: 1024, ceiling: 4096, measured: false, automatic: true },
  } satisfies ExportPool;
}

function fakeBridge(overrides: Partial<ProjectBridge> = {}) {
  const watchers: ((change: SceneChanged) => void)[] = [];
  const bridge: ProjectBridge = {
    getProject: vi.fn(),
    getScene: vi.fn(),
    putScene: vi.fn(async () => ({ kind: 'saved' as const, revision: THEIRS })),
    listAssets: vi.fn(async () => []),
    getAssetBytes: vi.fn(async () => new ArrayBuffer(8)),
    postAsset: vi.fn(
      async (path: string): Promise<AssetEntry> => ({ path, size: 8, hash: REVISION }),
    ),
    listFonts: vi.fn(async () => []),
    getFontBytes: vi.fn(async () => new ArrayBuffer(8)),
    getStrings: vi.fn(async () => '{}'),
    postExport: vi.fn(async () => {}),
    postContactSheet: vi.fn(async () => {}),
    watchScene: vi.fn((listener: (change: SceneChanged) => void) => {
      watchers.push(listener);
      return () => {};
    }),
    ...overrides,
  };

  return { bridge, watchers };
}

const IPAD = { ...DEVICE, id: 'ipad-13', label: 'iPad 13" display' } as DeviceSpec;

/** The catalog lists the iPad first; the fixture document targets the iPhone. */
const project: ProjectInfo = {
  scene_path: 'scene.json',
  devices: [IPAD, DEVICE],
  font_index: [],
};

function editorOf(scene = sceneOf('one', 'two'), overrides: Partial<ProjectBridge> = {}) {
  const store = createSceneStore(scene, REVISION);
  const { session } = fakeSession();
  const { bridge, watchers } = fakeBridge(overrides);
  const pool = fakePool();
  const editor = new Editor({ project, store, bridge, session, createPool: () => pool });
  return { editor, store, session, bridge, pool, externalEdit: watchers[0]! };
}

/** A canvas stand-in — the session is faked, so nothing is transferred. */
function aCanvas(): HTMLCanvasElement {
  return { width: 0, height: 0 } as HTMLCanvasElement;
}

describe('which device it opens on', () => {
  /**
   * A project targeting `iphone-6.9` that opens showing an iPad previews a
   * device it does not export, in frames of the wrong shape, from the first
   * paint.
   */
  it('opens on the device the document targets, not the catalog order', () => {
    const { editor } = editorOf();

    expect(editor.device).toBe('iphone-6.9');
  });

  it('falls back to the catalog when the document names a device this build lacks', () => {
    const scene = sceneOf('one');
    scene.output = { devices: ['nokia-3310'], locales: ['en-US'] };

    const { editor } = editorOf(scene);

    expect(editor.device).toBe('ipad-13');
  });
});

describe('surfaces', () => {
  /**
   * `transferControlToOffscreen` works once per element, so a frame added at
   * runtime cannot borrow an older surface — each slot brings its own.
   */
  it('gives every attached canvas its own surface', () => {
    const { editor, session } = editorOf();

    editor.attach(0, aCanvas());
    editor.attach(1, aCanvas());

    const ids = session.registerSurfaces.mock.calls.map((call) => call[0][0]!.surfaceId);
    expect(new Set(ids).size).toBe(2);
  });

  it('sizes a surface to the device at preview scale', () => {
    const { editor } = editorOf();
    const canvas = aCanvas();

    editor.attach(0, canvas);

    expect(canvas.width).toBe(Math.round(1320 * PREVIEW_SCALE));
    expect(canvas.height).toBe(Math.round(2868 * PREVIEW_SCALE));
  });

  it('paints a frame as soon as its canvas arrives', () => {
    const { editor, session } = editorOf();

    editor.attach(0, aCanvas());

    expect(session.requestPreview).toHaveBeenCalledOnce();
    expect(session.requestPreview.mock.calls[0]?.[0]?.frames).toEqual([0]);
  });

  /** A frame with no canvas has nowhere to paint; asking would be refused. */
  it('asks for nothing when no canvas has been attached', () => {
    const { editor, store, session } = editorOf();

    store.setFrameSource(0, 'shots/en-US/new.png');

    expect(session.requestPreview).not.toHaveBeenCalled();
  });

  it('resizes every surface when the device class changes', () => {
    const { editor, session } = editorOf();
    editor.attach(0, aCanvas());
    editor.attach(1, aCanvas());

    editor.changeDevice('ipad-13');

    expect(session.resizeSurface).toHaveBeenCalledTimes(2);
  });

  /**
   * Its caller is a component effect, and an effect re-runs for reasons its
   * author did not enumerate. A second transfer of the same element throws.
   */
  it('refuses to hand a frame a second surface', () => {
    const { editor, session } = editorOf();
    const canvas = aCanvas();

    editor.attach(0, canvas);
    editor.attach(0, canvas);

    expect(session.registerSurfaces).toHaveBeenCalledOnce();
  });

  it('tells the worker to let go of a surface whose slot is gone', () => {
    const { editor, session } = editorOf();
    editor.attach(0, aCanvas());

    editor.detach(0);

    expect(session.releaseSurface).toHaveBeenCalledWith(0);
  });

  it('says nothing about a frame that never had a surface', () => {
    const { editor, session } = editorOf();

    editor.detach(3);

    expect(session.releaseSurface).not.toHaveBeenCalled();
  });

  /** Lexicographic ordering puts frame 10 between 1 and 2. */
  it('asks for frames in numeric order', () => {
    const { editor, session } = editorOf(sceneOf(...Array.from({ length: 11 }, (_, i) => `${i}`)));
    for (const frame of [10, 2, 1]) {
      editor.attach(frame, aCanvas());
    }
    session.requestPreview.mockClear();

    // Dirties every attached frame and asks once, which `attach` cannot do.
    editor.changeDevice('ipad-13');

    expect(session.requestPreview.mock.calls[0]?.[0]?.frames).toEqual([1, 2, 10]);
  });
});

describe('the preview loop', () => {
  it('repaints the frames a mutation touched', () => {
    const { editor, store, session } = editorOf();
    editor.attach(0, aCanvas());
    editor.attach(1, aCanvas());
    session.requestPreview.mockClear();

    store.setFrameSource(1, 'shots/en-US/new.png');

    expect(session.requestPreview.mock.calls[0]?.[0]?.frames).toEqual([1]);
  });

  it('sends the surface each frame belongs to', () => {
    const { editor, session } = editorOf();
    editor.attach(0, aCanvas());

    const request = session.requestPreview.mock.calls[0]?.[0];
    expect(request?.surfaces).toEqual([[0, 0]]);
    expect(request?.scale).toBe(PREVIEW_SCALE);
  });

  /** The dirty set is what the request carries; holding it would repaint twice. */
  it('clears the dirty set once a request carries it', () => {
    const { editor, store, session } = editorOf();
    editor.attach(0, aCanvas());
    store.setFrameSource(0, 'shots/en-US/new.png');
    session.requestPreview.mockClear();

    editor.requestPreview();

    expect(session.requestPreview).not.toHaveBeenCalled();
  });
});

describe('dropping a screenshot', () => {
  /**
   * Flow J writes the file before the document mentions it: `scene.json` on
   * disk must never point at something absent, and autosave can fire at any
   * moment after the reference is set.
   */
  it('writes the file, then hands the worker the bytes, then names it', async () => {
    const { editor, bridge, session, store } = editorOf();
    const order: string[] = [];
    vi.mocked(bridge.postAsset).mockImplementation(async (path) => {
      order.push('postAsset');
      return { path, size: 8, hash: REVISION };
    });
    session.putAsset.mockImplementation(() => order.push('putAsset'));
    store.subscribe(() => order.push('setFrameSource'));

    await editor.dropOnFrame(0, fileNamed('01.png'));

    expect(order).toEqual(['postAsset', 'putAsset', 'setFrameSource']);
  });

  it('points the frame at the path the server accepted', async () => {
    const { editor, store } = editorOf();

    await editor.dropOnFrame(1, fileNamed('hero.png'));

    expect(store.scene.frames[1]?.device?.source).toBe('shots/en-US/hero.png');
  });

  /** The bytes are already in the page; sending them is not a download. */
  it('does not fetch back what it just uploaded', async () => {
    const { editor, bridge } = editorOf();

    await editor.dropOnFrame(0, fileNamed('01.png'));

    expect(bridge.getAssetBytes).not.toHaveBeenCalled();
  });

  it('reports a refused upload instead of leaving the frame silently empty', async () => {
    const { editor } = editorOf(sceneOf('one'), {
      postAsset: vi.fn(async () => {
        throw new Error('403: not an image');
      }),
    });

    await editor.dropOnFrame(0, fileNamed('payload.exe'));

    expect(editor.hostErrors[0]?.message).toContain('not an image');
  });
});

describe('the file changing underneath', () => {
  it('adopts an external edit when there is nothing unsaved', () => {
    const { editor, externalEdit } = editorOf();

    externalEdit({ revision: THEIRS, body: JSON.stringify(sceneOf('elsewhere')) });

    expect(editor.scene.frames).toHaveLength(1);
    expect(editor.conflict).toBeUndefined();
  });

  /**
   * Phase 2 has no undo, so discarding either side silently is unrecoverable.
   */
  it('asks when there is unsaved work', () => {
    const { editor, store, externalEdit } = editorOf();
    store.setFrameSource(0, 'shots/en-US/mine.png');

    externalEdit({ revision: THEIRS, body: JSON.stringify(sceneOf('theirs')) });

    expect(editor.conflict?.revision).toBe(THEIRS);
    expect(editor.scene.frames).toHaveLength(2);
  });

  it('ignores a broadcast that will not parse rather than blanking the document', () => {
    const { editor, externalEdit } = editorOf();

    externalEdit({ revision: THEIRS, body: '{ half-written' });

    expect(editor.scene.frames).toHaveLength(2);
  });

  /**
   * The watcher validates the bytes as *any* well-formed JSON, because a file
   * bridge has to round-trip documents it does not understand. So the case
   * that actually reaches here is not a syntax error — it is a hand edit that
   * parses and is not a scene, and adopting it makes `frames` undefined in
   * every view that iterates them.
   */
  it.each([
    ['an empty object', '{}'],
    ['a list', '[]'],
    ['a bare null', 'null'],
    ['a scene whose frames are not a list', '{"version":1,"frames":{}}'],
  ])('ignores %s, which parses and is not a document', (_name, body) => {
    const { editor, externalEdit } = editorOf();

    externalEdit({ revision: THEIRS, body });

    expect(editor.scene.frames).toHaveLength(2);
    expect(editor.conflict).toBeUndefined();
  });

  it('takes the file on disk when asked to', () => {
    const { editor, store, externalEdit } = editorOf();
    store.setFrameSource(0, 'shots/en-US/mine.png');
    externalEdit({ revision: THEIRS, body: JSON.stringify(sceneOf('theirs')) });

    editor.keepTheirs();

    expect(editor.scene.frames).toHaveLength(1);
    expect(store.dirty).toBe(false);
    expect(editor.conflict).toBeUndefined();
  });

  /** An overwrite has to carry *their* revision, or the server refuses it. */
  it('overwrites against the revision on disk when asked to', async () => {
    const { editor, store, bridge, externalEdit } = editorOf();
    store.setFrameSource(0, 'shots/en-US/mine.png');
    externalEdit({ revision: THEIRS, body: JSON.stringify(sceneOf('theirs')) });

    await editor.keepMine();

    expect(bridge.putScene).toHaveBeenCalledWith(expect.anything(), THEIRS);
    expect(editor.conflict).toBeUndefined();
  });
});

describe('exporting', () => {
  it('reports progress while it runs and stops afterwards', async () => {
    const { editor, pool } = editorOf();
    pool.run.mockImplementation(async (_request, onProgress) => {
      onProgress?.({ device: 'iphone-6.9', frame: 1, total: 2 });
      return { written: 2, diagnostics: [] };
    });

    const running = editor.exportAll();
    await running;

    expect(editor.exporting).toBeUndefined();
  });

  it('shows what the export reported', async () => {
    const complaint: Diagnostic = {
      severity: 'error',
      path: '/frames/1/device/source',
      code: { code: 'missing-asset' },
      message: 'not uploaded',
    };
    const { editor, pool } = editorOf();
    pool.run.mockResolvedValue({ written: 0, diagnostics: [complaint] });

    await editor.exportAll();

    expect(editor.lastExport?.diagnostics).toEqual([complaint]);
  });

  /**
   * §11's point: a launch is every locale, and the browser was exporting one.
   * The pool is warmed once and reused — the faces and screenshots a worker
   * holds do not change between one locale's matrix and the next.
   */
  it('runs a matrix for every locale the document declares', async () => {
    const scene = { ...sceneOf('one'), output: { devices: ['iphone-6.9'], locales: ['en-US', 'ja-JP'] } };
    const { editor, pool } = editorOf(scene as Scene);
    pool.run.mockResolvedValue({ written: 1, diagnostics: [] });

    await editor.exportAll();

    expect(pool.warm).toHaveBeenCalledTimes(1);
    expect(pool.run.mock.calls.map(([request]) => request.locale)).toEqual(['en-US', 'ja-JP']);
    expect(editor.lastExport?.written).toBe(2);
  });

  /** Counted across the whole export: a bar that restarts is not progress. */
  it('counts progress across every locale rather than restarting', async () => {
    const scene = { ...sceneOf('one'), output: { devices: ['iphone-6.9'], locales: ['en-US', 'ja-JP'] } };
    const { editor, pool } = editorOf(scene as Scene);
    const seen: number[] = [];
    pool.run.mockImplementation(async (_request, onProgress) => {
      onProgress?.({ device: 'iphone-6.9', frame: 0, total: 1 });
      seen.push(editor.exporting?.frame ?? -1);
      return { written: 1, diagnostics: [] };
    });

    await editor.exportAll();

    expect(seen).toEqual([0, 1]);
  });

  /** N warmed WASM instances holding a full font set are not kept idle. */
  it('terminates the pool when the export is over', async () => {
    const { editor, pool } = editorOf();

    await editor.exportAll();

    expect(pool.cancel).toHaveBeenCalled();
  });

  /**
   * §3.3's pool is the fast path, not the only one. Phase 2's sequential export
   * stays in the codebase for a browser that will not give us workers — and the
   * substitution is announced, because an export that quietly takes eight times
   * as long is a bug report nobody can write.
   */
  it('falls back to the sequential path, audibly, when no worker will start', async () => {
    const { editor, session, pool } = editorOf();
    pool.warm.mockRejectedValue(new Error('Worker is not defined'));
    session.exportAll.mockResolvedValue({ written: 2, diagnostics: [] });

    await editor.exportAll();

    expect(session.exportAll).toHaveBeenCalledTimes(1);
    expect(editor.lastExport?.written).toBe(2);
    expect(editor.hostErrors[0]?.message).toContain('Worker is not defined');
  });

  /**
   * A pool that spawned nothing did not run the export — the sequential path
   * did. A note describing four workers beside it would be believed, and a
   * number in an error message that nobody can check is worse than none.
   */
  it('says nothing about a pool that never started', async () => {
    const { editor, session, pool } = editorOf();
    pool.sizing = { workers: 0, perWorker: 1024, ceiling: 4096, measured: false, automatic: true };
    pool.warm.mockRejectedValue(new Error('Worker is not defined'));
    session.exportAll.mockRejectedValue(new Error('the preview worker stopped'));

    await editor.exportAll();

    const reported = editor.hostErrors.map((error) => error.message).join(' ');
    expect(reported).toContain('stopped');
    expect(reported).not.toContain('workers');
  });

  /**
   * The export report is about files that were written; the diagnostics field
   * belongs to the running preview. Sharing one field means a single caption
   * edit erases what the export said about a set now sitting on disk.
   */
  it('keeps the export report when the preview repaints behind it', async () => {
    const complaint: Diagnostic = {
      severity: 'error',
      path: '/frames/1/device/source',
      code: { code: 'missing-asset' },
      message: 'not uploaded',
    };
    const { editor, session, pool } = editorOf();
    pool.run.mockResolvedValue({ written: 0, diagnostics: [complaint] });
    await editor.exportAll();

    session.onDiagnostics.mock.calls[0]?.[0]?.([]);

    expect(editor.lastExport?.diagnostics).toEqual([complaint]);
    expect(editor.diagnostics).toEqual([]);
  });

  it('reports a failed export rather than looking busy forever', async () => {
    const { editor, pool } = editorOf();
    pool.run.mockRejectedValue(new Error('every export worker stopped'));

    await editor.exportAll();

    expect(editor.exporting).toBeUndefined();
    expect(editor.hostErrors[0]?.message).toContain('stopped');
  });

  /**
   * An export that ran out of memory looks exactly like one that failed for any
   * other reason. The sizing is what tells them apart, and it is the one thing
   * a bug report cannot reconstruct afterwards.
   */
  it('carries what the pool decided into the failure it reports', async () => {
    const { editor, pool } = editorOf();
    pool.run.mockRejectedValue(new Error('every export worker stopped'));

    await editor.exportAll();

    expect(editor.hostErrors[0]?.message).toContain('2 workers');
    expect(editor.hostErrors[0]?.message).toContain('device memory assumed');
  });
});

describe('reading a diagnostic', () => {
  const at = (path: string): Diagnostic => ({
    severity: 'warning',
    path,
    code: { code: 'unknown-key' },
    message: 'x',
  });

  it('finds the frame a pointer names', () => {
    expect(frameOf(at('/frames/3/caption'))).toBe(3);
  });

  it('has no frame for a document-level pointer', () => {
    expect(frameOf(at('/output/devices'))).toBeUndefined();
  });

  it('groups complaints by the frame they belong to', () => {
    const { editor, session } = editorOf();
    const listener = session.onDiagnostics.mock.calls[0]?.[0];
    listener?.([at('/frames/0/caption'), at('/frames/1/caption'), at('/output')]);

    expect(editor.complaintsFor(1)).toHaveLength(1);
  });
});

function fileNamed(name: string): File {
  return new File([new Uint8Array([1, 2, 3])], name, { type: 'image/png' });
}
