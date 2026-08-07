import { describe, expect, it, vi } from 'vitest';

import type { PaletteSuggestion, RenderSession } from '../render';
import { createPaletteAction, defaultSource } from './palette';
import type { EditIntent, EditModel } from './types';

const SUGGESTION: PaletteSuggestion = {
  bg: { color: '#0B1020', source: 'dominant' },
  text: { color: '#FFFFFF', source: 'contrast' },
  accent: { color: '#5B8CFF', source: 'accent' },
  muted: { color: '#9AA6C4', source: 'contrast' },
};

/**
 * Doubles built without casts, so the compiler reports an interface that grew a
 * method they do not answer — the rule `pool.test.ts` states for the bridge. A
 * cast would keep these compiling while the palette action called something
 * that no longer exists.
 */
function unused<T>(name: string) {
  return vi.fn((): T => {
    throw new Error(`${name} is not part of this test`);
  });
}

function editModel(locked: string[] = [], values: Record<string, unknown> = {}) {
  const applied: EditIntent[] = [];
  const model: EditModel = {
    selection: new Set<string>(),
    canUndo: false,
    canRedo: false,
    select: unused('select'),
    beginDrag: unused('beginDrag'),
    undo: unused('undo'),
    redo: unused('redo'),
    invalidateHistory: unused('invalidateHistory'),
    toggleLock: unused('toggleLock'),
    copyStyle: unused('copyStyle'),
    pasteStyle: unused('pasteStyle'),
    applyToAll: unused('applyToAll'),
    revertToOrigin: unused('revertToOrigin'),
    displayAt: unused('displayAt'),
    originAt: unused('originAt'),
    subscribe: unused('subscribe'),
    dispose: unused('dispose'),
    apply: vi.fn((intent: EditIntent) => {
      applied.push(intent);
    }),
    isLocked: vi.fn((path: string) => locked.includes(path)),
    valueAt: vi.fn((path: string) => values[path]),
  };

  return { model, applied };
}

function session(): RenderSession {
  return {
    registerSurfaces: unused('registerSurfaces'),
    releaseSurface: unused('releaseSurface'),
    ensureFonts: unused('ensureFonts'),
    ensureAssets: unused('ensureAssets'),
    putAsset: unused('putAsset'),
    ensureStrings: unused('ensureStrings'),
    resizeSurface: unused('resizeSurface'),
    requestPreview: unused('requestPreview'),
    exportAll: unused('exportAll'),
    expandAt: unused('expandAt'),
    validate: unused('validate'),
    templates: unused('templates'),
    applyTemplate: unused('applyTemplate'),
    renderThumbnail: unused('renderThumbnail'),
    onDiagnostics: unused('onDiagnostics'),
    onPreviewMeta: unused('onPreviewMeta'),
    onHostError: unused('onHostError'),
    dispose: unused('dispose'),
    suggestPalette: vi.fn(async () => SUGGESTION),
  };
}

describe('the palette action', () => {
  it('proposes a palette from the screenshot it is given', async () => {
    const renderer = session();
    const { model } = editModel();
    const action = createPaletteAction(renderer, model);

    const proposed = await action.suggest('shots/01.png');

    expect(proposed).toEqual(SUGGESTION);
    expect(renderer.suggestPalette).toHaveBeenCalledWith('shots/01.png');
  });

  it('writes all four entries where nothing is locked', () => {
    const { model, applied } = editModel();
    const action = createPaletteAction(session(), model);

    const result = action.commit(SUGGESTION);

    expect(result.written).toEqual([
      '/theme/palette/bg',
      '/theme/palette/text',
      '/theme/palette/accent',
      '/theme/palette/muted',
    ]);
    expect(applied.map((intent) => intent.t)).toEqual(['set', 'set', 'set', 'set']);
  });

  it('writes the hex the renderer proposed, not a colour of its own', () => {
    const { model, applied } = editModel();
    const action = createPaletteAction(session(), model);

    action.commit(SUGGESTION);

    expect(applied[0]).toEqual({ t: 'set', path: '/theme/palette/bg', value: '#0B1020' });
  });

  it('skips a locked entry and names it', () => {
    const { model, applied } = editModel(['/theme/palette/accent']);
    const action = createPaletteAction(session(), model);

    const result = action.commit(SUGGESTION);

    // §8.5: a pinned accent is one the author tuned against their own brand,
    // which is exactly the value an extracted palette would overwrite.
    expect(result.skippedLocked).toEqual(['/theme/palette/accent']);
    expect(applied.map((intent) => (intent as { path: string }).path)).not.toContain(
      '/theme/palette/accent',
    );
  });

  it('writes nothing at all when every entry is locked', () => {
    const { model, applied } = editModel([
      '/theme/palette/bg',
      '/theme/palette/text',
      '/theme/palette/accent',
      '/theme/palette/muted',
    ]);
    const action = createPaletteAction(session(), model);

    const result = action.commit(SUGGESTION);

    expect(applied).toHaveLength(0);
    expect(result.written).toHaveLength(0);
    expect(result.skippedLocked).toHaveLength(4);
  });
});

describe('the default palette source', () => {
  it('is the first frame’s screenshot', () => {
    const { model } = editModel([], { '/frames/0/device/source': 'shots/01.png' });

    expect(defaultSource(model)).toBe('shots/01.png');
  });

  it('is nothing where no frame names one yet', () => {
    const { model } = editModel();

    // Reported by the caller rather than guessed at: there is no screenshot to
    // read a palette from, and inventing one would theme the set to an image
    // that is not in it.
    expect(defaultSource(model)).toBeNull();
  });
});
