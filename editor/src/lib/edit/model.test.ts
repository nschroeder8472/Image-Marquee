import { describe, expect, it, vi } from 'vitest';

import type { ManifestEntry } from '../manifest';
import type { PreviewMeta, RenderSession } from '../render';
import type { Scene } from '../scene/generated';
import { createSceneStore } from '../scene/store';
import { createEditModel } from './model';
import { isRejected } from './types';
import type { DragSession, Rejected } from './types';

const REVISION = 'a'.repeat(64);

function aScene(over: Partial<Scene> = {}): Scene {
  return {
    version: 1,
    output: { devices: ['iphone-6.9'] },
    frames: [
      { caption: { text: 'one' }, device: { source: 'shots/one.png', scale: 0.8 } },
      { caption: { text: 'two' }, device: { source: 'shots/two.png' } },
    ],
    ...over,
  };
}

const entry = (path: string, over: Partial<ManifestEntry> = {}): ManifestEntry => ({
  path,
  kind: 'numeric',
  label: path,
  group: 'device',
  order: 0,
  ...over,
});

const MANIFEST: ManifestEntry[] = [
  entry('/frames/*/device/scale', { style: true }),
  entry('/frames/*/device/pose', { kind: 'enum', semantic: 'preset', style: true }),
  entry('/frames/*/device/source', { kind: 'file' }),
  entry('/frames/*/caption/text', { kind: 'text', group: 'text' }),
  entry('/frames/*/caption/color', { kind: 'color', group: 'text', semantic: 'token', style: true }),
];

/**
 * A stand-in session. Built without a cast so the compiler reports an interface
 * that grew a method this does not answer.
 */
function fakeSession(overrides: Partial<RenderSession> = {}) {
  const meta: ((m: PreviewMeta) => void)[] = [];
  const session: RenderSession = {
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
    onPreviewMeta: vi.fn((listener: (m: PreviewMeta) => void) => {
      meta.push(listener);
      return () => {};
    }),
    dispose: vi.fn(),
    ...overrides,
  };

  return {
    session,
    /** A preview finished, carrying what layout worked out. */
    painted(computed: PreviewMeta['computed']) {
      for (const listener of meta) {
        listener({ bounds: {}, outlines: {}, computed });
      }
    },
  };
}

function model(scene = aScene(), overrides: Partial<RenderSession> = {}) {
  const store = createSceneStore(scene, REVISION);
  const { session, painted } = fakeSession(overrides);
  const edit = createEditModel({ store, session, manifest: MANIFEST });
  return { store, session, edit, painted };
}

/** Fails the test rather than returning a union the assertions cannot read. */
function dragging(started: DragSession | Rejected): DragSession {
  if (isRejected(started)) {
    throw new Error(`expected a session, got a rejection on ${started.path}`);
  }
  return started;
}

describe('selection', () => {
  it('starts empty', () => {
    const { edit } = model();

    expect(edit.selection).toEqual(new Set());
  });

  it('replaces what was selected', () => {
    const { edit } = model();
    edit.select(['/frames/0'], 'replace');

    edit.select(['/frames/1'], 'replace');

    expect(edit.selection).toEqual(new Set(['/frames/1']));
  });

  it('adds to what was selected, for shift-click', () => {
    const { edit } = model();
    edit.select(['/frames/0'], 'replace');

    edit.select(['/frames/1'], 'add');

    expect(edit.selection).toEqual(new Set(['/frames/0', '/frames/1']));
  });

  it('removes an already-selected path when toggling it', () => {
    const { edit } = model();
    edit.select(['/frames/0', '/frames/1'], 'replace');

    edit.select(['/frames/0'], 'toggle');

    expect(edit.selection).toEqual(new Set(['/frames/1']));
  });

  it('tells subscribers', () => {
    const { edit } = model();
    const seen = vi.fn();
    edit.subscribe(seen);

    edit.select(['/frames/0'], 'replace');

    expect(seen).toHaveBeenCalledWith(expect.objectContaining({ selection: new Set(['/frames/0']) }));
  });
});

