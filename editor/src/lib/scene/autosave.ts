/**
 * When to write the document back. Not how.
 *
 * The scene file is the source of truth (capability 4), so edits have to reach
 * disk without anyone pressing save — but a write per keystroke would race the
 * watcher that is reading the same file. This owns the timing and nothing else:
 * the caller supplies a `save`, and what a conflict means is the caller's
 * business, because a conflict is a conversation with the user.
 *
 * Two rules beyond the debounce:
 *
 * * **One write in flight.** Edits arriving during a save schedule the next one
 *   for when it lands, rather than overlapping it. Two writes in flight would
 *   race for the revision each was told to expect.
 * * **Nothing to save is not a save.** A store that is not dirty is left alone,
 *   so an external reload does not bounce straight back out as a write.
 * * **A gesture holds it off entirely.** The debounce alone does not survive a
 *   slow continuous drag — it never expires, so the writes land mid-gesture
 *   anyway. The store says when it is suspended; `resumeAutosave` announces,
 *   and the whole gesture becomes one write.
 *
 * `flush` is the exception, and deliberately: it means *write now*, and a tab
 * closing during a drag should keep the value under the pointer rather than
 * lose it to a rule about timers.
 */

import type { Scene } from './generated';
import type { SceneStore, Unsubscribe } from './store';

/**
 * How long the document must sit still before it is written.
 *
 * Longer than the server's ~80 ms watch debounce, so an ordinary burst of
 * edits produces one write and one watcher event rather than a conversation
 * between them. Short enough that closing the tab shortly after an edit does
 * not lose it.
 */
const QUIET_PERIOD_MS = 400;

export type SaveScene = (scene: Readonly<Scene>, revision: string) => Promise<void>;

export interface AutosaveOptions {
  quietPeriodMs?: number;
  /**
   * Told when a write fails.
   *
   * Required in spirit rather than in types: the timer that scheduled the
   * write is gone by the time it rejects, so without somewhere to report it
   * the failure is unhandled and the user sees a document that looks saved and
   * is not. The store stays dirty and the next edit retries, which bounds the
   * loss — it does not announce it.
   */
  onError?: (error: unknown) => void;
}

export interface Autosave {
  /** Writes now if there is anything to write, and waits for it. */
  flush(): Promise<void>;
  /** Stops listening. Anything already in flight still finishes. */
  stop(): void;
}

export function startAutosave(
  store: SceneStore,
  save: SaveScene,
  options: AutosaveOptions = {},
): Autosave {
  const quietPeriodMs = options.quietPeriodMs ?? QUIET_PERIOD_MS;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let inFlight: Promise<void> | undefined;
  let again = false;
  let listening = true;

  const write = async (): Promise<void> => {
    if (inFlight) {
      // A save is already running against a revision this edit did not see.
      // Queue exactly one follow-up rather than overlapping.
      again = true;
      return inFlight;
    }
    if (!store.dirty) {
      return;
    }

    inFlight = save(store.scene, store.revision).finally(() => {
      inFlight = undefined;
    });

    try {
      await inFlight;
    } catch (error) {
      // A failed save must not leave the follow-up armed forever. The document
      // is still dirty, so the next edit schedules one anyway.
      again = false;
      throw error;
    }

    if (again) {
      again = false;
      await write();
    }
  };

  const unsubscribe: Unsubscribe = store.subscribe(() => {
    if (!listening || store.autosaveSuspended) {
      return;
    }
    clearTimeout(timer);
    // Reported rather than dropped: nothing is awaiting this call, so an
    // uncaught rejection here is a write that silently did not happen.
    timer = setTimeout(() => {
      // Checked again here, not only above: a timer armed by the edit just
      // before the gesture began is still running, and it is the one write that
      // would otherwise land in the middle of it.
      if (store.autosaveSuspended) {
        return;
      }
      write().catch((error: unknown) => options.onError?.(error));
    }, quietPeriodMs);
  });

  return {
    async flush() {
      clearTimeout(timer);
      await write();
    },
    stop() {
      listening = false;
      clearTimeout(timer);
      unsubscribe();
    },
  };
}
