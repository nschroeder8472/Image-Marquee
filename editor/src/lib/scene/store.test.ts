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

describe('pointer-addressed edits', () => {
  it('sets what the pointer addresses', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    store.setAt('/frames/0/device/scale', 0.9);

    expect(store.readAt('/frames/0/device/scale')).toBe(0.9);
  });

  it('creates an absent intermediate, so a minimal frame is still editable', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    store.setAt('/frames/0/caption/color', '#FFFFFF');

    expect(store.scene.frames[0]?.caption?.color).toBe('#FFFFFF');
    expect(store.scene.frames[0]?.caption?.text).toBe('one');
  });

  it('is a new document afterwards, so a previous render can tell what moved', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    const before = store.scene;

    store.setAt('/frames/0/device/scale', 0.9);

    expect(store.scene).not.toBe(before);
    expect(before.frames[0]?.device?.scale).toBeUndefined();
  });

  it('removes what a delete addresses', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    store.setAt('/frames/0/device/scale', 0.9);

    store.deleteAt('/frames/0/device/scale');

    expect(store.readAt('/frames/0/device/scale')).toBeUndefined();
  });

  /**
   * Reverting a property nobody ever set is not an edit. Announcing anyway
   * would dirty the document and cost a repaint for a change that did not
   * happen.
   */
  it('does not announce a delete of a path the document never had', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.deleteAt('/frames/0/device/scale');

    expect(seen).not.toHaveBeenCalled();
    expect(store.dirty).toBe(false);
  });

  it('becomes dirty on a pointer-addressed set', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    store.setAt('/frames/0/device/scale', 0.9);

    expect(store.dirty).toBe(true);
  });
});

describe('which frames a pointer-addressed edit repaints', () => {
  it('repaints only the frame the pointer names', () => {
    const store = createSceneStore(sceneOf('one', 'two', 'three'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.setAt('/frames/1/device/scale', 0.9);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([1]));
  });

  /** A palette edit changes every frame that resolves a token through it. */
  it('repaints every frame for a path outside the frames array', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.setAt('/theme/palette/accent', '#FF0000');

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([0, 1]));
  });

  /**
   * Locks and origins are state *about* the document, not content. A lock
   * toggle changes no pixel, and Layer 3 makes one an ordinary command — so
   * repainting for it would cost the whole sheet on a 16.7 ms budget.
   */
  it('repaints nothing for an edit to the document metadata', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.setAt('/meta/locks', ['/frames/0/device/scale']);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set());
  });

  it('still tells subscribers about the new document when metadata changes', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.setAt('/meta/name', 'launch set');

    expect(seen).toHaveBeenCalledOnce();
    expect(store.readAt('/meta/name')).toBe('launch set');
  });

  it('does not mistake a longer top-level key for the metadata section', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.setAt('/metadata/whatever', 1);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([0, 1]));
  });

  /** `defaults` cascades into all of them, so it reaches all of them. */
  it('repaints every frame for an edit to the defaults', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.setAt('/defaults/device/scale', 0.7);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([0, 1]));
  });
});

/**
 * §8.5 requires a lock to survive a template swap; surviving a reorder is the
 * same promise. Both maps are keyed by JSON Pointer, which is a *position* in
 * the array these operations renumber — so left alone, an author's pin silently
 * moves onto a property they never pinned.
 */
describe('metadata following the frames it points at', () => {
  const pinned = (locks: string[], origins: Record<string, 'auto'> = {}) => {
    const scene = sceneOf('one', 'two', 'three');
    return createSceneStore({ ...scene, meta: { locks, origins } }, REVISION);
  };

  it('moves a lock down when a frame above it is deleted', () => {
    const store = pinned(['/frames/2/device/scale']);

    store.deleteFrame(0);

    expect(store.readAt('/meta/locks')).toEqual(['/frames/1/device/scale']);
  });

  it('drops a lock on the frame that was deleted', () => {
    const store = pinned(['/frames/1/caption/text', '/frames/2/device/scale']);

    store.deleteFrame(1);

    expect(store.readAt('/meta/locks')).toEqual(['/frames/1/device/scale']);
  });

  it('follows a frame that was moved later', () => {
    const store = pinned(['/frames/0/device/scale']);

    store.reorderFrames(0, 2);

    expect(store.readAt('/meta/locks')).toEqual(['/frames/2/device/scale']);
  });

  it('shifts the frames a move displaced', () => {
    const store = pinned(['/frames/2/device/scale']);

    store.reorderFrames(0, 2);

    expect(store.readAt('/meta/locks')).toEqual(['/frames/1/device/scale']);
  });

  it('follows a frame that was moved earlier', () => {
    const store = pinned(['/frames/2/device/scale']);

    store.reorderFrames(2, 0);

    expect(store.readAt('/meta/locks')).toEqual(['/frames/0/device/scale']);
  });

  it('shifts frames after an insertion', () => {
    const store = pinned(['/frames/1/device/scale']);

    store.duplicateFrame(0);

    expect(store.readAt('/meta/locks')).toEqual(['/frames/2/device/scale']);
  });

  /**
   * A pin is the author saying "leave *this* alone". Inheriting it onto a copy
   * they have not seen yet would quietly exempt the copy from the next
   * apply-to-all.
   */
  it('does not give the copy the original frame’s pins', () => {
    const store = pinned(['/frames/0/device/scale']);

    store.duplicateFrame(0);

    expect(store.readAt('/meta/locks')).toEqual(['/frames/0/device/scale']);
  });

  it('moves origins the same way, so the revert arrow stays on its own frame', () => {
    const store = pinned([], { '/frames/2/caption/size': 'auto' });

    store.deleteFrame(0);

    expect(store.readAt('/meta/origins')).toEqual({ '/frames/1/caption/size': 'auto' });
  });

  it('leaves metadata that names no frame alone', () => {
    const store = pinned(['/theme/palette/accent']);

    store.deleteFrame(0);

    expect(store.readAt('/meta/locks')).toEqual(['/theme/palette/accent']);
  });

  it('touches nothing on a document that pinned nothing', () => {
    const store = createSceneStore(sceneOf('one', 'two'), REVISION);

    store.deleteFrame(0);

    expect(store.readAt('/meta')).toBeUndefined();
  });
});

describe('suspending autosave for a gesture', () => {
  it('is not suspended to begin with', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    expect(store.autosaveSuspended).toBe(false);
  });

  it('reports the suspension for the life of the gesture', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);

    store.suspendAutosave();

    expect(store.autosaveSuspended).toBe(true);
  });

  /** The writes still land and still repaint — only the disk write waits. */
  it('still announces the edits a suspended gesture makes', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    store.suspendAutosave();
    const seen = vi.fn();
    store.subscribe(seen);

    store.setAt('/frames/0/device/scale', 0.9);

    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set([0]));
  });

  it('announces once on resume, so the gesture as a whole becomes one write', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    store.suspendAutosave();
    store.setAt('/frames/0/device/scale', 0.9);
    const seen = vi.fn();
    store.subscribe(seen);

    store.resumeAutosave();

    expect(seen).toHaveBeenCalledOnce();
    expect(seen).toHaveBeenCalledWith(expect.anything(), new Set());
  });

  it('does not announce a resume nothing suspended', () => {
    const store = createSceneStore(sceneOf('one'), REVISION);
    const seen = vi.fn();
    store.subscribe(seen);

    store.resumeAutosave();

    expect(seen).not.toHaveBeenCalled();
  });
});
