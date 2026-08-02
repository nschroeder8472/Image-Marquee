import { describe, expect, it, vi } from 'vitest';

import type { Scene } from './generated';
import { createSceneStore } from './store';

const REVISION = 'a'.repeat(64);

function sceneOf(...captions: string[]): Scene {
  return {
    version: 1,
    output: { devices: ['iphone-6.9'] },
    frames: captions.map((text) => ({
      caption: { text },
      device: { source: `shots/en-US/${text}.png` },
    })),
  };
}

function captionsOf(scene: Readonly<Scene>): string[] {
  return scene.frames.map((frame) => frame.caption?.text ?? '');
}

describe('the document a subscriber sees', () => {
  it('starts as the one it was created with', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);

    expect(captionsOf(store.scene)).toEqual(['one', 'two']);
    expect(store.revision).toBe(REVISION);
    expect(store.dirty).toBe(false);
  });

  it('is a new object after an edit, so a previous render can tell what moved', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);
    const before = store.scene;

    store.deleteFrame(1);

    expect(store.scene).not.toBe(before);
    expect(captionsOf(before)).toEqual(['one', 'two']);
  });
});

describe('structural edits', () => {
  it('points a frame at a dropped screenshot', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    store.setFrameSource(0, 'shots/en-US/new.png');

    expect(store.scene.frames[0]?.device?.source).toBe('shots/en-US/new.png');
  });

  it('keeps everything else about the frame it retargets', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    store.setFrameSource(0, 'shots/en-US/new.png');

    expect(store.scene.frames[0]?.caption?.text).toBe('one');
  });

  it('moves a frame to a later position', () => {
    const store = createSceneStore(sceneOf('one', 'two', 'three'), REVISION);

    store.reorderFrames(0, 2);

    expect(captionsOf(store.scene)).toEqual(['two', 'three', 'one']);
  });

  it('moves a frame to an earlier position', () => {
    const store = createSceneStore(sceneOf('one', 'two', 'three'), REVISION);

    store.reorderFrames(2, 0);

    expect(captionsOf(store.scene)).toEqual(['three', 'one', 'two']);
  });

  it('duplicates a frame directly after the one it copied', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);

    store.duplicateFrame(0);

    expect(captionsOf(store.scene)).toEqual(['one', 'one', 'two']);
  });

  it('duplicates deeply, so editing the copy does not edit the original', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    store.duplicateFrame(0);

    store.setFrameSource(1, 'shots/en-US/other.png');

    expect(store.scene.frames[0]?.device?.source).toBe('shots/en-US/one.png');
  });

  it('deletes a frame', () => {
    const store = createSceneStore(sceneOf('one', 'two', 'three'), REVISION);

    store.deleteFrame(1);

    expect(captionsOf(store.scene)).toEqual(['one', 'three']);
  });

  /**
   * "A scene needs at least one frame" is a domain rule, enforced by the
   * renderer and reported as a diagnostic. Enforcing it here would be the
   * parallel implementation the TS/Rust boundary rule forbids; disabling the
   * control is the UI's business.
   */
  it('will empty the document, leaving the renderer to say so', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    store.deleteFrame(0);

    expect(store.scene.frames).toEqual([]);
  });

  it('refuses an index the document does not have', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    expect(() => store.deleteFrame(3)).toThrow(RangeError);
    expect(() => store.reorderFrames(0, 9)).toThrow(RangeError);
    // And the refusal is total: a rejected edit leaves the document alone.
    expect(captionsOf(store.scene)).toEqual(['one']);
  });
});

describe('what a mutation reports as dirty', () => {
  it('names only the frame a retarget touched', () => {
    const store = createSceneStore(sceneOf('one', 'two', 'three'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.setFrameSource(1, 'shots/en-US/new.png');

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([1]));
  });

  /**
   * Everything between the two positions shifts, and nothing outside them
   * does. Repainting only the two ends leaves the frames between them showing
   * the wrong screenshots; repainting past `to` costs renders that change no
   * pixels.
   */
  it('names every frame a reorder shifted, and no others', () => {
    const store = createSceneStore(sceneOf('one', 'two', 'three', 'four'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.reorderFrames(0, 2);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([0, 1, 2]));
  });

  it('names the same span when the move runs backwards', () => {
    const store = createSceneStore(sceneOf('one', 'two', 'three', 'four'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.reorderFrames(3, 1);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([1, 2, 3]));
  });

  it('names the frames a delete shifted down', () => {
    const store = createSceneStore(sceneOf('one', 'two', 'three'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.deleteFrame(0);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([0, 1]));
  });

  it('names nothing when the last frame is deleted', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.deleteFrame(0);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set());
  });

  it('stops telling a listener that unsubscribed', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    const seen = vi.fn();
    const stop = store.subscribe(seen);

    stop();
    store.setFrameSource(0, 'shots/en-US/new.png');

    expect(seen).not.toHaveBeenCalled();
  });
});

describe('dirty tracking', () => {
  it('becomes dirty on an edit', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    store.setFrameSource(0, 'shots/en-US/new.png');

    expect(store.dirty).toBe(true);
  });

  it('is clean again once a save lands, at the revision that landed', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    store.setFrameSource(0, 'shots/en-US/new.png');

    store.markSaved('b'.repeat(64));

    expect(store.dirty).toBe(false);
    expect(store.revision).toBe('b'.repeat(64));
  });

  /**
   * Phase 2's editing path is an external editor, so adopting someone else's
   * document is a normal event — and the adopted document is by definition
   * already on disk.
   */
  it('is clean after adopting a document from outside', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    store.setFrameSource(0, 'shots/en-US/new.png');

    store.adopt(sceneOf('elsewhere'), 'c'.repeat(64));

    expect(store.dirty).toBe(false);
    expect(captionsOf(store.scene)).toEqual(['elsewhere']);
  });

  it('repaints every frame after adopting, because any of them may have moved', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.adopt(sceneOf('a', 'b', 'c'), 'c'.repeat(64));

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([0, 1, 2]));
  });
});
