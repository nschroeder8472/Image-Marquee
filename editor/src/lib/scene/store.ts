/**
 * The scene document, held in memory, edited structurally.
 *
 * **There is no domain model here.** This store reorders, inserts, deletes and
 * sets keys — nothing else. It does not cascade `defaults`, resolve `@tokens`,
 * expand presets, compute `autoFit`, or judge whether the result is valid.
 * Every one of those crosses into WASM, because two implementations of
 * resolution would drift and the drift would surface as preview-versus-export
 * pixel differences — the failure the whole stack exists to prevent.
 *
 * A consequence worth stating: `deleteFrame` will happily leave a document with
 * no frames, which the renderer reports as an error. That is correct. The rule
 * "a scene needs at least one frame" belongs to the domain, and enforcing it
 * here would be the parallel implementation by another name. Disabling the
 * control is the UI's business.
 */

import { frameOf, remapFrame, valueAt, withValueAt, withoutValueAt } from '../pointer';
import type { FrameSpec, Scene, SemanticOrigin } from './generated';

/** Editor state that lives in the document: locks and semantic origins. */
const META = '/meta';

export type Unsubscribe = () => void;

/** Told the new document and which frames that edit touched. */
export type SceneListener = (
  scene: Readonly<Scene>,
  dirtyFrames: ReadonlySet<number>,
) => void;

export interface SceneStore {
  readonly scene: Readonly<Scene>;
  readonly revision: string;
  readonly dirty: boolean;
  /** Whether a gesture is holding writes off. See `suspendAutosave`. */
  readonly autosaveSuspended: boolean;

  subscribe(listener: SceneListener): Unsubscribe;

  // Structural edits only — the boundary rule above.
  setFrameSource(index: number, path: string): void;
  reorderFrames(from: number, to: number): void;
  duplicateFrame(index: number): void;
  deleteFrame(index: number): void;

  /**
   * Sets any addressable slot, creating absent intermediates on the way.
   *
   * Still structural: it puts a value where a pointer says, and asks nothing
   * about what the value means. Whether `0.9` is a legal scale, whether the
   * property should have been locked, and whether the frame now makes sense are
   * all decided elsewhere — the first two by the Edit Model above, the third by
   * the renderer as diagnostics.
   */
  setAt(path: string, value: unknown): void;
  /** Removes a slot. A path the document never had changes nothing. */
  deleteAt(path: string): void;
  readAt(path: string): unknown;
  /**
   * Swaps the whole document for another, as an **edit**.
   *
   * The JSON drawer's commit, and what undo applies to reverse one. Distinct
   * from `adopt`, which is the same swap arriving from outside and therefore
   * already on disk — this one is dirty and needs saving.
   */
  replace(scene: Scene): void;

  /**
   * Holds autosave off for the life of a drag (§8.5).
   *
   * A gesture emits ~60 writes a second, and the debounce never expires during
   * a slow continuous drag — so without this the writes land mid-gesture,
   * racing the watcher for a document the author is still moving. Correctness,
   * not an optimization.
   */
  suspendAutosave(): void;
  /** Ends the suspension and announces, so one write covers the whole gesture. */
  resumeAutosave(): void;

  /** The document was replaced from outside and this editor was not dirty. */
  adopt(scene: Scene, revision: string): void;
  markSaved(revision: string): void;
}

export function createSceneStore(scene: Scene, revision: string): SceneStore {
  return new InMemorySceneStore(scene, revision);
}

class InMemorySceneStore implements SceneStore {
  #scene: Scene;
  #revision: string;
  #dirty = false;
  #autosaveSuspended = false;
  readonly #listeners = new Set<SceneListener>();

  constructor(scene: Scene, revision: string) {
    this.#scene = scene;
    this.#revision = revision;
  }

  get scene(): Readonly<Scene> {
    return this.#scene;
  }

  get revision(): string {
    return this.#revision;
  }

  get dirty(): boolean {
    return this.#dirty;
  }

  get autosaveSuspended(): boolean {
    return this.#autosaveSuspended;
  }

