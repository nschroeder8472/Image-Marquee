/**
 * Selection, the command stack, lock enforcement and the bulk operations.
 *
 * Every mutation from every surface passes through here. The inspector, the
 * canvas gizmos and the JSON drawer emit intents; this applies them, and it is
 * the only thing that does — which is what makes the §8.4 criterion structural.
 *
 * It derives nothing about the document. It moves values between slots the
 * manifest enumerated, and reverses substitutions the document itself recorded.
 * Working out what a value *means* is `Resolver`, in Rust, behind
 * `RenderSession`.
 */

import { MANIFEST, resolveManifest } from '../manifest';
import type { ManifestEntry } from '../manifest';
import { covers, formatPointer } from '../pointer';
import type { RenderSession } from '../render';
import type { ConcreteValue, Scene, SemanticOrigin } from '../scene/generated';
import type { SceneStore, Unsubscribe } from '../scene/store';
import { createHistory } from './history';
import { concreteOf, isSemantic, originOf, valueOfOrigin } from './semantics';
import type {
  BulkResult,
  Command,
  DragSession,
  EditIntent,
  EditModel,
  EditState,
  InvalidationReason,
  Rejected,
  SelectMode,
  StyleClip,
  Write,
} from './types';

/** Where locks live in the document. One data source, two enforcement points. */
const LOCKS = '/meta/locks';
const ORIGINS = ['meta', 'origins'];

export interface EditModelParts {
  store: SceneStore;
  session: RenderSession;
  /** Told when the stack is thrown away, so the shell can say so. */
  onHistoryInvalidated?: (reason: InvalidationReason) => void;
  manifest?: readonly ManifestEntry[];
}

export function createEditModel(parts: EditModelParts): EditModel {
  return new FunnelledEditModel(parts);
}

class FunnelledEditModel implements EditModel {
  #selection: ReadonlySet<string> = new Set();
  #dragging: string | null = null;
  /** The last preview's computed values — §8.2's expansion reads these. */
  #computed: Readonly<Record<string, ConcreteValue>> = {};
  /** True while this model is the one writing, so its own edits do not
   *  invalidate the cache below. */
  #applying = false;
  readonly #history = createHistory();
  readonly #listeners = new Set<(state: EditState) => void>();
  readonly #manifest: readonly ManifestEntry[];
  readonly #unsubscribe: Unsubscribe[] = [];

