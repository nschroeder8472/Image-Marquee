import { describe, expect, it, vi } from 'vitest';

import { createEditModel } from '../edit';
import type { ManifestEntry } from '../manifest';
import type { PreviewMeta, RenderSession } from '../render';
import { createSceneStore } from '../scene/store';
import type { Rect, Scene } from '../scene/generated';
import { createCanvasInteraction } from './interaction';

const REVISION = 'a'.repeat(64);
const rect = (x: number, y: number, w: number, h: number): Rect => ({ x, y, w, h });

const entry = (path: string, over: Partial<ManifestEntry> = {}): ManifestEntry => ({
  path,
  kind: 'numeric',
  label: path,
  group: 'device',
  order: 0,
  ...over,
});

const MANIFEST: ManifestEntry[] = [
  entry('/frames/*/device/position', { kind: 'position', semantic: 'named-region' }),
  entry('/frames/*/device/scale'),
  entry('/frames/*/device/pose', { kind: 'enum', semantic: 'preset' }),
  entry('/frames/*/caption/rotation'),
];

const BOUNDS: Record<string, Rect> = {
  '/frames/0': rect(0, 0, 400, 800),
  '/frames/0/device': rect(100, 200, 200, 400),
  '/frames/0/caption': rect(120, 700, 160, 40),
};

function build(scene?: Partial<Scene>) {
  const store = createSceneStore(
    {
      version: 1,
      frames: [{ device: { source: 'a.png', scale: 1, position: { x: 100, y: 200 } } }],
      ...scene,
    } as Scene,
    REVISION,
  );
  let notify: (meta: PreviewMeta) => void = () => {};
  const session = {
    onPreviewMeta: vi.fn((listener: (meta: PreviewMeta) => void) => {
      notify = listener;
      return () => {};
    }),
    expandAt: vi.fn(async () => {
      throw new Error('not part of this test');
    }),
  } as unknown as RenderSession;

  const edit = createEditModel({ store, session, manifest: MANIFEST });
  const canvas = createCanvasInteraction(edit);
  canvas.setBounds(BOUNDS);

  return {
    store,
    edit,
    canvas,
    painted: (computed: PreviewMeta['computed']) =>
      notify({ bounds: BOUNDS, outlines: {}, computed }),
  };
}

describe('moving an element', () => {
  it('writes the position it was dragged to', () => {
    const { store, canvas } = build();

    canvas.beginHandleDrag('move', '/frames/0/device', { x: 150, y: 250 });
    canvas.dragTo({ x: 170, y: 280 });
    canvas.endDrag();

    expect(store.readAt('/frames/0/device/position')).toEqual({ x: 120, y: 230 });
  });

  /** The whole gesture is one command, exactly as a rail drag is. */
  it('leaves one undo behind, however far it was dragged', () => {
    const { store, edit, canvas } = build();

    canvas.beginHandleDrag('move', '/frames/0/device', { x: 150, y: 250 });
    for (const step of [160, 170, 180, 190]) {
      canvas.dragTo({ x: step, y: 250 });
    }
    canvas.endDrag();
    edit.undo();

    expect(store.readAt('/frames/0/device/position')).toEqual({ x: 100, y: 200 });
    expect(edit.canUndo).toBe(false);
  });

  /**
   * Selecting is a pointer-down, and a pointer-down opens a move so that
   * dragging is one gesture rather than two. A click that never moved must not
   * write: it would pin the position layout was deciding, and autosave would
   * put that on disk — clicking to look at something is not an edit.
   */
  it('writes nothing when the pointer never moved', () => {
    const { store, edit, canvas } = build({
      frames: [{ device: { source: 'a.png' } }],
    });

    canvas.beginHandleDrag('move', '/frames/0/device', { x: 150, y: 250 });
    canvas.endDrag();

    expect(store.readAt('/frames/0/device/position')).toBeUndefined();
    expect(edit.canUndo).toBe(false);
  });

  it('writes nothing when the pointer only jittered', () => {
    const { store, edit, canvas } = build({
      frames: [{ device: { source: 'a.png' } }],
    });

    canvas.beginHandleDrag('move', '/frames/0/device', { x: 150, y: 250 });
    canvas.dragTo({ x: 152, y: 251 });
    canvas.endDrag();

    expect(store.readAt('/frames/0/device/position')).toBeUndefined();
    expect(edit.canUndo).toBe(false);
  });

  it('releases autosave even when it wrote nothing', () => {
    const { store, canvas } = build();

    canvas.beginHandleDrag('move', '/frames/0/device', { x: 150, y: 250 });
    canvas.endDrag();

    expect(store.autosaveSuspended).toBe(false);
  });

  it('puts it back when the gesture is abandoned', () => {
    const { store, canvas } = build();

    canvas.beginHandleDrag('move', '/frames/0/device', { x: 150, y: 250 });
    canvas.dragTo({ x: 300, y: 400 });
    canvas.cancelDrag();

    expect(store.readAt('/frames/0/device/position')).toEqual({ x: 100, y: 200 });
  });

  it('refuses to open on a locked element', () => {
    const { canvas } = build({ meta: { locks: ['/frames/0/device/position'] } });

    expect(canvas.beginHandleDrag('move', '/frames/0/device', { x: 150, y: 250 })).toBe(false);
  });

  it('refuses on an element with no published rect', () => {
    const { canvas } = build();

    expect(canvas.beginHandleDrag('move', '/frames/9/device', { x: 0, y: 0 })).toBe(false);
  });

  it('reports the guides it is showing while a drag is live', () => {
    const { canvas } = build();

    canvas.beginHandleDrag('move', '/frames/0/device', { x: 150, y: 250 });
    // 200 wide in a 400 frame: centred means x=100, which it already is.
    canvas.dragTo({ x: 152, y: 250 });

    expect(canvas.guides.length).toBeGreaterThan(0);
    canvas.endDrag();
    expect(canvas.guides).toEqual([]);
  });
});