describe('a discrete edit', () => {
  it('writes the value and becomes undoable', () => {
    const { store, edit } = model();

    edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 1.2 });

    expect(store.readAt('/frames/0/device/scale')).toBe(1.2);
    expect(edit.canUndo).toBe(true);
  });

  it('restores what was there before', () => {
    const { store, edit } = model();
    edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 1.2 });

    edit.undo();

    expect(store.readAt('/frames/0/device/scale')).toBe(0.8);
  });

  /** A slot that did not exist has to stop existing again, not become null. */
  it('removes a slot the edit created, when undone', () => {
    const { store, edit } = model();
    edit.apply({ t: 'set', path: '/frames/1/device/scale', value: 1.2 });

    edit.undo();

    expect(store.readAt('/frames/1/device/scale')).toBeUndefined();
    expect(store.readAt('/frames/1/device/source')).toBe('shots/two.png');
  });

  it('puts the value back on redo', () => {
    const { store, edit } = model();
    edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 1.2 });
    edit.undo();

    edit.redo();

    expect(store.readAt('/frames/0/device/scale')).toBe(1.2);
  });

  it('deletes what a delete intent names', () => {
    const { store, edit } = model();

    edit.apply({ t: 'delete', path: '/frames/0/device/scale' });

    expect(store.readAt('/frames/0/device/scale')).toBeUndefined();
    edit.undo();
    expect(store.readAt('/frames/0/device/scale')).toBe(0.8);
  });

  it('replaces the whole document as one command', () => {
    const { store, edit } = model();
    const replacement = aScene({ frames: [{ caption: { text: 'only' } }] });

    edit.apply({ t: 'replaceDocument', scene: replacement });

    expect(store.scene.frames).toHaveLength(1);
    edit.undo();
    expect(store.scene.frames).toHaveLength(2);
  });
});

/**
 * Capability 4's criterion: twenty drags, twenty undos, back to the starting
 * document byte for byte.
 */
describe('a gesture', () => {
  /**
   * *One* command, not one per update. Asserted by the stack going empty after
   * a single undo — a version that pushed per update would still restore the
   * opening value eventually, just not in one step.
   */
  it('coalesces every update into one command', () => {
    const { store, edit } = model();
    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));

    for (const value of [0.9, 1.0, 1.1, 1.2]) {
      drag.update(value);
    }
    drag.commit();
    expect(store.readAt('/frames/0/device/scale')).toBe(1.2);

    edit.undo();

    expect(store.readAt('/frames/0/device/scale')).toBe(0.8);
    expect(edit.canUndo).toBe(false);
  });

  it('moves the document while it runs, so the preview follows the pointer', () => {
    const { store, edit } = model();
    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));

    drag.update(0.95);

    expect(store.readAt('/frames/0/device/scale')).toBe(0.95);
  });

  it('adds nothing to the stack until it is committed', () => {
    const { edit } = model();
    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));

    drag.update(0.95);

    expect(edit.canUndo).toBe(false);
  });

  it('restores the opening value on abort, with no command', () => {
    const { store, edit } = model();
    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));
    drag.update(0.95);

    drag.abort();

    expect(store.readAt('/frames/0/device/scale')).toBe(0.8);
    expect(edit.canUndo).toBe(false);
  });

  it('returns to the starting document after twenty drags and twenty undos', () => {
    const { store, edit } = model();
    const before = JSON.stringify(store.scene);

    for (let step = 0; step < 20; step += 1) {
      const drag = dragging(edit.beginDrag('/frames/0/device/scale'));
      drag.update(0.5 + step / 100);
      drag.commit();
    }
    for (let step = 0; step < 20; step += 1) {
      edit.undo();
    }

    expect(JSON.stringify(store.scene)).toBe(before);
  });

  /** Flow O: a drag emits ~60 writes a second and none of them may reach disk. */
  it('holds autosave off for its whole life and releases it at the end', () => {
    const { store, edit } = model();

    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));
    expect(store.autosaveSuspended).toBe(true);

    drag.commit();
    expect(store.autosaveSuspended).toBe(false);
  });

  it('releases autosave on abort too', () => {
    const { store, edit } = model();
    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));

    drag.abort();

    expect(store.autosaveSuspended).toBe(false);
  });

  it('reports which path is being dragged while it runs', () => {
    const { edit } = model();
    const seen = vi.fn();
    edit.subscribe(seen);

    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));

    expect(seen).toHaveBeenCalledWith(
      expect.objectContaining({ dragging: '/frames/0/device/scale' }),
    );
    drag.commit();
    expect(seen).toHaveBeenLastCalledWith(expect.objectContaining({ dragging: null }));
  });
});

