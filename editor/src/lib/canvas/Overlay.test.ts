/**
 * The selection layer, through a real mounted component.
 *
 * What is only observable here is the *join*: the overlay reads the editor's
 * reactive mirror of `outlines`, and the interaction model it hit-tests through
 * is deliberately not reactive. Reading the model's own field instead computes
 * once at mount — when no preview has landed and the maps are empty — and never
 * again, which is a whole selection layer that is silently missing with both
 * halves passing their own unit tests. That defect has happened on this exact
 * pair of objects before, for `bounds`.
 */

import { flushSync, mount } from 'svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { ProjectBridge } from '../bridge';
import type { PreviewMeta, RenderSession } from '../render';
import { createSceneStore } from '../scene';
import type { DeviceSpec, Quad, Rect, Scene } from '../scene/generated';
import { Editor } from '../app/editor.svelte';
import Overlay from './Overlay.svelte';

const REVISION = 'a'.repeat(64);

const IPHONE = {
  id: 'iphone-6.9',
  label: 'iPhone 16 Pro Max (6.9")',
  screen: { w: 1320, h: 2868 },
} as unknown as DeviceSpec;

const FRAME: Rect = { x: 0, y: 0, w: 400, h: 800 };
const DEVICE_BOX: Rect = { x: 100, y: 200, w: 200, h: 400 };

/** A device turned about 20°: inside its box, and nowhere near axis-aligned. */
const TURNED: Quad = [
  { x: 150, y: 200 },
  { x: 300, y: 250 },
  { x: 250, y: 600 },
  { x: 100, y: 550 },
];

const CAPTION_BOX: Rect = { x: 120, y: 660, w: 160, h: 40 };

const BOUNDS: Record<string, Rect> = {
  '/frames/0': FRAME,
  '/frames/0/device': DEVICE_BOX,
  '/frames/0/caption': CAPTION_BOX,
};

/**
 * A stand-in session, built without a cast so the compiler reports an interface
 * that grew a method this double does not answer.
 */
function fakeSession() {
  const listeners: ((meta: PreviewMeta) => void)[] = [];

  const session = {
    registerSurfaces: vi.fn(),
    releaseSurface: vi.fn(),
    ensureFonts: vi.fn(async () => {}),
    ensureAssets: vi.fn(async () => {}),
    putAsset: vi.fn(),
    ensureStrings: vi.fn(async () => {}),
    resizeSurface: vi.fn(),
    requestPreview: vi.fn(),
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
    onDiagnostics: vi.fn(() => () => {}),
    onHostError: vi.fn(() => () => {}),
    onPreviewMeta: vi.fn((listener: (meta: PreviewMeta) => void) => {
      listeners.push(listener);
      return () => {};
    }),
    dispose: vi.fn(),
  } satisfies RenderSession;

  return {
    session,
    /** A preview finished, carrying the shapes it laid out. */
    painted(outlines: Record<string, Quad>) {
      for (const listener of listeners) {
        listener({ bounds: BOUNDS, outlines, computed: {} });
      }
      flushSync();
    },
  };
}

function fakeBridge(): ProjectBridge {
  return {
    getProject: vi.fn(),
    getScene: vi.fn(),
    putScene: vi.fn(async () => ({ kind: 'saved' as const, revision: REVISION })),
    listAssets: vi.fn(async () => []),
    getAssetBytes: vi.fn(async () => new ArrayBuffer(8)),
    postAsset: vi.fn(async (path: string) => ({ path, size: 8, hash: REVISION })),
    listFonts: vi.fn(async () => []),
    getFontBytes: vi.fn(async () => new ArrayBuffer(8)),
    getStrings: vi.fn(async () => '{}'),
    postExport: vi.fn(async () => {}),
    postContactSheet: vi.fn(async () => {}),
    watchScene: vi.fn(() => () => {}),
  };
}

function mounted() {
  const scene = {
    version: 1,
    output: { devices: ['iphone-6.9'], locales: ['en-US'] },
    frames: [{ caption: { text: 'one' }, device: { source: 'a.png' } }],
  } as Scene;
  const { session, painted } = fakeSession();
  const editor = new Editor({
    project: { scene_path: 'scene.json', devices: [IPHONE], font_index: [] },
    store: createSceneStore(scene, REVISION),
    bridge: fakeBridge(),
    session,
  });

  const target = document.createElement('div');
  document.body.append(target);
  mount(Overlay, { target, props: { editor, frame: 0 } });
  flushSync();

  return { editor, painted, target };
}

