import { describe, expect, it } from 'vitest';

import { checkCoverage, endsWith, hintFor, terminalsIn, walkSchema } from './manifest.mjs';

/** A schema shaped the way `schemars` shapes the real one. */
function schemaOf(properties, defs = {}) {
  return { type: 'object', properties, $defs: defs };
}

/** What `Option<T>` becomes: the type, plus an arm that describes nothing. */
const optional = (node) => ({ anyOf: [node, { type: 'null' }] });

const pathsOf = (leaves) => leaves.map((leaf) => leaf.path);
const leafAt = (leaves, path) => leaves.find((leaf) => leaf.path === path);

describe('walking scalars', () => {
  it('finds a leaf for each property', () => {
    const leaves = walkSchema(schemaOf({ scale: { type: 'number' }, on: { type: 'boolean' } }));

    expect(pathsOf(leaves)).toEqual(['/scale', '/on']);
    expect(leafAt(leaves, '/on').type).toBe('boolean');
  });

  it('carries an enum through as its choices', () => {
    const leaves = walkSchema(schemaOf({ align: { type: 'string', enum: ['left', 'right'] } }));

    expect(leafAt(leaves, '/align')).toMatchObject({ type: 'enum', choices: ['left', 'right'] });
  });

  it('reports a range only when the schema bounds both ends', () => {
    const leaves = walkSchema(
      schemaOf({
        bounded: { type: 'number', minimum: -45, maximum: 45 },
        open: { type: 'number', minimum: 0 },
      }),
    );

    expect(leafAt(leaves, '/bounded').range).toEqual({ min: -45, max: 45 });
    expect(leafAt(leaves, '/open').range).toBeUndefined();
  });

  /**
   * `schemars` bounds every sized integer by its own type. True, and useless:
   * a font weight is `u16`, and a slider across 65 536 positions is worse than
   * a numeric field.
   */
  it('does not mistake an integer type width for a range', () => {
    const leaves = walkSchema(
      schemaOf({ weight: { type: 'integer', format: 'uint16', minimum: 0, maximum: 65535 } }),
    );

    expect(leafAt(leaves, '/weight').range).toBeUndefined();
  });

  it('keeps a declared range on a float', () => {
    const leaves = walkSchema(
      schemaOf({ tilt: { type: 'number', format: 'float', minimum: -45, maximum: 45 } }),
    );

    expect(leafAt(leaves, '/tilt').range).toEqual({ min: -45, max: 45 });
  });

  it('escapes a key that would otherwise split the pointer', () => {
    const leaves = walkSchema(schemaOf({ 'a/b': { type: 'string' } }));

    expect(pathsOf(leaves)).toEqual(['/a~1b']);
  });
});

describe('walking structure', () => {
  it('descends into an array with one wildcard', () => {
    const leaves = walkSchema(
      schemaOf({ frames: { type: 'array', items: { type: 'object', properties: { x: { type: 'number' } } } } }),
    );

    expect(pathsOf(leaves)).toEqual(['/frames/*/x']);
  });

  /** `theme.palette` — the keys are the author's, so the manifest describes the value. */
  it('descends into a map with one wildcard', () => {
    const leaves = walkSchema(
      schemaOf({ palette: { type: 'object', additionalProperties: { type: 'string' } } }),
    );

    expect(pathsOf(leaves)).toEqual(['/palette/*']);
  });

  it('follows a reference and remembers what it was', () => {
    const leaves = walkSchema(
      schemaOf({ colour: { $ref: '#/$defs/Rgba' } }, { Rgba: { type: 'string', pattern: '^#' } }),
    );

    expect(leafAt(leaves, '/colour').ref).toBe('Rgba');
  });

  it('refuses a reference the schema does not define', () => {
    expect(() => walkSchema(schemaOf({ missing: { $ref: '#/$defs/Nothing' } }))).toThrow(
      'which it does not define',
    );
  });
});

/**
 * The arm every optional field carries describes nothing. Left in place it
 * looks like a scalar form of the union — which typed `size` as a string
 * instead of the number a slider writes, and gave `background` a typeless
 * control of its own beside the seven real ones.
 */
describe('the null arm optionality adds', () => {
  it('unwraps an optional object to the object', () => {
    const leaves = walkSchema(
      schemaOf({ device: optional({ type: 'object', properties: { scale: { type: 'number' } } }) }),
    );

    expect(pathsOf(leaves)).toEqual(['/device/scale']);
  });

  it('does not leave a control standing for the field itself', () => {
    const leaves = walkSchema(
      schemaOf({ device: optional({ type: 'object', properties: { scale: { type: 'number' } } }) }),
    );

    expect(leafAt(leaves, '/device')).toBeUndefined();
  });

  it('unwraps an optional union to the union', () => {
    const leaves = walkSchema(
      schemaOf(
        { size: optional({ $ref: '#/$defs/Dimension' }) },
        { Dimension: { oneOf: [{ type: 'number' }, { type: 'string', pattern: '^auto$' }] } },
      ),
    );

    expect(leafAt(leaves, '/size').type).toBe('number');
  });

  it('unwraps an optional array written as a type list', () => {
    const leaves = walkSchema(
      schemaOf({ overlays: { type: ['array', 'null'], items: { type: 'object', properties: { o: { type: 'number' } } } } }),
    );

    expect(pathsOf(leaves)).toEqual(['/overlays/*/o']);
  });

  it('keeps the field description over the one on the type it unwraps to', () => {
    const leaves = walkSchema(
      schemaOf(
        { size: { description: 'the autoFit case', anyOf: [{ $ref: '#/$defs/D' }, { type: 'null' }] } },
        { D: { description: 'a length', type: 'number' } },
      ),
    );

    expect(leafAt(leaves, '/size').description).toBe('the autoFit case');
  });
});