/**
 * §8.2. Touching a semantic value expands it silently and losslessly, and the
 * origin is recorded because expansion is lossy and nothing recomputes it.
 */
describe('touching a semantic value', () => {
  const withPose = () =>
    aScene({
      frames: [{ device: { source: 'shots/one.png', pose: 'iso-left' } }, { caption: { text: 'two' } }],
    });

  it('opens the gesture on the concrete value the last preview computed', () => {
    const { store, edit, painted } = model(withPose());
    painted({ '/frames/0/device/pose': { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } } });

    dragging(edit.beginDrag('/frames/0/device/pose'));

    expect(store.readAt('/frames/0/device/pose')).toEqual({
      rotateY: -12,
      rotateX: 4,
      rotateZ: 0,
      focal: 2000,
    });
  });

  it('records what the concrete value replaced', () => {
    const { store, edit, painted } = model(withPose());
    painted({ '/frames/0/device/pose': { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } } });

    dragging(edit.beginDrag('/frames/0/device/pose'));

    expect(store.readAt('/meta/origins/~1frames~10~1device~1pose')).toEqual({ preset: 'iso-left' });
  });

  it('undoes back to the preset, not to the angles it became', () => {
    const { store, edit, painted } = model(withPose());
    painted({ '/frames/0/device/pose': { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } } });
    const drag = dragging(edit.beginDrag('/frames/0/device/pose'));
    drag.update({ rotateY: -20, rotateX: 4, rotateZ: 0, focal: 2000 });
    drag.commit();

    edit.undo();

    expect(store.readAt('/frames/0/device/pose')).toBe('iso-left');
  });

  it('forgets the origin when the expansion is undone', () => {
    const { store, edit, painted } = model(withPose());
    painted({ '/frames/0/device/pose': { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } } });
    const drag = dragging(edit.beginDrag('/frames/0/device/pose'));
    drag.update({ rotateY: -20, rotateX: 4, rotateZ: 0, focal: 2000 });
    drag.commit();

    edit.undo();

    expect(store.readAt('/meta/origins/~1frames~10~1device~1pose')).toBeUndefined();
  });

  it('leaves no origin behind when the gesture is aborted', () => {
    const { store, edit, painted } = model(withPose());
    painted({ '/frames/0/device/pose': { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } } });

    dragging(edit.beginDrag('/frames/0/device/pose')).abort();

    expect(store.readAt('/frames/0/device/pose')).toBe('iso-left');
    expect(store.readAt('/meta/origins/~1frames~10~1device~1pose')).toBeUndefined();
  });

  it('leaves an already-concrete value alone', () => {
    const { store, edit } = model();

    dragging(edit.beginDrag('/frames/0/device/scale'));

    expect(store.readAt('/meta/origins/~1frames~10~1device~1scale')).toBeUndefined();
  });

  /**
   * The fallback, for a slot layout never computed. The gesture is live at
   * once — a caller that had to await could not open one on pointer-down.
   */
  it('falls back to a round trip when the preview did not compute the slot', async () => {
    const expandAt = vi.fn<RenderSession['expandAt']>(async () => ({
      value: { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } },
      provenance: { preset: 'iso-left' },
    }));
    const { store, edit } = model(withPose(), { expandAt });

    dragging(edit.beginDrag('/frames/0/device/pose'));
    await vi.waitFor(() => expect(expandAt).toHaveBeenCalled());

    expect(store.readAt('/frames/0/device/pose')).toEqual({
      rotateY: -12,
      rotateX: 4,
      rotateZ: 0,
      focal: 2000,
    });
  });

  /** An update during the round trip is applied, not dropped. */
  it('keeps what the pointer did while it was waiting for the answer', async () => {
    let land = (_: { value: { angles: unknown }; provenance: unknown }) => {};
    const expandAt = vi.fn<RenderSession['expandAt']>(
      () => new Promise((resolve) => (land = resolve as typeof land)),
    );
    const { store, edit } = model(withPose(), { expandAt });

    const drag = dragging(edit.beginDrag('/frames/0/device/pose'));
    drag.update({ rotateY: -30, rotateX: 0, rotateZ: 0, focal: 2000 });
    land({
      value: { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } },
      provenance: { preset: 'iso-left' },
    });
    await vi.waitFor(() =>
      expect(store.readAt('/frames/0/device/pose')).toEqual({
        rotateY: -30,
        rotateX: 0,
        rotateZ: 0,
        focal: 2000,
      }),
    );
  });

  it('leaves the document as it was when the expansion fails', async () => {
    const expandAt = vi.fn<RenderSession['expandAt']>(async () => {
      throw new Error('no value that can be expanded');
    });
    const { store, edit } = model(withPose(), { expandAt });

    dragging(edit.beginDrag('/frames/0/device/pose'));
    await vi.waitFor(() => expect(expandAt).toHaveBeenCalled());

    expect(store.readAt('/frames/0/device/pose')).toBe('iso-left');
  });

  /**
   * The buffer has to stop buffering. A promise that has already settled is
   * still truthy, so a gesture that kept checking it would write once when the
   * answer landed and then freeze under the pointer.
   */
  it('keeps following the pointer after the fallback answer lands', async () => {
    const expandAt = vi.fn<RenderSession['expandAt']>(async () => ({
      value: { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } },
      provenance: { preset: 'iso-left' },
    }));
    const { store, edit } = model(withPose(), { expandAt });
    const drag = dragging(edit.beginDrag('/frames/0/device/pose'));
    await vi.waitFor(() =>
      expect(store.readAt('/frames/0/device/pose')).not.toBe('iso-left'),
    );

    drag.update({ rotateY: -40, rotateX: 0, rotateZ: 0, focal: 2000 });

    expect(store.readAt('/frames/0/device/pose')).toEqual({
      rotateY: -40,
      rotateX: 0,
      rotateZ: 0,
      focal: 2000,
    });
  });

  /**
   * An origin says "a concrete value replaced a semantic one here". If the
   * expansion never produced one, that record would put a revert arrow on a
   * control nobody has touched.
   */
  it('takes back the origin it recorded when the expansion fails', async () => {
    const expandAt = vi.fn<RenderSession['expandAt']>(async () => {
      throw new Error('no value that can be expanded');
    });
    const { store, edit } = model(withPose(), { expandAt });

    const drag = dragging(edit.beginDrag('/frames/0/device/pose'));
    drag.update({ rotateY: -40, rotateX: 0, rotateZ: 0, focal: 2000 });
    // For the rejection to be handled, not merely for the call to be made: the
    // call happens synchronously inside `beginDrag`, and asserting on that
    // would test the state before the failure was dealt with.
    await vi.waitFor(() =>
      expect(store.readAt('/meta/origins/~1frames~10~1device~1pose')).toBeUndefined(),
    );
    drag.commit();

    expect(store.readAt('/meta/origins/~1frames~10~1device~1pose')).toBeUndefined();
    expect(store.readAt('/frames/0/device/pose')).toBe('iso-left');
    expect(edit.canUndo).toBe(false);
  });
});