describe('scaling and rotating', () => {
  it('scales a device by how far the pointer moved from its centre', () => {
    const { store, canvas } = build();

    // The device spans 100…300 × 200…600, so its centre is (200, 400).
    canvas.beginHandleDrag('scale-corner', '/frames/0/device', { x: 300, y: 400 });
    canvas.dragTo({ x: 400, y: 400 });
    canvas.endDrag();

    expect(store.readAt('/frames/0/device/scale')).toBe(2);
  });

  /**
   * Started from what the document holds, not from the type's default. With a
   * fixture at `scale: 1` a version reading only the preview cache passes this
   * by coincidence, which is why the fixture is not 1.
   */
  it('scales from the value the element already had', () => {
    const { store, canvas } = build({
      frames: [{ device: { source: 'a.png', scale: 0.5, position: { x: 100, y: 200 } } }],
    });

    canvas.beginHandleDrag('scale-corner', '/frames/0/device', { x: 300, y: 400 });
    canvas.dragTo({ x: 400, y: 400 });
    canvas.endDrag();

    expect(store.readAt('/frames/0/device/scale')).toBe(1);
  });

  /**
   * A turned device's bounding box has a different centre from the device, so
   * a gesture measured from the box would scale and spin about a point that is
   * not the thing being dragged. The published corners are what the centre now
   * comes from.
   */
  it('scales a turned device about the middle of its shape, not of its box', () => {
    const { store, canvas } = build();
    // Same box as BOUNDS gives (centre 200, 400), corners pushed so the shape's
    // own middle sits at (200, 500) instead.
    canvas.setOutlines({
      '/frames/0/device': [
        { x: 100, y: 300 },
        { x: 300, y: 300 },
        { x: 300, y: 700 },
        { x: 100, y: 700 },
      ],
    });

    canvas.beginHandleDrag('scale-corner', '/frames/0/device', { x: 300, y: 500 });
    canvas.dragTo({ x: 400, y: 500 });
    canvas.endDrag();

    // 200px from the shape's centre, up from 100px: exactly double. Measured
    // from the box's centre the same drag is a different ratio.
    expect(store.readAt('/frames/0/device/scale')).toBe(2);
  });

  it('falls back to the box for an element that published no corners', () => {
    const { store, canvas } = build();

    canvas.setOutlines({});
    canvas.beginHandleDrag('scale-corner', '/frames/0/device', { x: 300, y: 400 });
    canvas.dragTo({ x: 400, y: 400 });
    canvas.endDrag();

    expect(store.readAt('/frames/0/device/scale')).toBe(2);
  });

  it('turns a text block by the angle the pointer swept', () => {
    const { store, canvas } = build({
      frames: [{ caption: { text: 'one', rotation: 5 }, device: { source: 'a.png' } }],
    });

    canvas.beginHandleDrag('rotate', '/frames/0/caption', { x: 300, y: 720 });
    canvas.dragTo({ x: 200, y: 620 });
    canvas.endDrag();

    // Swept a quarter turn anticlockwise from the 5° it was already at.
    expect(store.readAt('/frames/0/caption/rotation')).toBeCloseTo(-85, 0);
  });
});

