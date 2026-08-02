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

import type { FrameSpec, Scene } from './generated';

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

  subscribe(listener: SceneListener): Unsubscribe;

  // Structural edits only — the boundary rule above.
  setFrameSource(index: number, path: string): void;
  reorderFrames(from: number, to: number): void;
  duplicateFrame(index: number): void;
  deleteFrame(index: number): void;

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
    this.#edit(from, (frames) => {
      this.#within(to, frames.length);
      const [moved] = frames.splice(from, 1) as [FrameSpec];
      frames.splice(to, 0, moved);
      return span(Math.min(from, to), Math.max(from, to));
    });
  }

  duplicateFrame(index: number): void {
    this.#edit(index, (frames) => {
      frames.splice(index + 1, 0, structuredClone(frames[index]) as FrameSpec);
      return span(index + 1, frames.length - 1);
    });
  }

  deleteFrame(index: number): void {
    this.#edit(index, (frames) => {
      frames.splice(index, 1);
      return span(index, frames.length - 1);
    });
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
  #edit(index: number, apply: (frames: FrameSpec[]) => number[]): void {
    const frames = [...this.#scene.frames];
    this.#within(index, frames.length);

    const touched = apply(frames);
    this.#scene = { ...this.#scene, frames };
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

  #announce(touched: number[]): void {
    const dirty = new Set(touched);
    for (const listener of this.#listeners) {
      listener(this.#scene, dirty);
    }
  }
}

/** Every index from `first` to `last`, inclusive. Empty when the span is. */
function span(first: number, last: number): number[] {
  return last < first ? [] : Array.from({ length: last - first + 1 }, (_, at) => first + at);
}