/** The `points` of every outline the overlay drew, in the order it drew them. */
function polygons(target: HTMLElement): string[] {
  return [...target.querySelectorAll('polygon')].map((shape) => shape.getAttribute('points') ?? '');
}

function corners(points: string): { x: number; y: number }[] {
  return points
    .split(' ')
    .filter(Boolean)
    .map((pair) => {
      const [x, y] = pair.split(',').map(Number);
      return { x: x ?? 0, y: y ?? 0 };
    });
}

beforeEach(() => {
  document.body.replaceChildren();
});

describe('the outline the overlay draws', () => {
  it('draws nothing before a preview has published anything', () => {
    const { target } = mounted();

    expect(polygons(target)).toHaveLength(0);
  });

  /**
   * The reactive join. If the overlay read the interaction model's own field
   * instead of the editor's mirror, this stays empty forever — and every unit
   * test on either side still passes.
   */
  it('draws an outline once a preview publishes one', () => {
    const { painted, target } = mounted();

    painted({});

    // The device and the caption; the frame itself is what they sit in.
    expect(polygons(target)).toHaveLength(2);
  });

  it('traces the published corners for a turned device', () => {
    const { painted, target } = mounted();

    painted({ '/frames/0/device': TURNED });

    const drawn = corners(polygons(target)[0] ?? '');
    // Percentages of a 400×800 frame: the quad, not the box around it.
    expect(drawn).toEqual([
      { x: 37.5, y: 25 },
      { x: 75, y: 31.25 },
      { x: 62.5, y: 75 },
      { x: 25, y: 68.75 },
    ]);
  });

  it('traces the rect for an element that published no corners', () => {
    const { painted, target } = mounted();

    painted({});

    const drawn = corners(polygons(target)[0] ?? '');
    expect(drawn.map((corner) => corner.y)).toEqual([25, 25, 75, 75]);
  });
});

describe('the handles the overlay pins', () => {
  function grips(target: HTMLElement): HTMLElement[] {
    return [...target.querySelectorAll<HTMLElement>('button.handle')];
  }

  it('shows no handles until something is selected', () => {
    const { painted, target } = mounted();

    painted({ '/frames/0/device': TURNED });

    expect(grips(target)).toHaveLength(0);
  });

  it('pins the scale grip to the shape’s own corner', () => {
    const { editor, painted, target } = mounted();
    editor.edit.select(['/frames/0/device'], 'replace');

    painted({ '/frames/0/device': TURNED });

    const scale = grips(target).find((grip) => grip.getAttribute('aria-label') === 'Scale');
    // Corner 2 of TURNED is (250, 600) — 62.5% across, 75% down.
    expect(scale?.style.left).toBe('62.5%');
    expect(scale?.style.top).toBe('75%');
  });

  /**
   * The standoff is applied in client pixels along the outward direction, which
   * is what keeps a handle the same size and gap at any zoom.
   */
  it('pushes each handle clear of the shape in client pixels', () => {
    const { editor, painted, target } = mounted();
    editor.edit.select(['/frames/0/device'], 'replace');

    painted({ '/frames/0/device': TURNED });

    for (const grip of grips(target)) {
      expect(grip.style.transform).toMatch(/translate\(-50%, -50%\) translate\(-?[\d.]+px, -?[\d.]+px\)/);
    }
  });

  it('gives a device all three grips, and a caption only two', () => {
    const { editor, painted, target } = mounted();
    editor.edit.select(['/frames/0/device'], 'replace');
    painted({ '/frames/0/device': TURNED });

    expect(grips(target).map((grip) => grip.getAttribute('aria-label'))).toEqual([
      'Scale',
      'Rotate',
      'Tilt',
    ]);

    editor.edit.select(['/frames/0/caption'], 'replace');
    flushSync();

    // A caption has no pose to tilt — and the list is walked rather than
    // counted, so an empty one cannot pass this by saying nothing.
    expect(grips(target).map((grip) => grip.getAttribute('aria-label'))).toEqual([
      'Scale',
      'Rotate',
    ]);
  });
});
