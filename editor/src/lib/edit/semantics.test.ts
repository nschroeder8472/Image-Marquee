import { describe, expect, it } from 'vitest';

import { concreteOf, isSemantic, originOf, valueOfOrigin } from './semantics';
import type { SemanticKind } from '../manifest';

describe('recognising a semantic value', () => {
  it('reads a preset name as semantic and the angles it expands to as not', () => {
    expect(isSemantic('iso-left', 'preset')).toBe(true);
    expect(isSemantic({ rotateY: 12, rotateX: 0, rotateZ: 0, focal: 2000 }, 'preset')).toBe(false);
  });

  it('reads a named region as semantic and the point it expands to as not', () => {
    expect(isSemantic('top-left', 'named-region')).toBe(true);
    expect(isSemantic({ x: 10, y: 20 }, 'named-region')).toBe(false);
  });

  it('reads auto as semantic and a measured size as not', () => {
    expect(isSemantic('auto', 'auto')).toBe(true);
    expect(isSemantic(44, 'auto')).toBe(false);
  });

  /**
   * The exception, and the reason the reference syntax carries a sigil at all:
   * a token's concrete form is *also* a string.
   */
  it('tells a token reference from the literal colour it resolves to', () => {
    expect(isSemantic('@accent', 'token')).toBe(true);
    expect(isSemantic('#5B8CFF', 'token')).toBe(false);
  });
});

describe('recording what a value was', () => {
  it('keeps a preset name', () => {
    expect(originOf('iso-left', 'preset')).toEqual({ preset: 'iso-left' });
  });

  /** Bare: the `@` belongs to the reference syntax, not to the name. */
  it('strips the sigil from a token', () => {
    expect(originOf('@accent', 'token')).toEqual({ token: 'accent' });
  });

  it('keeps a named region', () => {
    expect(originOf('top-left', 'named-region')).toEqual({ named: 'top-left' });
  });

  it('records auto as the bare string the schema uses', () => {
    expect(originOf('auto', 'auto')).toBe('auto');
  });
});

describe('putting a value back', () => {
  /** The revert arrow has to restore the document byte for byte. */
  it.each([
    ['preset', 'iso-left'],
    ['token', '@accent'],
    ['named-region', 'top-left'],
    ['auto', 'auto'],
  ] as const)('round-trips a %s', (kind: SemanticKind, value: string) => {
    expect(valueOfOrigin(originOf(value, kind))).toBe(value);
  });

  it('reports nothing for a record it cannot read, rather than a wrong value', () => {
    expect(valueOfOrigin({ unknown: 'shape' } as never)).toBeUndefined();
  });
});

describe('unwrapping what layout computed', () => {
  it('takes the number out of a measured size', () => {
    expect(concreteOf({ number: 44 })).toBe(44);
  });

  it('takes the colour out of a resolved token', () => {
    expect(concreteOf({ color: '#5B8CFF' })).toBe('#5B8CFF');
  });

  it('takes the point out of a resolved region', () => {
    expect(concreteOf({ point: { x: 10, y: 20 } })).toEqual({ x: 10, y: 20 });
  });

  it('takes the angles out of an expanded pose', () => {
    const angles = { rotateY: -12, rotateX: 4, rotateZ: 0, focal: 2000 };

    expect(concreteOf({ angles })).toEqual(angles);
  });

  it('takes the string out of a resolved caption', () => {
    expect(concreteOf({ text: 'Ship it' })).toBe('Ship it');
  });
});