/**
 * The reason a handle writes an object rather than a leaf: yaw and pitch move
 * together, so the gizmo has to be one command rather than two.
 */
describe('the tilt gizmo', () => {
  it('writes both angles from one gesture', () => {
    const { store, canvas, painted } = build({
      frames: [{ device: { source: 'a.png', pose: 'iso-left' } }],
    });
    painted({
      '/frames/0/device/pose': { angles: { rotateY: 0, rotateX: 0, rotateZ: 0, focal: 2000 } },
    });

    canvas.beginHandleDrag('tilt-gizmo', '/frames/0/device', { x: 200, y: 400 });
    canvas.dragTo({ x: 300, y: 300 });
    canvas.endDrag();

    const pose = store.readAt('/frames/0/device/pose') as Record<string, number>;
    expect(pose['rotateY']).toBeGreaterThan(0);
    expect(pose['rotateX']).toBeGreaterThan(0);
  });

  it('is a single undo, not one per angle', () => {
    const { store, edit, canvas, painted } = build({
      frames: [{ device: { source: 'a.png', pose: 'iso-left' } }],
    });
    painted({
      '/frames/0/device/pose': { angles: { rotateY: 0, rotateX: 0, rotateZ: 0, focal: 2000 } },
    });

    canvas.beginHandleDrag('tilt-gizmo', '/frames/0/device', { x: 200, y: 400 });
    canvas.dragTo({ x: 300, y: 300 });
    canvas.endDrag();
    edit.undo();

    // §8.2: back to the preset, because that is what expansion replaced.
    expect(store.readAt('/frames/0/device/pose')).toBe('iso-left');
    expect(edit.canUndo).toBe(false);
  });

  it('has nothing to write on a text block', () => {
    const { canvas } = build();

    expect(canvas.beginHandleDrag('tilt-gizmo', '/frames/0/caption', { x: 0, y: 0 })).toBe(false);
  });
});

/**
 * §8.3 asks for edge handles on a box, and `BoxSpec` gives a `fit` rather than
 * a width — so there is no slot for one to drag. Saying so beats a handle that
 * moves and changes nothing.
 */
describe('the edge handle', () => {
  it('reports that it has no property to write', () => {
    const { canvas } = build();

    expect(canvas.beginHandleDrag('resize-edge', '/frames/0/caption', { x: 0, y: 0 })).toBe(false);
  });
});

describe('nudging', () => {
  it('moves by whatever the caller asked for', () => {
    const { store, canvas } = build();

    canvas.nudge(['/frames/0/device'], 1, 0);

    expect(store.readAt('/frames/0/device/position')).toEqual({ x: 101, y: 200 });
  });

  /**
   * Twenty arrow presses are twenty decisions. Collapsing them would make the
   * twentieth undo discard all of them.
   */
  it('leaves one command per press', () => {
    const { store, edit, canvas } = build();

    canvas.nudge(['/frames/0/device'], 1, 0);
    canvas.nudge(['/frames/0/device'], 1, 0);
    edit.undo();

    expect(store.readAt('/frames/0/device/position')).toEqual({ x: 101, y: 200 });
  });

  it('skips a locked element', () => {
    const { store, canvas } = build({
      meta: { locks: ['/frames/0/device/position'] },
      frames: [{ device: { source: 'a.png', position: { x: 100, y: 200 } } }],
    });

    canvas.nudge(['/frames/0/device'], 1, 0);

    expect(store.readAt('/frames/0/device/position')).toEqual({ x: 100, y: 200 });
  });

  it('moves every selected element', () => {
    const { store, canvas } = build({
      frames: [
        { device: { source: 'a.png', position: { x: 100, y: 200 } } },
        { device: { source: 'b.png', position: { x: 10, y: 20 } } },
      ],
    });

    canvas.nudge(['/frames/0/device', '/frames/1/device'], 0, 10);

    expect(store.readAt('/frames/0/device/position')).toEqual({ x: 100, y: 210 });
    expect(store.readAt('/frames/1/device/position')).toEqual({ x: 10, y: 30 });
  });
});
