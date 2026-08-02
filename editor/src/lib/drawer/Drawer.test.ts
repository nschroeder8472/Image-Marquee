import { flushSync, mount } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import type { ProjectBridge } from '../bridge';
import type { RenderSession } from '../render';
import { createSceneStore } from '../scene';
import type { DeviceSpec, Scene } from '../scene/generated';
import { Editor } from '../app/editor.svelte';
import Drawer from './Drawer.svelte';

const R = 'a'.repeat(64);
const IPHONE = { id: 'iphone-6.9', label: 'x', screen: { w: 1320, h: 2868 } } as unknown as DeviceSpec;
const scene = () => ({ version: 1, output: { devices: ['iphone-6.9'] },
  frames: [{ caption: { text: 'original' } }] }) as Scene;

function mounted() {
  const store = createSceneStore(scene(), R);
  const session = {
    registerSurfaces: vi.fn(), releaseSurface: vi.fn(), ensureFonts: vi.fn(async()=>{}),
    ensureAssets: vi.fn(async()=>{}), putAsset: vi.fn(), ensureStrings: vi.fn(async()=>{}),
    resizeSurface: vi.fn(), requestPreview: vi.fn(),
    exportAll: vi.fn(async()=>({written:0,diagnostics:[]})), expandAt: vi.fn(),
    validate: vi.fn(async()=>[]), onDiagnostics: vi.fn(()=>()=>{}), onHostError: vi.fn(()=>()=>{}),
    onPreviewMeta: vi.fn(()=>()=>{}), dispose: vi.fn(),
  } as unknown as RenderSession;
  const bridge = { watchScene: vi.fn(()=>()=>{}) } as unknown as ProjectBridge;
  const editor = new Editor({ project: { scene_path: 's', devices: [IPHONE], font_index: [] }, store, bridge, session });
  const target = document.createElement('div');
  document.body.append(target);
  mount(Drawer, { target, props: { editor } });
  flushSync();
  return { editor, store, target };
}

/**
 * The drawer is shut most of the time, and the document keeps moving while it
 * is. Gating the sync on the view meant a drawer opened after any edit showed
 * the document as it was at boot — the buffer had never been told, and
 * `EditorState.create` reads the buffer.
 */
describe('opening the drawer', () => {
  it('shows the current document, not the one it was created with', () => {
    const { editor, target } = mounted();

    // The drawer is shut. Something else edits the document.
    editor.edit.apply({ t: 'set', path: '/frames/0/caption/text', value: 'changed' });
    flushSync();

    // Now open it.
    target.querySelector<HTMLButtonElement>('.toggle')!.click();
    flushSync();

    expect(target.querySelector('.cm-content')?.textContent ?? '').toContain('changed');
  });

  /**
   * CodeMirror reports this component's own dispatches through the same update
   * listener as a keystroke. Left unmarked, every re-sync marks the buffer
   * dirty — and a dirty buffer is never synced again, so the drawer freezes on
   * the first document change and discard cannot clear itself.
   */
  it('does not read its own re-sync as the author typing', () => {
    const { editor, target } = mounted();
    target.querySelector<HTMLButtonElement>('.toggle')!.click();
    flushSync();

    editor.edit.apply({ t: 'set', path: '/frames/0/caption/text', value: 'changed' });
    flushSync();

    expect(target.querySelector<HTMLButtonElement>('.apply')!.disabled).toBe(true);
  });

  it('keeps syncing after a document change, rather than freezing', () => {
    const { editor, target } = mounted();
    target.querySelector<HTMLButtonElement>('.toggle')!.click();
    flushSync();

    editor.edit.apply({ t: 'set', path: '/frames/0/caption/text', value: 'first' });
    flushSync();
    editor.edit.apply({ t: 'set', path: '/frames/0/caption/text', value: 'second' });
    flushSync();

    expect(target.querySelector('.cm-content')?.textContent ?? '').toContain('second');
  });
});