/**
 * A gesture holds `before` from the moment it opened. A second edit landing on
 * the same slot before it commits would push a command whose `before` is a
 * half-dragged value, and undoing the pair would restore a position the pointer
 * passed through rather than the one it started from.
 */
/**
 * `computed` is keyed by path, and a path is a position. A frame reordered or
 * deleted underneath the cache leaves every key addressing a different element,
 * so an expansion would open a drag on the value of a frame that is no longer
 * there and write it into one that is.
 */
describe('the computed cache and a document that moved', () => {
  const twoPosed = () =>
    aScene({
      frames: [
        { device: { source: 'a.png', pose: 'flat' } },
        { device: { source: 'b.png', pose: 'iso-left' } },
      ],
    });

  const flat = { rotateY: 0, rotateX: 0, rotateZ: 0, focal: 2000 };
  const iso = { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 };

  it('does not open a drag on a deleted frame’s value', () => {
    const { store, edit, painted } = model(twoPosed());
    painted({
      '/frames/0/device/pose': { angles: flat },
      '/frames/1/device/pose': { angles: iso },
    });

    store.deleteFrame(0);
    dragging(edit.beginDrag('/frames/0/device/pose'));

    expect(store.readAt('/frames/0/device/pose')).not.toEqual(flat);
  });

  it('falls back to a round trip rather than guessing', () => {
    const expandAt = vi.fn<RenderSession['expandAt']>(async () => ({
      value: { angles: iso },
      provenance: { preset: 'iso-left' },
    }));
    const { store, edit, painted } = model(twoPosed(), { expandAt });
    painted({ '/frames/0/device/pose': { angles: flat } });

    store.deleteFrame(0);
    dragging(edit.beginDrag('/frames/0/device/pose'));

    expect(expandAt).toHaveBeenCalledWith(expect.any(String), '/frames/0/device/pose');
  });

  /** Its own writes must not throw away the cache the next drag depends on. */
  it('keeps the cache across its own edits', () => {
    const expandAt = vi.fn<RenderSession['expandAt']>(async () => {
      throw new Error('should not round-trip');
    });
    const { store, edit, painted } = model(twoPosed(), { expandAt });
    painted({ '/frames/1/device/pose': { angles: iso } });

    edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 1.5 });
    dragging(edit.beginDrag('/frames/1/device/pose'));

    expect(expandAt).not.toHaveBeenCalled();
    expect(store.readAt('/frames/1/device/pose')).toEqual(iso);
  });
});