  constructor(private readonly parts: EditModelParts) {
    this.#manifest = parts.manifest ?? MANIFEST;
    this.#unsubscribe.push(
      parts.session.onPreviewMeta((meta) => {
        this.#computed = meta.computed;
      }),
      /**
       * `computed` is keyed by path, and a path is a *position*. A frame
       * reordered or deleted underneath the cache leaves every key pointing at
       * a different element — and expansion would then open a drag on the value
       * of a frame that is no longer there, writing it silently into one that
       * is. Anything this model did not do itself drops the cache; the next
       * preview refills it, and `expandAt` covers the gap.
       */
      parts.store.subscribe(() => {
        if (!this.#applying) {
          this.#computed = {};
        }
      }),
    );
  }

  get selection(): ReadonlySet<string> {
    return this.#selection;
  }

  get canUndo(): boolean {
    return this.#history.canUndo;
  }

  get canRedo(): boolean {
    return this.#history.canRedo;
  }

  select(paths: string[], mode: SelectMode): void {
    const next = new Set(mode === 'replace' ? [] : this.#selection);

    for (const path of paths) {
      if (mode === 'toggle' && next.has(path)) {
        next.delete(path);
        continue;
      }
      next.add(path);
    }

    this.#selection = next;
    this.#announce();
  }

  /**
   * Flow O. Locked paths are refused; semantic ones are expanded first.
   *
   * The expansion reads `computed` off the last preview, which is why the
   * common case has no await in it — a slider cannot begin without a numeric
   * starting position, and stalling the first frame of every drag on a
   * round-trip is the thing that decision was made to avoid. `expandAt` is the
   * fallback for slots layout never computed, and the session it returns holds
   * its writes until the answer lands rather than making the caller wait.
   */
  beginDrag(path: string): DragSession | Rejected {
    if (this.isLocked(path)) {
      return { rejected: 'locked', path };
    }

    const before = this.parts.store.readAt(path);
    const opening = this.#expansion(path, before);

    this.parts.store.suspendAutosave();
    this.#dragging = path;
    this.#announce();

    return new Gesture(this, path, before, opening);
  }

  apply(intent: EditIntent): void {
    if (intent.t === 'replaceDocument') {
      const before = this.parts.store.scene as Scene;
      this.parts.store.replace(intent.scene);
      this.#record({ kind: 'replace', before, after: intent.scene });
      return;
    }

    // A no-op rather than a refusal: the control that offered this edit already
    // knows the path is locked and is showing why. Flow R's other enforcement
    // point, `apply_patch`, reports what it stripped because its caller is a
    // machine and cannot see the rail.
    if (this.isLocked(intent.path) || this.#contended(intent.path)) {
      return;
    }

    const before = this.parts.store.readAt(intent.path);
    if (intent.t === 'delete') {
      this.#commit([{ path: intent.path, before, after: undefined }]);
      return;
    }
    this.#commit([{ path: intent.path, before, after: intent.value }]);
  }

  undo(): void {
    const command = this.#history.takeUndo();
    if (command) {
      this.#applyCommand(command, 'before');
      this.#announce();
    }
  }

  redo(): void {
    const command = this.#history.takeRedo();
    if (command) {
      this.#applyCommand(command, 'after');
      this.#announce();
    }
  }

  /**
   * Flow Q. Every inverse on the stack refers to a document that no longer
   * exists, so replaying one would corrupt rather than restore. Rebasing is
   * wrong precisely when the rebased path is what changed underneath.
   */
  invalidateHistory(reason: InvalidationReason): void {
    this.#history.clear();
    this.parts.onHistoryInvalidated?.(reason);
    this.#announce();
  }

  isLocked(path: string): boolean {
    return this.#locks().some((lock) => covers(lock, path));
  }

  toggleLock(path: string): void {
    // The stored value, not the defaulted one: a document with no locks has no
    // `meta.locks` key, and undoing the first lock should leave it that way
    // rather than writing an empty array the document never had.
    const stored = this.parts.store.readAt(LOCKS);
    const locks = this.#locks();
    const next = locks.includes(path)
      ? locks.filter((lock) => lock !== path)
      : [...locks, path].sort();

    // An ordinary command, so locking is undoable like everything else.
    this.#commit([{ path: LOCKS, before: stored, after: next }]);
  }

  /**
   * Flow S. The style subtree comes from the manifest's own `style` flag, so a
   * field added to the schema joins copy-style for the same reason it gets a
   * control — nobody has to remember it.
   */
  copyStyle(from: string): StyleClip {
    const entries = resolveManifest(new Set([from]), this.#manifest)
      .filter((entry) => entry.style)
      .map((entry) => ({
        path: entry.path.slice(from.length + 1),
        value: this.parts.store.readAt(entry.path),
      }))
      .filter((entry) => entry.value !== undefined);

    return { entries };
  }

  pasteStyle(clip: StyleClip, to: string[]): BulkResult {
    const written: string[] = [];
    const skippedLocked: string[] = [];
    const writes: Write[] = [];

    for (const target of to) {
      for (const entry of clip.entries) {
        const path = `${target}/${entry.path}`;
        if (this.isLocked(path)) {
          skippedLocked.push(path);
          continue;
        }
        writes.push({ path, before: this.parts.store.readAt(path), after: entry.value });
        written.push(path);
      }
    }

    // One command for the whole fan-out. An eight-frame apply-to-all that
    // became dozens of undos would not be usable by hand.
    if (writes.length > 0) {
      this.#commit(writes);
    }
    return { written, skippedLocked };
  }

  applyToAll(clip: StyleClip): BulkResult {
    const frames = this.parts.store.scene.frames.map((_, index) => `/frames/${index}`);
    return this.pasteStyle(clip, frames);
  }

  /**
   * §8.2's revert arrow. Restores the semantic form and forgets the origin,
   * because a value that is semantic again has nothing to revert to.
   */
  revertToOrigin(path: string): void {
    if (this.isLocked(path) || this.#contended(path)) {
      return;
    }

    const at = formatPointer([...ORIGINS, path]);
    const origin = this.parts.store.readAt(at) as SemanticOrigin | undefined;
    const semantic = origin === undefined ? undefined : valueOfOrigin(origin);
    if (semantic === undefined) {
      return;
    }

    this.#commit([
      { path, before: this.parts.store.readAt(path), after: semantic },
      { path: at, before: origin, after: undefined },
    ]);
  }

  valueAt(path: string): unknown {
    return this.parts.store.readAt(path);
  }

  displayAt(path: string): unknown {
    const computed = this.#computed[path];
    return computed === undefined ? undefined : concreteOf(computed);
  }

  originAt(path: string): SemanticOrigin | undefined {
    return this.parts.store.readAt(formatPointer([...ORIGINS, path])) as
      | SemanticOrigin
      | undefined;
  }

  subscribe(listener: (state: EditState) => void): Unsubscribe {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  dispose(): void {
    for (const stop of this.#unsubscribe) {
      stop();
    }
    this.#listeners.clear();
  }

  // ------------------------------------------------------------- internals --

  /**
   * The concrete value a semantic slot opens with, and the origin to record —
   * or `undefined` where the slot was already concrete.
   */
  #expansion(path: string, value: unknown): Expansion | undefined {
    const kind = this.#manifest.find((entry) => matches(entry.path, path))?.semantic;
    if (kind === undefined || !isSemantic(value, kind)) {
      return undefined;
    }

    const origin = originOf(value as string, kind);
    const computed = this.#computed[path];

    return computed === undefined
      ? { origin, concrete: this.parts.session.expandAt(this.#json(), path) }
      : { origin, concrete: concreteOf(computed) };
  }

  /**
   * Whether a live gesture already owns this slot.
   *
   * A gesture holds `before` from the moment it opened and writes `after` when
   * it commits. A second edit landing on the same slot in between — a keyboard
   * shortcut during a drag — pushes a command whose `before` is the half-dragged
   * value, and undoing the pair then restores a position the pointer passed
   * through rather than the one it started from. Overlapping paths count:
   * dragging `/frames/0/device/pose` and setting `/frames/0/device/pose/rotateY`
   * is the same collision one level down.
   */
  #contended(path: string): boolean {
    const dragging = this.#dragging;
    return dragging !== null && (covers(dragging, path) || covers(path, dragging));
  }

  #json(): string {
    return JSON.stringify(this.parts.store.scene);
  }

  #locks(): string[] {
    return this.parts.store.scene.meta?.locks ?? [];
  }

  /** Applies writes to the document and pushes one command for all of them. */
  #commit(writes: Write[]): void {
    for (const write of writes) {
      this.#write(write.path, write.after);
    }
    this.#record({ kind: 'write', writes });
  }

  #record(command: Command): void {
    this.#history.push(command);
    this.#announce();
  }

  #write(path: string, value: unknown): void {
    this.#applying = true;
    try {
      if (value === undefined) {
        this.parts.store.deleteAt(path);
        return;
      }
      this.parts.store.setAt(path, value);
    } finally {
      this.#applying = false;
    }
  }

  #applyCommand(command: Command, side: 'before' | 'after'): void {
    if (command.kind === 'replace') {
      this.parts.store.replace(command[side]);
      return;
    }

    // Reversed on undo: a command that created a parent and then wrote into it
    // has to remove the child before the parent.
    const writes = side === 'before' ? [...command.writes].reverse() : command.writes;
    for (const write of writes) {
      this.#write(write.path, write[side]);
    }
  }

  /**
   * A gesture ended, either way.
   *
   * Autosave resumes here rather than in the caller, so the suspension is
   * bracketed by the same object that opened it — an abort that forgot to
   * resume would hold every later write off for the life of the session.
   *
   * An aborted gesture leaves the document dirty even though its content is
   * back where it started. The write that follows is byte-identical, which
   * Phase 2's hash-based echo suppression already ignores; un-dirtying instead
   * would discard whatever was unsaved before the gesture began.
   */
  finish(writes: Write[] | undefined): void {
    this.#dragging = null;
    this.parts.store.resumeAutosave();

    if (writes && writes.length > 0) {
      this.#record({ kind: 'write', writes });
      return;
    }
    this.#announce();
  }

  set(path: string, value: unknown): void {
    this.#write(path, value);
  }

  recordOrigin(path: string, origin: SemanticOrigin): Write {
    const at = formatPointer([...ORIGINS, path]);
    const before = this.parts.store.readAt(at);
    this.parts.store.setAt(at, origin);
    return { path: at, before, after: origin };
  }

  #announce(): void {
    const state: EditState = {
      selection: this.#selection,
      canUndo: this.canUndo,
      canRedo: this.canRedo,
      dragging: this.#dragging,
    };
    for (const listener of this.#listeners) {
      listener(state);
    }
  }
}

