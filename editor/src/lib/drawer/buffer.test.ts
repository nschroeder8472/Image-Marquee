import { describe, expect, it } from 'vitest';

import { createJsonBuffer, serialize } from './buffer';
import type { Scene } from '../scene/generated';

const aScene = (caption = 'one'): Scene => ({
  version: 1,
  frames: [{ caption: { text: caption } }],
});

describe('a buffer nobody has typed into', () => {
  it('starts as the document', () => {
    const buffer = createJsonBuffer(aScene());

    expect(JSON.parse(buffer.text)).toEqual(aScene());
    expect(buffer.dirty).toBe(false);
  });

  it('takes a new document when one arrives', () => {
    const buffer = createJsonBuffer(aScene());

    buffer.syncFromDocument(aScene('elsewhere'));

    expect(JSON.parse(buffer.text)).toEqual(aScene('elsewhere'));
  });
});

/**
 * Flow T's rule, and the reason this module exists: re-serializing the model
 * into the buffer under a typing cursor destroys the edit in progress, and a
 * hand-written document is invalid for most of the time it takes to write.
 */
describe('a buffer the author is typing into', () => {
  it('is dirty from the first keystroke', () => {
    const buffer = createJsonBuffer(aScene());

    buffer.edit('{ "version": 1,');

    expect(buffer.dirty).toBe(true);
  });

  it('is not overwritten by a document that changed underneath it', () => {
    const buffer = createJsonBuffer(aScene());
    buffer.edit('{ "version": 1, "frames": [] } typing…');

    buffer.syncFromDocument(aScene('elsewhere'));

    expect(buffer.text).toBe('{ "version": 1, "frames": [] } typing…');
  });

  it('takes the document again once the edit is applied', () => {
    const buffer = createJsonBuffer(aScene());
    buffer.edit(serialize(aScene('typed')));
    buffer.apply();

    buffer.syncFromDocument(aScene('elsewhere'));

    expect(JSON.parse(buffer.text)).toEqual(aScene('elsewhere'));
  });

  it('takes the document again when the edit is discarded', () => {
    const buffer = createJsonBuffer(aScene());
    buffer.edit('half a document');

    buffer.reset(aScene('elsewhere'));

    expect(buffer.dirty).toBe(false);
    expect(JSON.parse(buffer.text)).toEqual(aScene('elsewhere'));
  });
});

describe('applying the buffer', () => {
  it('hands back the document it parsed', () => {
    const buffer = createJsonBuffer(aScene());
    buffer.edit(serialize(aScene('typed')));

    const result = buffer.apply();

    expect(result).toEqual({ kind: 'applied', scene: aScene('typed') });
  });

  it('keeps the buffer when the text will not parse', () => {
    const buffer = createJsonBuffer(aScene());
    buffer.edit('{ "version": 1,, }');

    const result = buffer.apply();

    expect(result.kind).toBe('invalid');
    expect(buffer.text).toBe('{ "version": 1,, }');
    expect(buffer.dirty).toBe(true);
  });

  /**
   * `JSON.parse` proves syntax and nothing else. Without the shape check the
   * cast on the next line claims a document the views below would iterate, and
   * `{}` becomes a scene with no `frames` — a `TypeError` in every one of them.
   */
  it('refuses well-formed JSON that is not a document', () => {
    const buffer = createJsonBuffer(aScene());

    for (const text of ['{}', '[]', 'null', '{ "frames": 3 }']) {
      buffer.edit(text);
      expect(buffer.apply().kind, text).toBe('invalid');
    }
  });

  it('explains why, rather than failing silently', () => {
    const buffer = createJsonBuffer(aScene());
    buffer.edit('{}');

    const result = buffer.apply();

    expect(result.kind === 'invalid' && result.diagnostics[0]?.message).toContain('frames');
  });
});

describe('what the worker said', () => {
  it('holds the diagnostics for the current text', () => {
    const buffer = createJsonBuffer(aScene());
    const complaint = {
      code: { code: 'unknown-key' as const },
      message: 'no such property',
      path: '/frames/0/nope',
      severity: 'warning' as const,
    };

    buffer.report([complaint]);

    expect(buffer.diagnostics).toEqual([complaint]);
  });

  it('drops them when the document replaces the text', () => {
    const buffer = createJsonBuffer(aScene());
    buffer.report([
      { code: { code: 'unknown-key' }, message: 'stale', path: '', severity: 'warning' },
    ]);

    buffer.syncFromDocument(aScene('elsewhere'));

    expect(buffer.diagnostics).toEqual([]);
  });
});

describe('the text a document becomes', () => {
  it('is indented, and ends with a newline like a file should', () => {
    const text = serialize(aScene());

    expect(text.endsWith('}\n')).toBe(true);
    expect(text).toContain('\n  "frames"');
  });

  /** A re-sync must not look like an edit, or the drawer would fight itself. */
  it('is stable across calls', () => {
    expect(serialize(aScene())).toBe(serialize(aScene()));
  });
});