describe('an edit arriving mid-gesture', () => {
  it('is ignored where it would collide with the gesture', () => {
    const { store, edit } = model();
    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));
    drag.update(1.1);

    edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 2 });

    expect(store.readAt('/frames/0/device/scale')).toBe(1.1);
  });

  it('counts a slot inside the dragged one as a collision', () => {
    const { store, edit, painted } = model(
      aScene({ frames: [{ device: { source: 'shots/one.png', pose: 'iso-left' } }] }),
    );
    painted({ '/frames/0/device/pose': { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } } });
    dragging(edit.beginDrag('/frames/0/device/pose'));

    edit.apply({ t: 'set', path: '/frames/0/device/pose/rotateY', value: 99 });

    expect(store.readAt('/frames/0/device/pose/rotateY')).toBe(-12);
  });

  it('lets an unrelated slot through', () => {
    const { store, edit } = model();
    const drag = dragging(edit.beginDrag('/frames/0/device/scale'));

    edit.apply({ t: 'set', path: '/frames/1/device/scale', value: 2 });

    expect(store.readAt('/frames/1/device/scale')).toBe(2);
    drag.commit();
  });
});

/** §8.2's revert arrow. */
describe('reverting to the origin', () => {
  const expanded = () => {
    const { store, edit, painted } = model(
      aScene({ frames: [{ device: { source: 'shots/one.png', pose: 'iso-left' } }] }),
    );
    painted({ '/frames/0/device/pose': { angles: { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 } } });
    const drag = dragging(edit.beginDrag('/frames/0/device/pose'));
    drag.update({ rotateY: -30, rotateX: 4, rotateZ: 0, focal: 2000 });
    drag.commit();
    return { store, edit };
  };

  it('restores the semantic form exactly', () => {
    const { store, edit } = expanded();

    edit.revertToOrigin('/frames/0/device/pose');

    expect(store.readAt('/frames/0/device/pose')).toBe('iso-left');
  });

  /** A value that is semantic again has nothing left to revert to. */
  it('forgets the origin it just used', () => {
    const { store, edit } = expanded();

    edit.revertToOrigin('/frames/0/device/pose');

    expect(store.readAt('/meta/origins/~1frames~10~1device~1pose')).toBeUndefined();
  });

  it('is itself undoable', () => {
    const { store, edit } = expanded();
    edit.revertToOrigin('/frames/0/device/pose');

    edit.undo();

    expect(store.readAt('/frames/0/device/pose')).toEqual({
      rotateY: -30,
      rotateX: 4,
      rotateZ: 0,
      focal: 2000,
    });
    expect(store.readAt('/meta/origins/~1frames~10~1device~1pose')).toEqual({ preset: 'iso-left' });
  });

  it('does nothing where no origin was ever recorded', () => {
    const { store, edit } = model();

    edit.revertToOrigin('/frames/0/device/scale');

    expect(store.readAt('/frames/0/device/scale')).toBe(0.8);
    expect(edit.canUndo).toBe(false);
  });
});

