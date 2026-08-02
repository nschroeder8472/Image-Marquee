import { describe, expect, it } from 'vitest';

import {
  formatPointer,
  frameOf,
  parsePointer,
  remapFrame,
  valueAt,
  withValueAt,
  withoutValueAt,
} from './pointer';

function aDocument(): Record<string, unknown> {
  return {
    version: 1,
    theme: { palette: { accent: '#5B8CFF' } },
    frames: [
      { caption: { text: 'one' }, device: { source: 'shots/one.png', scale: 0.82 } },
      { layout: 'caption-bottom' },
    ],
  };
}

describe('parsing a pointer', () => {
  it('reads the empty pointer as the document root', () => {
    expect(parsePointer('')).toEqual([]);
  });

  it('splits on slashes', () => {
    expect(parsePointer('/frames/0/device/scale')).toEqual(['frames', '0', 'device', 'scale']);
  });

  it('unescapes a slash inside a token', () => {
    expect(parsePointer('/theme/fonts/shots~1title')).toEqual(['theme', 'fonts', 'shots/title']);
  });

  /** `~1` before `~0`, or `~01` decodes to `/` instead of the `~1` it encodes. */
  it('unescapes a literal tilde-one without turning it into a slash', () => {
    expect(parsePointer('/~01')).toEqual(['~1']);
  });

  it('refuses a string that does not start at the root', () => {
    expect(() => parsePointer('frames/0')).toThrow(SyntaxError);
  });

  it('round-trips a token that needs escaping', () => {
    const tokens = ['theme', 'a/b~c'];

    expect(parsePointer(formatPointer(tokens))).toEqual(tokens);
  });
});

describe('reading a value', () => {
  it('walks objects and array indices', () => {
    expect(valueAt(aDocument(), '/frames/0/device/scale')).toBe(0.82);
  });

  it('returns the whole document for the empty pointer', () => {
    const document = aDocument();

    expect(valueAt(document, '')).toBe(document);
  });

  it('reports nothing rather than throwing where the path is absent', () => {
    expect(valueAt(aDocument(), '/frames/1/device/scale')).toBeUndefined();
  });

  it('reports nothing for an index the array does not have', () => {
    expect(valueAt(aDocument(), '/frames/7')).toBeUndefined();
  });
});

describe('writing a value', () => {
  it('replaces what the pointer addresses', () => {
    const written = withValueAt(aDocument(), '/frames/0/device/scale', 0.9);

    expect(valueAt(written, '/frames/0/device/scale')).toBe(0.9);
  });

  it('leaves the document it was given untouched', () => {
    const document = aDocument();

    withValueAt(document, '/frames/0/device/scale', 0.9);

    expect(valueAt(document, '/frames/0/device/scale')).toBe(0.82);
  });

  /**
   * Only the spine is copied. A repaint decides what moved by comparing the
   * objects it holds, so copying siblings would report every frame as changed.
   */
  it('shares the branches the write did not pass through', () => {
    const document = aDocument();

    const written = withValueAt(document, '/frames/0/device/scale', 0.9) as typeof document;

    expect(written['theme']).toBe(document['theme']);
    expect((written['frames'] as unknown[])[1]).toBe((document['frames'] as unknown[])[1]);
  });

  it('creates an absent intermediate, so a minimal document is still editable', () => {
    const written = withValueAt(aDocument(), '/frames/1/caption/color', '#FFFFFF');

    expect(valueAt(written, '/frames/1/caption/color')).toBe('#FFFFFF');
  });

  /**
   * `/frames/1/layout` holds the preset string `caption-bottom`. Expanding it
   * means replacing the string with an object, which is a write one token
   * shorter — writing through it would silently produce a document of indexed
   * characters.
   */
  it('refuses to write into a primitive', () => {
    expect(() => withValueAt(aDocument(), '/frames/1/layout/captionAt', 'top')).toThrow(RangeError);
  });

  it('refuses an index the array does not have', () => {
    expect(() => withValueAt(aDocument(), '/frames/7/layout', 'hero-crop')).toThrow(RangeError);
  });

  it('refuses to replace the document root', () => {
    expect(() => withValueAt(aDocument(), '', {})).toThrow(RangeError);
  });
});

