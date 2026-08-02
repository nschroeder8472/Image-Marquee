/**
 * Recognising a semantic value, recording what it was, and putting it back.
 *
 * §8.2: `pose: "iso-left"`, `@accent`, `"top-left"` and `size: "auto"` each
 * expand to concrete form the instant a human grabs a control — silently and
 * losslessly, with the semantic form still selectable afterwards. Expansion is
 * lossy, so the origin is *recorded* rather than recomputed.
 *
 * **This is not resolution.** Nothing here works out what `iso-left` means —
 * that is `Resolver::expand_at`, in Rust, and a second implementation of it is
 * the drift the whole boundary exists to prevent. What is here is recognising
 * the shape of a value, and reversing a substitution the document itself
 * remembers.
 */

import type { ConcreteValue, SemanticOrigin } from '../scene/generated';
import type { SemanticKind } from '../manifest';

/** The sigil that marks a palette or font reference. */
const TOKEN = '@';

/**
 * Whether the document is holding the semantic form of this slot.
 *
 * Every semantic form is a string, so for three of the four kinds that is the
 * whole test — a concrete pose is an object, a concrete position is a point, a
 * concrete `auto` size is a number. A token is the exception: its concrete form
 * is *also* a string (`#5B8CFF`), which is exactly why the reference syntax
 * carries a sigil.
 */
export function isSemantic(value: unknown, kind: SemanticKind): boolean {
  if (typeof value !== 'string') {
    return false;
  }
  return kind === 'token' ? value.startsWith(TOKEN) : true;
}

/** What to record in `meta.origins` for a value about to be replaced. */
export function originOf(value: string, kind: SemanticKind): SemanticOrigin {
  switch (kind) {
    case 'token':
      // Stored bare: the `@` belongs to the reference syntax, not to the name,
      // so `theme.palette` keys and `"@accent"` share one spelling.
      return { token: value.slice(TOKEN.length) };
    case 'named-region':
      return { named: value as Extract<SemanticOrigin, { named: unknown }>['named'] };
    case 'auto':
      return 'auto';
    case 'preset':
      return { preset: value };
  }
}

/**
 * The document value an origin stands for — the revert arrow's whole job.
 *
 * The inverse of `originOf`, and deliberately total: a record this cannot read
 * would leave the arrow doing nothing with no way to find out why.
 */
export function valueOfOrigin(origin: SemanticOrigin): string | undefined {
  if (origin === 'auto') {
    return 'auto';
  }
  if ('preset' in origin) {
    return origin.preset;
  }
  if ('token' in origin) {
    return `${TOKEN}${origin.token}`;
  }
  if ('named' in origin) {
    return origin.named;
  }
  return undefined;
}

/**
 * Unwraps what layout computed into the plain value the document holds.
 *
 * `ConcreteValue` is a tagged envelope for crossing the boundary; the document
 * stores the value itself. Unwrapping a transport tag is not resolution — the
 * resolving already happened, in Rust, and this is reading the answer.
 */
export function concreteOf(computed: ConcreteValue): unknown {
  if ('number' in computed) {
    return computed.number;
  }
  if ('color' in computed) {
    return computed.color;
  }
  if ('point' in computed) {
    return computed.point;
  }
  if ('angles' in computed) {
    return computed.angles;
  }
  return computed.text;
}
