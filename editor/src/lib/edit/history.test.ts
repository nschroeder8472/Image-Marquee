import { describe, expect, it } from 'vitest';

import { createHistory } from './history';
import type { Command } from './types';

const write = (path: string): Command => ({
  kind: 'write',
  writes: [{ path, before: 1, after: 2 }],
});

const pathOf = (command: Command | undefined) =>
  command?.kind === 'write' ? command.writes[0]?.path : undefined;

describe('an empty stack', () => {
  it('has nothing to undo or redo', () => {
    const history = createHistory();

    expect(history.canUndo).toBe(false);
    expect(history.canRedo).toBe(false);
  });

  it('hands back nothing rather than throwing', () => {
    const history = createHistory();

    expect(history.takeUndo()).toBeUndefined();
    expect(history.takeRedo()).toBeUndefined();
  });
});

describe('pushing and reversing', () => {
  it('offers the newest command first', () => {
    const history = createHistory();
    history.push(write('/a'));
    history.push(write('/b'));

    expect(pathOf(history.takeUndo())).toBe('/b');
    expect(pathOf(history.takeUndo())).toBe('/a');
  });

  it('moves an undone command onto the redo side', () => {
    const history = createHistory();
    history.push(write('/a'));

    history.takeUndo();

    expect(history.canUndo).toBe(false);
    expect(history.canRedo).toBe(true);
  });

  it('moves a redone command back again', () => {
    const history = createHistory();
    history.push(write('/a'));
    history.takeUndo();

    expect(pathOf(history.takeRedo())).toBe('/a');
    expect(history.canUndo).toBe(true);
    expect(history.canRedo).toBe(false);
  });

  /**
   * Keeping the branch would mean redo applying an inverse against a document
   * that has moved on since the undo.
   */
  it('abandons the redo branch when a new edit arrives', () => {
    const history = createHistory();
    history.push(write('/a'));
    history.takeUndo();

    history.push(write('/b'));

    expect(history.canRedo).toBe(false);
  });

  it('returns to the starting point after equal undos and redos', () => {
    const history = createHistory();
    for (const path of ['/a', '/b', '/c']) {
      history.push(write(path));
    }

    for (let step = 0; step < 3; step += 1) {
      history.takeUndo();
    }
    for (let step = 0; step < 3; step += 1) {
      history.takeRedo();
    }

    expect(history.canUndo).toBe(true);
    expect(history.canRedo).toBe(false);
    expect(pathOf(history.takeUndo())).toBe('/c');
  });
});

describe('clearing', () => {
  it('leaves nothing on either side', () => {
    const history = createHistory();
    history.push(write('/a'));
    history.push(write('/b'));
    history.takeUndo();

    history.clear();

    expect(history.canUndo).toBe(false);
    expect(history.canRedo).toBe(false);
  });
});