/** Flow R: two enforcement points, one data source. */
describe('locks', () => {
  const locked = (...paths: string[]) => model(aScene({ meta: { locks: paths } }));

  it('reports a locked path as locked', () => {
    const { edit } = locked('/frames/0/device/scale');

    expect(edit.isLocked('/frames/0/device/scale')).toBe(true);
  });

  /** Segment-aware, matching `JsonPointer::covers` in the domain crate. */
  it('covers everything beneath a locked element', () => {
    const { edit } = locked('/frames/0/device');

    expect(edit.isLocked('/frames/0/device/scale')).toBe(true);
  });

  it('does not let a locked frame cover a differently numbered one', () => {
    const { edit } = locked('/frames/1');

    expect(edit.isLocked('/frames/10/device/scale')).toBe(false);
  });

  it('refuses to open a gesture on a locked path', () => {
    const { edit } = locked('/frames/0/device/scale');

    const started = edit.beginDrag('/frames/0/device/scale');

    expect(isRejected(started)).toBe(true);
  });

  it('does not suspend autosave for a gesture it refused', () => {
    const { store, edit } = locked('/frames/0/device/scale');

    edit.beginDrag('/frames/0/device/scale');

    expect(store.autosaveSuspended).toBe(false);
  });

  it('ignores a discrete edit to a locked path', () => {
    const { store, edit } = locked('/frames/0/device/scale');

    edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 1.4 });

    expect(store.readAt('/frames/0/device/scale')).toBe(0.8);
    expect(edit.canUndo).toBe(false);
  });

  it('adds a lock and takes it away again', () => {
    const { store, edit } = model();

    edit.toggleLock('/frames/0/device/scale');
    expect(store.readAt('/meta/locks')).toEqual(['/frames/0/device/scale']);

    edit.toggleLock('/frames/0/device/scale');
    expect(store.readAt('/meta/locks')).toEqual([]);
  });

  it('is undoable, like every other edit', () => {
    const { store, edit } = model();

    edit.toggleLock('/frames/0/device/scale');
    edit.undo();

    expect(edit.isLocked('/frames/0/device/scale')).toBe(false);
    expect(store.readAt('/meta/locks')).toBeUndefined();
  });
});