describe('deleting a value', () => {
  it('removes the key the pointer addresses', () => {
    const erased = withoutValueAt(aDocument(), '/frames/0/device/scale');

    expect(valueAt(erased, '/frames/0/device/scale')).toBeUndefined();
    expect(valueAt(erased, '/frames/0/device/source')).toBe('shots/one.png');
  });

  it('splices an array element out rather than leaving a hole', () => {
    const erased = withoutValueAt(aDocument(), '/frames/0');

    expect(valueAt(erased, '/frames/0/layout')).toBe('caption-bottom');
    expect((valueAt(erased, '/frames') as unknown[]).length).toBe(1);
  });

  /** Identity is how a caller tells a deletion from a no-op without re-reading. */
  it('returns the same document when the path was never there', () => {
    const document = aDocument();

    expect(withoutValueAt(document, '/frames/1/device/scale')).toBe(document);
  });

  it('returns the same document for an index the array does not have', () => {
    const document = aDocument();

    expect(withoutValueAt(document, '/frames/7')).toBe(document);
  });

  it('leaves the document it was given untouched', () => {
    const document = aDocument();

    withoutValueAt(document, '/frames/0/device/scale');

    expect(valueAt(document, '/frames/0/device/scale')).toBe(0.82);
  });
});

/**
 * A scene document is data. Everything here treats it as data, including the
 * key names a model or a hand edit might choose — nothing walks the prototype
 * chain, and nothing reparents an object by writing to it.
 */
describe('keys the language would answer for', () => {
  it('reads an inherited member as absent', () => {
    expect(valueAt(aDocument(), '/toString')).toBeUndefined();
    expect(valueAt(aDocument(), '/theme/constructor')).toBeUndefined();
  });

  it('treats a delete of an inherited member as the no-op it is', () => {
    const document = aDocument();

    expect(withoutValueAt(document, '/toString')).toBe(document);
  });

  it('stores a key called __proto__ instead of reparenting the object', () => {
    const written = withValueAt(aDocument(), '/theme/__proto__', 'a string');

    expect(valueAt(written, '/theme/__proto__')).toBe('a string');
    expect(Object.getPrototypeOf(valueAt(written, '/theme'))).toBe(Object.prototype);
  });

  it('does not read through __proto__ into a shared prototype', () => {
    const written = withValueAt(aDocument(), '/theme/__proto__/polluted', true);

    expect(valueAt(written, '/theme/__proto__/polluted')).toBe(true);
    expect(({} as Record<string, unknown>)['polluted']).toBeUndefined();
  });
});

/**
 * Locks and origins are keyed by JSON Pointer, which is a *position* in an
 * array the editor reorders. A pointer left alone across a renumbering
 * addresses a different property, and pruning does not catch it — a shifted
 * path resolves perfectly well, to the wrong thing.
 */
describe('following a frame that moved', () => {
  const shiftedDownByOne = (from: number) => (from === 0 ? undefined : from - 1);

  it('rewrites the index and keeps the rest of the pointer', () => {
    expect(remapFrame('/frames/2/device/scale', shiftedDownByOne)).toBe('/frames/1/device/scale');
  });

  it('rewrites a pointer that stops at the frame', () => {
    expect(remapFrame('/frames/2', shiftedDownByOne)).toBe('/frames/1');
  });

  it('drops a pointer into a frame that is gone', () => {
    expect(remapFrame('/frames/0/device/scale', shiftedDownByOne)).toBeUndefined();
  });

  it('leaves a pointer that names no frame alone', () => {
    expect(remapFrame('/theme/palette/accent', shiftedDownByOne)).toBe('/theme/palette/accent');
  });

  it('does not renumber a key that merely starts like the frames array', () => {
    expect(remapFrame('/framesPerSecond/2', shiftedDownByOne)).toBe('/framesPerSecond/2');
  });

  it('handles a two-digit index without touching the digits after it', () => {
    expect(remapFrame('/frames/10/caption/text', (at) => at + 1)).toBe('/frames/11/caption/text');
  });
});

describe('the frame a pointer addresses', () => {
  it('reads the index out of a path inside a frame', () => {
    expect(frameOf('/frames/3/device/pose')).toBe(3);
  });

  it('reads a pointer that stops at the frame itself', () => {
    expect(frameOf('/frames/12')).toBe(12);
  });

  it('names no frame for a path that reaches all of them', () => {
    expect(frameOf('/defaults/device/scale')).toBeUndefined();
    expect(frameOf('/theme/palette/accent')).toBeUndefined();
  });

  it('does not mistake a longer key for the frames array', () => {
    expect(frameOf('/framesPerSecond/2')).toBeUndefined();
  });
});
