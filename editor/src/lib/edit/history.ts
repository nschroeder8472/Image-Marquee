/**
 * The undo stack, and nothing else.
 *
 * A module inside the Edit Model rather than a component beside it: undo is
 * meaningless apart from the thing applying the edits, and splitting them would
 * put lock enforcement on one side of a boundary and its inverse on the other.
 * It is a module because the stack rules are worth testing without a document.
 */

import type { Command } from './types';

export interface History {
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /** Pushes a command and drops the redo branch, as every editor does. */
  push(command: Command): void;
  /** The command to reverse, or `undefined` when there is nothing to undo. */
  takeUndo(): Command | undefined;
  takeRedo(): Command | undefined;
  /** Both stacks, gone. See `EditModel.invalidateHistory`. */
  clear(): void;
}

export function createHistory(): History {
  const undone: Command[] = [];
  const done: Command[] = [];

  return {
    get canUndo() {
      return done.length > 0;
    },
    get canRedo() {
      return undone.length > 0;
    },

    push(command) {
      done.push(command);
      // A new edit after an undo abandons the branch that was undone. Keeping
      // it would mean redo applying an inverse against a document that has
      // moved on since.
      undone.length = 0;
    },

    takeUndo() {
      const command = done.pop();
      if (command) {
        undone.push(command);
      }
      return command;
    },

    takeRedo() {
      const command = undone.pop();
      if (command) {
        done.push(command);
      }
      return command;
    },

    clear() {
      done.length = 0;
      undone.length = 0;
    },
  };
}