/**
 * §8.2: a slot with a semantic form needs the form selectable *and* the
 * concrete value editable. One union produces both.
 */
describe('a union of a name and the thing it expands to', () => {
  const pose = () =>
    schemaOf(
      { pose: { anyOf: [{ $ref: '#/$defs/Preset' }, { $ref: '#/$defs/Angles' }] } },
      {
        Preset: { type: 'string', enum: ['flat', 'iso-left'] },
        Angles: { type: 'object', properties: { rotateY: { type: 'number' } } },
      },
    );

  it('emits the name as choices on the slot itself', () => {
    expect(leafAt(walkSchema(pose()), '/pose')).toMatchObject({
      type: 'enum',
      choices: ['flat', 'iso-left'],
      semantic: 'preset',
    });
  });

  it('emits the expanded form as its own controls', () => {
    expect(leafAt(walkSchema(pose()), '/pose/rotateY').type).toBe('number');
  });

  it('collapses a union of scalars into one slot', () => {
    const leaves = walkSchema(
      schemaOf({ colour: { oneOf: [{ type: 'string', pattern: '^@' }, { type: 'string', pattern: '^#' }] } }),
    );

    expect(pathsOf(leaves)).toEqual(['/colour']);
  });

  /** A discriminated union: each branch declares its own `type` const. */
  it('unions the discriminators of every branch into one dropdown', () => {
    const leaves = walkSchema(
      schemaOf({
        background: {
          oneOf: [
            { type: 'object', properties: { type: { const: 'solid' }, color: { type: 'string' } } },
            { type: 'object', properties: { type: { const: 'mesh' }, seed: { type: 'integer' } } },
          ],
        },
      }),
    );

    expect(leafAt(leaves, '/background/type').choices).toEqual(['solid', 'mesh']);
    expect(pathsOf(leaves)).toContain('/background/color');
    expect(pathsOf(leaves)).toContain('/background/seed');
  });

  it('refuses branches that disagree about what a slot holds', () => {
    expect(() =>
      walkSchema(
        schemaOf({
          fill: {
            oneOf: [
              { type: 'object', properties: { at: { type: 'number' } } },
              { type: 'object', properties: { at: { type: 'boolean' } } },
            ],
          },
        }),
      ),
    ).toThrow('the manifest cannot choose a widget for it');
  });
});

describe('a control that owns a subtree', () => {
  const inset = () =>
    schemaOf({
      padding: { type: 'object', properties: { top: { type: 'number' }, left: { type: 'number' } } },
    });

  it('stops the walk and emits one entry', () => {
    const leaves = walkSchema(inset(), { terminals: ['padding'] });

    expect(pathsOf(leaves)).toEqual(['/padding']);
  });

  it('matches on a token boundary, not on any substring', () => {
    expect(endsWith('/frames/*/device/padding', 'padding')).toBe(true);
    expect(endsWith('/frames/*/device/innerpadding', 'padding')).toBe(false);
  });

  /** One row covers the same control on `/defaults` and on every frame. */
  it('matches the same suffix under two parents', () => {
    expect(endsWith('/defaults/device/pose', 'device/pose')).toBe(true);
    expect(endsWith('/frames/*/device/pose', 'device/pose')).toBe(true);
  });

  it('treats a suffix starting at the root as an absolute path', () => {
    expect(endsWith('/sheet/continuous', '/sheet/continuous')).toBe(true);
    expect(endsWith('/frames/*/sheet/continuous', '/sheet/continuous')).toBe(false);
  });
});

describe('choosing the hint for a path', () => {
  const hints = {
    color: { label: 'Colour' },
    'background/color': { label: 'Background colour' },
  };

  it('takes the longest suffix that matches', () => {
    expect(hintFor('/frames/*/background/color', hints).label).toBe('Background colour');
  });

  it('falls back to a shorter suffix where the longer one does not match', () => {
    expect(hintFor('/frames/*/caption/color', hints).label).toBe('Colour');
  });

  it('gives an unmatched path no hint at all, rather than a wrong one', () => {
    expect(hintFor('/frames/*/device/scale', hints)).toEqual({});
  });

  /**
   * The reason no tie-break exists. Suffixes match on token boundaries, so two
   * that both match one path are nested and cannot be the same length —
   * declaration order never gets to decide.
   */
  it('is not affected by the order the hints are declared in', () => {
    const forwards = { color: { label: 'Colour' }, 'background/color': { label: 'Background' } };
    const backwards = { 'background/color': { label: 'Background' }, color: { label: 'Colour' } };
    const path = '/frames/*/background/color';

    expect(hintFor(path, forwards)).toEqual(hintFor(path, backwards));
  });

  it('does not match a suffix that starts mid-token', () => {
    expect(hintFor('/frames/*/caption/size', { 'ption/size': { label: 'wrong' } })).toEqual({});
  });

  it('matches an absolute key only against the whole path', () => {
    const absolute = { '/sheet/continuous': { label: 'Continuous sheet' } };

    expect(hintFor('/sheet/continuous', absolute).label).toBe('Continuous sheet');
    expect(hintFor('/frames/0/sheet/continuous', absolute)).toEqual({});
  });
});

