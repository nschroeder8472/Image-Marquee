/**
 * The rail, mounted for real.
 *
 * The claim worth proving here is the one the whole phase rests on: the rail is
 * a *projection of the manifest*, not a hand-authored panel. So these mount the
 * real component against the real generated manifest and ask whether selecting
 * something produces controls for it — which is constraint #8 seen from the end
 * a person looks at.
 */

import { flushSync, mount } from 'svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { ProjectBridge } from '../bridge';
import type { RenderSession } from '../render';
import { createSceneStore } from '../scene';
import type { DeviceSpec, Scene } from '../scene/generated';
import { Editor } from '../app/editor.svelte';
import Inspector from './Inspector.svelte';

const REVISION = 'a'.repeat(64);

const IPHONE = {
  id: 'iphone-6.9',
  label: 'iPhone 16 Pro Max (6.9")',
  screen: { w: 1320, h: 2868 },
} as unknown as DeviceSpec;

function aScene(): Scene {
  return {
    version: 1,
    output: { devices: ['iphone-6.9'], locales: ['en-US'] },
    theme: { fonts: { display: { family: 'Inter' } }, palette: { accent: '#5B8CFF' } },
    frames: [
      { caption: { text: 'one' }, device: { source: 'shots/one.png', scale: 0.8 } },
      { caption: { text: 'two' }, device: { source: 'shots/two.png' } },
    ],
  } as Scene;
}

function fakeSession(): RenderSession {
  return {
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
    onPreviewMeta: vi.fn(() => () => {}),
    dispose: vi.fn(),
  } satisfies RenderSession;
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
  const store = createSceneStore(aScene(), REVISION);
  const editor = new Editor({
    project: { scene_path: 'scene.json', devices: [IPHONE], font_index: [] },
    store,
    bridge: fakeBridge(),
    session: fakeSession(),
  });

  const target = document.createElement('div');
  document.body.append(target);
  mount(Inspector, { target, props: { editor } });
  flushSync();

  return { editor, store, target };
}

const labels = (target: HTMLElement) =>
  [...target.querySelectorAll('.control .name')].map((node) => node.textContent?.trim() ?? '');

beforeEach(() => {
  document.body.replaceChildren();
});

describe('with nothing selected', () => {
  it('says so rather than showing an empty rail', () => {
    const { target } = mounted();

    expect(target.textContent).toContain('Select a frame');
  });
});

describe('with a device selected', () => {
  it('renders controls for it, from the manifest alone', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    expect(labels(target)).toContain('Pose preset');
    expect(labels(target)).toContain('Scale');
  });

  /** §8.3's inventory, reached without anyone writing a device panel. */
  it('covers the properties §8.3 names for a device', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    for (const control of ['Tilt (Y)', 'Pitch (X)', 'Roll (Z)', 'Perspective', 'Thickness']) {
      expect(labels(target)).toContain(control);
    }
  });

  it('leaves out controls belonging to another element', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    expect(labels(target)).not.toContain('Text');
  });

  it('follows the selection when it moves', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();
    editor.edit.select(['/frames/0/caption'], 'replace');
    flushSync();

    expect(labels(target)).toContain('Text');
    expect(labels(target)).not.toContain('Pose preset');
  });
});

describe('editing through the rail', () => {
  it('writes the document when a control changes', () => {
    const { editor, store, target } = mounted();
    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    const scale = [...target.querySelectorAll<HTMLInputElement>('input[type="number"]')].find(
      (input) => input.value === '0.8',
    );
    scale!.value = '1.4';
    scale!.dispatchEvent(new Event('change', { bubbles: true }));
    flushSync();

    expect(store.readAt('/frames/0/device/scale')).toBe(1.4);
  });

  it('makes that edit undoable, like every other surface', () => {
    const { editor, store, target } = mounted();
    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    const scale = [...target.querySelectorAll<HTMLInputElement>('input[type="number"]')].find(
      (input) => input.value === '0.8',
    );
    scale!.value = '1.4';
    scale!.dispatchEvent(new Event('change', { bubbles: true }));
    flushSync();
    editor.edit.undo();

    expect(store.readAt('/frames/0/device/scale')).toBe(0.8);
  });
});

/**
 * A slot the document leaves empty is inheriting from `defaults` or resolving
 * from a preset. Neither value is available in the rail — the cascade happens
 * in Rust — so the honest thing is to show nothing. Filling the box with the
 * range's minimum told the author a flat device was tilted −45°.
 */