/** Flow S. */
describe('bulk operations', () => {
  it('copies only what the manifest calls style', () => {
    const { edit } = model();

    const clip = edit.copyStyle('/frames/0');

    expect(clip.entries.map((found) => found.path)).toEqual(['device/scale']);
  });

  /** Pasting a style over eight frames must not give them all one screenshot. */
  it('leaves identity out of the clip', () => {
    const { edit } = model();

    const clip = edit.copyStyle('/frames/0');

    expect(clip.entries.map((found) => found.path)).not.toContain('device/source');
    expect(clip.entries.map((found) => found.path)).not.toContain('caption/text');
  });

  it('pastes onto another element', () => {
    const { store, edit } = model();

    edit.pasteStyle(edit.copyStyle('/frames/0'), ['/frames/1']);

    expect(store.readAt('/frames/1/device/scale')).toBe(0.8);
    expect(store.readAt('/frames/1/device/source')).toBe('shots/two.png');
  });

  /** A mis-aimed apply-to-all across eight frames must be one undo. */
  it('is a single command however many paths it wrote', () => {
    const { store, edit } = model();
    edit.applyToAll(edit.copyStyle('/frames/0'));

    edit.undo();

    expect(store.readAt('/frames/1/device/scale')).toBeUndefined();
    expect(edit.canUndo).toBe(false);
  });

  it('reaches every frame', () => {
    const { store, edit } = model();

    const result = edit.applyToAll(edit.copyStyle('/frames/0'));

    expect(result.written).toContain('/frames/1/device/scale');
    expect(store.readAt('/frames/1/device/scale')).toBe(0.8);
  });

  it('skips locked targets and says which', () => {
    const { store, edit } = model(aScene({ meta: { locks: ['/frames/1/device/scale'] } }));

    const result = edit.pasteStyle(edit.copyStyle('/frames/0'), ['/frames/1']);

    expect(result.skippedLocked).toEqual(['/frames/1/device/scale']);
    expect(result.written).toEqual([]);
    expect(store.readAt('/frames/1/device/scale')).toBeUndefined();
  });
});

/** Flow Q: the stack clears, announced, when the document is replaced. */
describe('invalidating the history', () => {
  it('leaves nothing to undo or redo', () => {
    const { edit } = model();
    edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 1.2 });

    edit.invalidateHistory('external-adopt');

    expect(edit.canUndo).toBe(false);
    expect(edit.canRedo).toBe(false);
  });

  it('says so rather than doing it quietly', () => {
    const store = createSceneStore(aScene(), REVISION);
    const { session } = fakeSession();
    const told = vi.fn();
    const edit = createEditModel({ store, session, manifest: MANIFEST, onHistoryInvalidated: told });

    edit.invalidateHistory('conflict-resolved');

    expect(told).toHaveBeenCalledWith('conflict-resolved');
  });
});

/**
 * The §8.4 criterion, asserted directly: two surfaces, one funnel, identical
 * JSON. A gizmo drag and a numeric field entry are the two paths that exist.
 */
describe('two surfaces editing the same property', () => {
  it('produce the same document', () => {
    const byField = model();
    byField.edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 1.25 });

    const byGizmo = model();
    const drag = dragging(byGizmo.edit.beginDrag('/frames/0/device/scale'));
    drag.update(1.1);
    drag.update(1.25);
    drag.commit();

    expect(JSON.stringify(byGizmo.store.scene)).toBe(JSON.stringify(byField.store.scene));
  });

  it('produce the same document after undoing each', () => {
    const byField = model();
    byField.edit.apply({ t: 'set', path: '/frames/0/device/scale', value: 1.25 });
    byField.edit.undo();

    const byGizmo = model();
    const drag = dragging(byGizmo.edit.beginDrag('/frames/0/device/scale'));
    drag.update(1.25);
    drag.commit();
    byGizmo.edit.undo();

    expect(JSON.stringify(byGizmo.store.scene)).toBe(JSON.stringify(byField.store.scene));
  });
});
