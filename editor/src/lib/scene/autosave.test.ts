import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { startAutosave } from './autosave';
import type { Scene } from './generated';
import { createSceneStore } from './store';

const REVISION = 'a'.repeat(64);
const QUIET_MS = 400;

function aScene(): Scene {
  return {
    version: 1,
    output: { devices: ['iphone-6.9'] },
    frames: [{ caption: { text: 'one' } }],
  };
}

function edited() {
  const store = createSceneStore(aScene(), REVISION);
  return {
    store,
    edit(path = 'shots/en-US/new.png') {
      store.setFrameSource(0, path);
    },
  };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe('when a save happens', () => {
  it('does not write while the document is still moving', async () => {
    const { store, edit } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    edit();
    await vi.advanceTimersByTimeAsync(QUIET_MS - 1);

    expect(save).not.toHaveBeenCalled();
  });

  it('writes once the document has been still for the quiet period', async () => {
    const { store, edit } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    edit();
    await vi.advanceTimersByTimeAsync(QUIET_MS);

    expect(save).toHaveBeenCalledOnce();
    expect(save).toHaveBeenCalledWith(store.scene, REVISION);
  });

  /** A burst of edits is one save, which is the whole point of the debounce. */
  it('collapses a burst of edits into one write', async () => {
    const { store, edit } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    edit('shots/en-US/1.png');
    await vi.advanceTimersByTimeAsync(QUIET_MS / 2);
    edit('shots/en-US/2.png');
    await vi.advanceTimersByTimeAsync(QUIET_MS / 2);
    edit('shots/en-US/3.png');
    await vi.advanceTimersByTimeAsync(QUIET_MS);

    expect(save).toHaveBeenCalledOnce();
  });

  it('leaves a document nobody has edited alone', async () => {
    const { store } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    const autosave = startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    await autosave.flush();

    expect(save).not.toHaveBeenCalled();
  });

  /**
   * Adopting an external edit publishes a change like any other. Writing it
   * straight back out would bounce the document between the two writers.
   */
  it('does not write back a document it just adopted', async () => {
    const { store } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    store.adopt(aScene(), 'b'.repeat(64));
    await vi.advanceTimersByTimeAsync(QUIET_MS);

    expect(save).not.toHaveBeenCalled();
  });
});

describe('while a write is in flight', () => {
  /**
   * Two writes at once would each carry the revision it was told to expect, and
   * one of them would be stale by the time it arrived.
   */
  it('never runs two saves at once', async () => {
    const { store, edit } = edited();
    let running = 0;
    let overlapped = false;
    const save = vi.fn(async () => {
      running += 1;
      overlapped ||= running > 1;
      await new Promise((resolve) => setTimeout(resolve, 50));
      running -= 1;
    });
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    edit('shots/en-US/1.png');
    await vi.advanceTimersByTimeAsync(QUIET_MS);
    edit('shots/en-US/2.png');
    await vi.advanceTimersByTimeAsync(QUIET_MS + 50);

    expect(overlapped).toBe(false);
  });

  it('writes again afterwards for the edits that arrived during it', async () => {
    const { store, edit } = edited();
    const save = vi.fn(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    edit('shots/en-US/1.png');
    await vi.advanceTimersByTimeAsync(QUIET_MS);
    edit('shots/en-US/2.png');
    await vi.advanceTimersByTimeAsync(QUIET_MS + 100);

    expect(save.mock.calls.length).toBeGreaterThanOrEqual(2);
  });
});

describe('flush and stop', () => {
  it('flush writes immediately rather than waiting out the quiet period', async () => {
    const { store, edit } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    const autosave = startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    edit();
    await autosave.flush();

    expect(save).toHaveBeenCalledOnce();
  });

  it('stop cancels a write the quiet period had not yet fired', async () => {
    const { store, edit } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    const autosave = startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    edit();
    autosave.stop();
    await vi.advanceTimersByTimeAsync(QUIET_MS * 2);

    expect(save).not.toHaveBeenCalled();
  });
});

describe('while a gesture is suspending it', () => {
  /**
   * A drag emits ~60 writes a second, and the debounce never goes quiet during
   * a slow continuous one — so without the suspension the writes land in the
   * middle of the gesture, racing the watcher for a document still moving.
   */
  it('writes nothing however long a drag runs', async () => {
    const { store } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    store.suspendAutosave();
    for (let step = 0; step < 20; step += 1) {
      store.setAt('/frames/0/device/scale', 0.5 + step / 100);
      await vi.advanceTimersByTimeAsync(QUIET_MS);
    }

    expect(save).not.toHaveBeenCalled();
  });

  /**
   * The edit immediately before the gesture armed a timer that is still
   * running. It is the one write the listener guard alone would not stop.
   */
  it('does not let a timer armed before the gesture fire in the middle of it', async () => {
    const { store, edit } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    edit();
    await vi.advanceTimersByTimeAsync(QUIET_MS - 1);
    store.suspendAutosave();
    await vi.advanceTimersByTimeAsync(QUIET_MS);

    expect(save).not.toHaveBeenCalled();
  });

  it('writes once when the gesture ends, covering everything it moved', async () => {
    const { store } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    store.suspendAutosave();
    store.setAt('/frames/0/device/scale', 0.9);
    store.setAt('/frames/0/device/scale', 0.95);
    store.resumeAutosave();
    await vi.advanceTimersByTimeAsync(QUIET_MS);

    expect(save).toHaveBeenCalledOnce();
    expect(store.readAt('/frames/0/device/scale')).toBe(0.95);
  });

  /**
   * `flush` means *write now*. A tab closing mid-drag should keep the value
   * under the pointer rather than lose it to a rule about timers.
   */
  it('still writes when explicitly flushed', async () => {
    const { store } = edited();
    const save = vi.fn().mockResolvedValue(undefined);
    const autosave = startAutosave(store, save, { quietPeriodMs: QUIET_MS });

    store.suspendAutosave();
    store.setAt('/frames/0/device/scale', 0.9);
    await autosave.flush();

    expect(save).toHaveBeenCalledOnce();
  });
});
