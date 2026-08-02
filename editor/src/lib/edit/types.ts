/**
 * The single funnel every mutation passes through.
 *
 * The inspector, the canvas gizmos and the JSON drawer are three input surfaces
 * onto one command stack. That is what makes "the same edit by gizmo and by
 * numeric field produces identical JSON" (§8.4) structural rather than
 * something to test for — there is one code path, so there is nothing for the
 * two to disagree about.
 */

import type { Scene, SemanticOrigin } from '../scene/generated';
import type { Unsubscribe } from '../scene/store';

/** What a slot held before an edit and what it holds after. */
export interface Write {
  readonly path: string;
  /** `undefined` where the slot did not exist. Undo deletes it again. */
  readonly before: unknown;
  /** `undefined` where the edit removed it. */
  readonly after: unknown;
}

/**
 * One undoable step.
 *
 * A list of writes rather than a single one, because a drag that expands a
 * semantic value touches two slots — the value and the origin recorded for it —
 * and a bulk operation touches dozens. Both must be one undo.
 */
export type Command =
  | { readonly kind: 'write'; readonly writes: readonly Write[] }
  | { readonly kind: 'replace'; readonly before: Scene; readonly after: Scene };

export type EditIntent =
  | { t: 'set'; path: string; value: unknown }
  | { t: 'delete'; path: string }
  /** The drawer's commit: a whole document, as one command. */
  | { t: 'replaceDocument'; scene: Scene };

export type SelectMode = 'replace' | 'add' | 'toggle';

/** A drag was refused before it opened. The control says why. */
export type Rejected = { readonly rejected: 'locked'; readonly path: string };

export function isRejected(started: DragSession | Rejected): started is Rejected {
  return 'rejected' in started;
}

/**
 * One continuous gesture. Mutates the document on every update and produces
 * exactly one command at the end of it.
 */
export interface DragSession {
  /** ~60 Hz. The document changes and the preview repaints; no command yet. */
  update(value: unknown): void;
  /** One command onto the stack; autosave resumes. */
  commit(): void;
  /** Restore what was there; no command, nothing saved. */
  abort(): void;
}

/**
 * Paths the manifest marks `style: true`, relative to the element they were
 * copied from, minus identity paths (`device/source`, `caption/text`, keys).
 *
 * Relative because a clip's whole purpose is to land somewhere else: absolute
 * paths would only ever paste back onto the frame they came from.
 */
export interface StyleClip {
  readonly entries: readonly { readonly path: string; readonly value: unknown }[];
}

export interface BulkResult {
  readonly written: readonly string[];
  readonly skippedLocked: readonly string[];
}

export interface EditState {
  readonly selection: ReadonlySet<string>;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /** The path a gesture is holding, or `null` between gestures. */
  readonly dragging: string | null;
}

/** Why the stack was thrown away. Announced, never silent. */
export type InvalidationReason = 'external-adopt' | 'conflict-resolved';

export interface EditModel {
  readonly selection: ReadonlySet<string>;
  select(paths: string[], mode: SelectMode): void;

  /**
   * Opens a gesture on one path, expanding a semantic value first (§8.2).
   *
   * Rejects without opening anything if the path is locked (Flow R).
   */
  beginDrag(path: string): DragSession | Rejected;
  /**
   * A discrete mutation — one command. A locked path is a no-op: the control
   * that offered the edit already knows it is locked and says so.
   */
  apply(intent: EditIntent): void;

  undo(): void;
  redo(): void;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /**
   * The document was replaced from outside this stack, so every inverse on it
   * refers to a document that no longer exists. Announced, never silent.
   */
  invalidateHistory(reason: InvalidationReason): void;

  /** Itself a command, so locking is undoable. */
  toggleLock(path: string): void;
  isLocked(path: string): boolean;

  copyStyle(from: string): StyleClip;
  pasteStyle(clip: StyleClip, to: string[]): BulkResult;
  applyToAll(clip: StyleClip): BulkResult;

  /** Back to the semantic form expansion replaced (§8.2's revert arrow). */
  revertToOrigin(path: string): void;

  /** What the document holds at a path. May be a semantic form. */
  valueAt(path: string): unknown;
  /**
   * The concrete value a control should render.
   *
   * Where the document holds a semantic form, this is what the last preview
   * computed for it — a slider cannot show a position for `"iso-left"`.
   * `undefined` where the document's own value is already what to draw.
   */
  displayAt(path: string): unknown;
  /** What a concrete value replaced, if a human expanded one here (§8.2). */
  originAt(path: string): SemanticOrigin | undefined;

  subscribe(listener: (state: EditState) => void): Unsubscribe;
  /** Releases the preview subscription this model holds. */
  dispose(): void;
}