/**
 * A hand-maintained list of terminal paths beside the hints was two statements
 * of one fact, and they drifted immediately: six paths were hinted `position`
 * while three were listed terminal, so the rail rendered a point widget *and*
 * separate X/Y fields writing the same slots.
 */
describe('which paths own their subtree', () => {
  const owns = ['inset4', 'position'];

  it('reads them off the widget each path is hinted with', () => {
    const hints = {
      padding: { kind: 'inset4' },
      'device/position': { kind: 'position' },
      'device/scale': { kind: 'slider' },
    };

    expect(terminalsIn(hints, owns).sort()).toEqual(['device/position', 'padding']);
  });

  it('picks up a newly hinted owner without anything else being edited', () => {
    const hints = { padding: { kind: 'inset4' }, 'background/at': { kind: 'position' } };

    expect(terminalsIn(hints, owns)).toContain('background/at');
  });

  it('ignores a hint that sets no widget', () => {
    expect(terminalsIn({ anchor: { label: 'Anchor' } }, owns)).toEqual([]);
  });
});

/**
 * The gate that makes constraint #8 enforced rather than intended. These are
 * the falsifications: each one is a way the inventory could quietly stop
 * covering the schema, and each must fail the build.
 */
describe('the coverage gate', () => {
  const schema = () =>
    schemaOf({
      device: {
        type: 'object',
        properties: { scale: { type: 'number' }, source: { type: 'string' } },
      },
      version: { type: 'integer' },
    });

  it('passes when every leaf has a control', () => {
    expect(checkCoverage(schema(), {})).toMatchObject({ leaves: 3, controls: 3, excluded: 0 });
  });

  it('names the leaves a terminal owns rather than giving each its own control', () => {
    const counts = checkCoverage(schema(), { terminals: ['device'] });

    expect(counts.absorbed).toEqual(['/device/scale', '/device/source']);
    expect(counts.direct).toBe(1);
  });

  /** `direct + absorbed + excluded` accounts for every leaf, always. */
  it('accounts for every leaf exactly once', () => {
    const counts = checkCoverage(schema(), {
      terminals: ['device'],
      exclusions: [{ path: '/version', why: 'a migration, not an edit' }],
    });

    expect(counts.direct + counts.absorbed.length + counts.excluded).toBe(counts.leaves);
  });

  /**
   * The failure the second walk exists to catch. A terminal stops the walk, so
   * a field added below it later is adopted by a widget nobody told — a control
   * that exists in the schema and nowhere a human can see.
   */
  it('names a field added under a terminal, so the diff says which one', () => {
    const grown = schemaOf({
      device: {
        type: 'object',
        properties: { scale: { type: 'number' }, source: { type: 'string' } },
      },
      version: { type: 'integer' },
    });
    grown.properties.device.properties.tilt = { type: 'number' };

    const counts = checkCoverage(grown, { terminals: ['device'] });

    expect(counts.absorbed).toContain('/device/tilt');
  });

  it('fails when a leaf has neither a control nor an exclusion', () => {
    // A schema the walker cannot reach every leaf of: the exclusion removes the
    // only owner of a subtree that still exists.
    expect(() =>
      checkCoverage(schema(), { exclusions: [{ path: '/device', why: 'wrongly excluded' }] }),
    ).toThrow('excluded but no longer in the schema');
  });

  it('fails when an exclusion names a path the schema no longer has', () => {
    expect(() =>
      checkCoverage(schema(), { exclusions: [{ path: '/device/removed', why: 'stale' }] }),
    ).toThrow('excluded but no longer in the schema');
  });

  it('counts an excluded leaf as excluded rather than as a control', () => {
    const counts = checkCoverage(schema(), {
      exclusions: [{ path: '/version', why: 'a migration, not an edit' }],
    });

    expect(counts).toMatchObject({ controls: 2, direct: 2, excluded: 1 });
    expect(counts.absorbed).toEqual([]);
  });

  /** An exclusion covers itself and nothing else. */
  it('does not let an exclusion silently take a subtree with it', () => {
    const nested = schemaOf({
      meta: {
        type: 'object',
        properties: {
          origins: { type: 'object', additionalProperties: { type: 'object', properties: { preset: { type: 'string' } } } },
        },
      },
    });

    expect(() =>
      checkCoverage(nested, { exclusions: [{ path: '/meta/origins/*', why: 'editor state' }] }),
    ).toThrow('excluded but no longer in the schema');
  });
});
