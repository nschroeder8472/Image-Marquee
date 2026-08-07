/**
 * The surface handoff, through a real mounted component.
 *
 * `transferControlToOffscreen` works once per element, so "how many times does
 * the slot hand its canvas over" is the whole contract — and it is only
 * observable with the component actually mounted and its effects running. The
 * editor's own unit tests call `attach` directly and cannot see an effect
 * re-run at all.
 */

import { flushSync, mount, unmount } from 'svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { ProjectBridge } from '../bridge';
import type { RenderSession } from '../render';
import { createSceneStore } from '../scene';
import type { DeviceSpec, Scene } from '../scene/generated';
import { Editor } from '../app/editor.svelte';
import FrameSlot from './FrameSlot.svelte';

const REVISION = 'a'.repeat(64);

const IPHONE = {
  id: 'iphone-6.9',
  label: 'iPhone 16 Pro Max (6.9")',
  screen: { w: 1320, h: 2868 },
} as unknown as DeviceSpec;

const IPAD = { ...IPHONE, id: 'ipad-13', label: 'iPad 13" display' } as DeviceSpec;

function sceneOf(...captions: string[]): Scene {
  return {
    version: 1,
    output: { devices: ['iphone-6.9'], locales: ['en-US'] },
    frames: captions.map((text) => ({ caption: { text } })),
  } as Scene;
}

function fakeSession() {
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
  const store = createSceneStore(sceneOf('one', 'two'), REVISION);
  const session = fakeSession();
  const editor = new Editor({
    project: { scene_path: 'scene.json', devices: [IPHONE, IPAD], font_index: [] },
    store,
    bridge: fakeBridge(),
    session,
  });

  const target = document.createElement('div');
  document.body.append(target);
  const slot = mount(FrameSlot, { target, props: { editor, frame: 0 } });
  flushSync();

  return { editor, store, session, slot, target };
}

beforeEach(() => {
  document.body.replaceChildren();
});

describe('handing the canvas to the worker', () => {
  it('registers the surface once the slot is on screen', () => {
    const { session } = mounted();

    expect(session.registerSurfaces).toHaveBeenCalledOnce();
  });

  /**
   * The regression. `attach` reads the device and the document on its way to
   * registering, so a tracked effect subscribes to both — and the second run
   * transfers a canvas whose control is already gone, which throws and stops
   * the frame painting for the rest of the session.
   */
  it('does not hand the same canvas over again when the document changes', () => {
    const { store, session } = mounted();

    store.setFrameSource(1, 'shots/en-US/new.png');
    flushSync();

    expect(session.registerSurfaces).toHaveBeenCalledOnce();
  });

  it('does not hand the same canvas over again when the device class changes', () => {
    const { editor, session } = mounted();

    editor.changeDevice('ipad-13');
    flushSync();

    expect(session.registerSurfaces).toHaveBeenCalledOnce();
    expect(session.resizeSurface).toHaveBeenCalledOnce();
  });

  /**
   * Nothing else frees it: every remount arrives as a new element under a new
   * id, so a surface the worker is not told about is held for its lifetime.
   */
  it('releases the surface when the slot goes away', () => {
    const { session, slot } = mounted();
    const registered = session.registerSurfaces.mock.calls[0]?.[0]?.[0];

    void unmount(slot);
    flushSync();

    expect(session.releaseSurface).toHaveBeenCalledWith(registered?.surfaceId);
  });

  /** The worker owns the element's size from the transfer onwards. */
  it('leaves the canvas size to the editor rather than re-writing it from the template', () => {
    const { editor, target } = mounted();
    const canvas = target.querySelector('canvas')!;
    const painted = { w: canvas.width, h: canvas.height };

    editor.changeDevice('ipad-13');
    flushSync();

    expect({ w: canvas.width, h: canvas.height }).toEqual(painted);
  });
});