interface Expansion {
  origin: SemanticOrigin;
  /** The concrete value, or the promise of one where layout never computed it. */
  concrete: unknown | Promise<{ value: ConcreteValue }>;
}

/**
 * One gesture: writes on every update, one command at the end.
 *
 * `before` is the value the document held *before* expansion, so undoing a drag
 * on `pose: "iso-left"` restores the preset rather than the angles it became.
 */
class Gesture implements DragSession {
  #latest: unknown;
  #touched = false;
  #ended = false;
  /** The expansion this gesture needed could not be produced. */
  #failed = false;
  /** Set once expansion resolves, or immediately when it did not need to. */
  #originWrite: Write | undefined;
  #awaiting: Promise<void> | undefined;

  constructor(
    private readonly model: FunnelledEditModel,
    private readonly path: string,
    private readonly before: unknown,
    expansion: Expansion | undefined,
  ) {
    if (!expansion) {
      return;
    }

    this.#originWrite = model.recordOrigin(path, expansion.origin);

    if (!(expansion.concrete instanceof Promise)) {
      model.set(path, expansion.concrete);
      return;
    }

    // The rare path: layout never computed this slot. The gesture is live
    // immediately and holds its writes rather than dropping them, so an update
    // that arrives during the round trip is applied when the answer does.
    this.#awaiting = expansion.concrete
      .then(({ value }) => {
        if (this.#ended) {
          return;
        }
        model.set(path, this.#touched ? this.#latest : concreteOf(value));
      })
      .catch(() => {
        // No concrete value to drag from, so this gesture cannot do anything.
        // The origin comes back off the document with it: a record saying a
        // value was replaced, sitting beside a value that was not, would put a
        // revert arrow on a control nobody has touched.
        this.#failed = true;
        this.#forgetOrigin();
      })
      .finally(() => {
        // Cleared, or every later update buffers into a promise that has
        // already settled — the drag would write once and then freeze.
        this.#awaiting = undefined;
      });
  }

  update(value: unknown): void {
    this.#latest = value;
    this.#touched = true;
    if (this.#awaiting || this.#failed) {
      return;
    }
    this.model.set(this.path, value);
  }

  commit(): void {
    if (this.#ended) {
      return;
    }
    this.#ended = true;

    // A gesture whose expansion failed never wrote anything and has nothing to
    // record. Committing the buffered value would be a silent lossy expansion:
    // a concrete value where a semantic one was, with no origin to get back.
    if (this.#failed) {
      this.model.finish(undefined);
      return;
    }

    const writes: Write[] = [];
    if (this.#originWrite) {
      writes.push(this.#originWrite);
    }
    if (this.#touched) {
      writes.push({ path: this.path, before: this.before, after: this.#latest });
    }

    this.model.finish(writes);
  }

  abort(): void {
    if (this.#ended) {
      return;
    }
    this.#ended = true;

    // Everything the gesture wrote, undone in reverse — the value first, then
    // the origin it recorded, which must not outlive the expansion it explains.
    this.model.set(this.path, this.before);
    this.#forgetOrigin();

    this.model.finish(undefined);
  }

  /** Takes back the origin this gesture recorded, if it recorded one. */
  #forgetOrigin(): void {
    if (!this.#originWrite) {
      return;
    }
    this.model.set(this.#originWrite.path, this.#originWrite.before);
    this.#originWrite = undefined;
  }
}

/** Whether a manifest template addresses this concrete path. */
function matches(template: string, path: string): boolean {
  if (template === path) {
    return true;
  }

  const wanted = template.split('/');
  const found = path.split('/');
  return (
    wanted.length === found.length &&
    wanted.every((token, at) => token === '*' || token === found[at])
  );
}