  subscribe(listener: SceneListener): Unsubscribe {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  setFrameSource(index: number, path: string): void {
    this.#edit(index, (frames) => {
      const frame = frames[index] as FrameSpec;
      frames[index] = { ...frame, device: { ...frame.device, source: path } };
      return [index];
    });
  }

  /**
   * Moves one frame.
   *
   * Everything between the two positions shifts, and nothing outside them
   * does — so the dirty span is exactly `from`…`to`. Repainting only the two
   * ends would leave the frames between them showing the wrong screenshots;
   * repainting to the end of the document would cost renders that change no
   * pixels, on a path budgeted at 16.7 ms.
   */
  reorderFrames(from: number, to: number): void {
    this.#edit(
      from,
      (frames) => {
        this.#within(to, frames.length);
        const [moved] = frames.splice(from, 1) as [FrameSpec];
        frames.splice(to, 0, moved);
        return span(Math.min(from, to), Math.max(from, to));
      },
      (index) => {
        if (index === from) {
          return to;
        }
        return from < to
          ? index > from && index <= to
            ? index - 1
            : index
          : index >= to && index < from
            ? index + 1
            : index;
      },
    );
  }

  duplicateFrame(index: number): void {
    this.#edit(
      index,
      (frames) => {
        frames.splice(index + 1, 0, structuredClone(frames[index]) as FrameSpec);
        return span(index + 1, frames.length - 1);
      },
      // The copy starts with no locks and no origins of its own. A pin is the
      // author saying "leave *this* alone"; inheriting it onto a frame they
      // have not seen yet would quietly exempt it from the next apply-to-all.
      (at) => (at <= index ? at : at + 1),
    );
  }

  deleteFrame(index: number): void {
    this.#edit(
      index,
      (frames) => {
        frames.splice(index, 1);
        return span(index, frames.length - 1);
      },
      (at) => (at === index ? undefined : at < index ? at : at - 1),
    );
  }

  setAt(path: string, value: unknown): void {
    this.#scene = withValueAt(this.#scene, path, value) as Scene;
    this.#dirty = true;
    this.#announce(this.#reachedBy(path));
  }

  deleteAt(path: string): void {
    const erased = withoutValueAt(this.#scene, path) as Scene;
    if (erased === this.#scene) {
      // Nothing was there. Announcing anyway would mark a document dirty and
      // cost a repaint for a revert of a property nobody ever set.
      return;
    }

    this.#scene = erased;
    this.#dirty = true;
    this.#announce(this.#reachedBy(path));
  }

  readAt(path: string): unknown {
    return valueAt(this.#scene, path);
  }

  suspendAutosave(): void {
    this.#autosaveSuspended = true;
  }

  resumeAutosave(): void {
    if (!this.#autosaveSuspended) {
      return;
    }

    this.#autosaveSuspended = false;
    // No frames are dirty: every write the gesture made already announced its
    // own. This exists so the autosave listener, which skipped all of them,
    // arms its timer once for the gesture as a whole.
    this.#announce([]);
  }

  replace(scene: Scene): void {
    const reached = Math.max(this.#scene.frames.length, scene.frames.length) - 1;
    this.#scene = scene;
    this.#dirty = true;
    // Every frame the old document had or the new one has: a replace can add,
    // remove or reorder them, so nothing about the old set can be trusted.
    this.#announce(span(0, reached));
  }

  adopt(scene: Scene, revision: string): void {
    this.#scene = scene;
    this.#revision = revision;
    this.#dirty = false;
    this.#announce(span(0, scene.frames.length - 1));
  }

  markSaved(revision: string): void {
    this.#revision = revision;
    this.#dirty = false;
  }

  /**
   * Applies one structural edit to a copy and publishes what it touched.
   *
   * Copied rather than mutated in place: subscribers hold the document they
   * were given, and a previous render comparing itself against an object that
   * changed underneath it cannot tell what moved.
   */
  #edit(
    index: number,
    apply: (frames: FrameSpec[]) => number[],
    moved?: (from: number) => number | undefined,
  ): void {
    const frames = [...this.#scene.frames];
    this.#within(index, frames.length);

    const touched = apply(frames);
    const renumbered = { ...this.#scene, frames };
    this.#scene = moved ? remapMetadata(renumbered, moved) : renumbered;
    this.#dirty = true;
    this.#announce(touched);
  }

  /**
   * An index the document does not have is caller misuse, not a document
   * problem — the same distinction the WASM boundary draws between a
   * `HostError` and a diagnostic.
   */
  #within(index: number, length: number): void {
    if (!Number.isInteger(index) || index < 0 || index >= length) {
      throw new RangeError(`frame ${index} is outside a document of ${length}`);
    }
  }

  /**
   * Which frames a pointer-addressed write changed the look of.
   *
   * A path inside one frame repaints that frame. `/theme`, `/sheet` and
   * `/defaults` reach all of them, and repainting only where the write landed
   * would leave the rest of the filmstrip showing the old palette.
   *
   * `/meta` repaints nothing. Locks and semantic origins are state *about* the
   * document, not content — a lock toggle changes no pixel, and treating it as
   * a content edit would repaint the whole sheet on a path budgeted at 16.7 ms.
   * The frames still see the new document; they are just not asked to redraw.
   */
  #reachedBy(path: string): number[] {
    if (path === META || path.startsWith(`${META}/`)) {
      return [];
    }

    const frame = frameOf(path);
    return frame === undefined ? span(0, this.#scene.frames.length - 1) : [frame];
  }

  #announce(touched: number[]): void {
    const dirty = new Set(touched);
    for (const listener of this.#listeners) {
      listener(this.#scene, dirty);
    }
  }
}

/**
 * Moves `meta.locks` and `meta.origins` with the frames they point at.
 *
 * Both are keyed by JSON Pointer, which is a positional reference into an array
 * this operation just renumbered. Left alone, a lock on `/frames/2/device/scale`
 * addresses whatever ends up at index 2 — so deleting a frame above it silently
 * transfers the author's pin to a property they never pinned, and moves the
 * revert arrow onto the wrong frame.
 *
 * `Scene::prune_metadata` does not cover this and is not meant to: it drops
 * paths that no longer *resolve*, and a shifted path resolves perfectly well.
 */
function remapMetadata(scene: Scene, moved: (from: number) => number | undefined): Scene {
  const meta = scene.meta;
  if (!meta?.locks && !meta?.origins) {
    return scene;
  }

  const locks = meta.locks
    ?.map((lock) => remapFrame(lock, moved))
    .filter((lock): lock is string => lock !== undefined)
    // Sorted, matching the `BTreeSet` this round-trips through in Rust.
    .sort();

  const origins =
    meta.origins &&
    Object.fromEntries(
      Object.entries(meta.origins)
        .map(([path, origin]) => [remapFrame(path, moved), origin] as const)
        .filter((entry): entry is [string, SemanticOrigin] => entry[0] !== undefined),
    );

  return {
    ...scene,
    meta: { ...meta, ...(locks ? { locks } : {}), ...(origins ? { origins } : {}) },
  };
}

/** Every index from `first` to `last`, inclusive. Empty when the span is. */
function span(first: number, last: number): number[] {
  return last < first ? [] : Array.from({ length: last - first + 1 }, (_, at) => first + at);
}