describe('a property the document does not set', () => {
  it('shows no number rather than the range minimum', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/1/device'], 'replace');
    flushSync();

    const row = [...target.querySelectorAll('.control')].find((node) =>
      node.querySelector('.name')?.textContent?.includes('Tilt (Y)'),
    );
    const field = row!.querySelector<HTMLInputElement>('input[type="number"]')!;

    expect(field.value).toBe('');
    expect(field.placeholder).toBe('inherited');
  });

  it('marks the slider as parked rather than pointing at a value', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/1/device'], 'replace');
    flushSync();

    const row = [...target.querySelectorAll('.control')].find((node) =>
      node.querySelector('.name')?.textContent?.includes('Tilt (Y)'),
    );

    expect(row!.querySelector('input[type="range"]')?.classList.contains('unset')).toBe(true);
  });

  it('shows the number where the document does set one', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    const row = [...target.querySelectorAll('.control')].find((node) =>
      node.querySelector('.name')?.textContent?.includes('Scale'),
    );
    const field = row!.querySelector<HTMLInputElement>('input[type="number"]')!;

    expect(field.value).toBe('0.8');
    expect(field.classList.contains('unset')).toBe(false);
  });
});

/**
 * §8.2's reference syntax is only usable if the rail says which references
 * exist. An empty list is the same as no feature, and reads exactly like one
 * that works.
 */
describe('the tokens a slot accepts', () => {
  it('offers the theme’s font tokens on a font control', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/0/caption'], 'replace');
    flushSync();

    const options = [...target.querySelectorAll('datalist option')].map((node) =>
      node.getAttribute('value'),
    );
    expect(options).toContain('@display');
  });

  it('does not offer font tokens where a colour belongs', () => {
    const { editor, target } = mounted();

    editor.edit.select(['/frames/0/caption'], 'replace');
    flushSync();

    const options = [...target.querySelectorAll('datalist option')].map((node) =>
      node.getAttribute('value'),
    );
    expect(options).not.toContain('@accent');
  });
});

/**
 * A gesture suspends autosave for its whole life, so a gesture that never ends
 * stops the document reaching disk — silently, for the rest of the session.
 * `pointerup` only fires if the pointer was still over the control.
 */
describe('a drag that does not end the usual way', () => {
  function draggingSlider() {
    const { editor, store, target } = mounted();
    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    const range = target.querySelector<HTMLInputElement>('input[type="range"]')!;
    range.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    flushSync();
    expect(store.autosaveSuspended, 'the gesture opened').toBe(true);

    return { editor, store, range };
  }

  it('releases autosave when the pointer is cancelled', () => {
    const { store, range } = draggingSlider();

    range.dispatchEvent(new PointerEvent('pointercancel', { bubbles: true }));
    flushSync();

    expect(store.autosaveSuspended).toBe(false);
  });

  /** `change` fires on release wherever the pointer ended up. */
  it('releases autosave when the value settles', () => {
    const { store, range } = draggingSlider();

    range.dispatchEvent(new Event('change', { bubbles: true }));
    flushSync();

    expect(store.autosaveSuspended).toBe(false);
  });

  it('abandons the gesture rather than committing it, when cancelled', () => {
    const { editor, range } = draggingSlider();

    range.value = '1.9';
    range.dispatchEvent(new Event('input', { bubbles: true }));
    range.dispatchEvent(new PointerEvent('pointercancel', { bubbles: true }));
    flushSync();

    expect(editor.edit.canUndo).toBe(false);
  });
});

/** §8.5's toggle, on the row of the property it pins. */
describe('the lock toggle', () => {
  it('pins the property it sits beside', () => {
    const { editor, store, target } = mounted();
    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    const row = [...target.querySelectorAll('.control')].find((node) =>
      node.querySelector('.name')?.textContent?.includes('Scale'),
    );
    row!.querySelector<HTMLButtonElement>('.lock')!.click();
    flushSync();

    expect(store.readAt('/meta/locks')).toEqual(['/frames/0/device/scale']);
    expect(editor.edit.isLocked('/frames/0/device/scale')).toBe(true);
  });

  it('disables the control it pinned', () => {
    const { editor, target } = mounted();
    editor.edit.select(['/frames/0/device'], 'replace');
    flushSync();

    const row = [...target.querySelectorAll('.control')].find((node) =>
      node.querySelector('.name')?.textContent?.includes('Scale'),
    );
    row!.querySelector<HTMLButtonElement>('.lock')!.click();
    flushSync();

    expect(row!.querySelector<HTMLInputElement>('input')!.disabled).toBe(true);
  });
});
