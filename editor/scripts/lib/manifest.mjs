// Walks `Scene::json_schema()` and enumerates every editable leaf.
//
// This is the half of the manifest that must not be hand-maintained. The
// inventory derives from the schema so that constraint #8 — "no property
// reachable only through a preset, template or the AI" — cannot decay silently
// as the schema grows. A field added in Rust appears here on the next
// regeneration, with its type's default widget, and gets a better one only if
// someone decides it deserves better.
//
// What it deliberately does not do is generate markup. A generic renderer over
// a small library of primitives keeps bespoke controls from fighting the
// generator, which is where full generation goes wrong.

/** Tokens that stand for "every element" — an array index or a map key. */
const WILDCARD = '*';

/** How many `$ref`/optionality layers one field may be wrapped in. */
const MAX_UNWRAP = 8;

/**
 * Every leaf the schema can address, in declaration order.
 *
 * A leaf is a slot that holds a value rather than more structure: a scalar, an
 * enum, or a union whose branches are all scalars. Unions that mix a scalar
 * with an object — `Pose`, `Layout`, `Position` — produce *both*, because §8.2
 * needs the semantic form selectable and the concrete form editable.
 */
export function walkSchema(schema, { terminals = [] } = {}) {
  const defs = schema.$defs ?? {};
  const found = new Map();
  let order = 0;

  /**
   * Follows a `$ref`, and unwraps the `null` arm that optionality adds.
   *
   * Every optional field arrives as `anyOf: [T, { type: "null" }]` or as
   * `type: ["array", "null"]`. That arm describes nothing, and left in place it
   * looks like a scalar form of the union — which would make `background`,
   * `layout` and `pose` each emit a typeless control beside the real ones and
   * would type `size` as a string instead of the number a slider writes.
   */
  const resolve = (node, depth = 0) => {
    if (depth > MAX_UNWRAP) {
      throw new Error('a schema definition unwraps into itself');
    }

    let name;
    let shape = node;

    if (shape.$ref) {
      name = shape.$ref.replace('#/$defs/', '');
      const target = defs[name];
      if (!target) {
        throw new Error(`the schema references ${shape.$ref}, which it does not define`);
      }
      // The reference's own siblings win: `{ $ref, default }` is a field
      // documenting itself, not a different type.
      const { $ref: _ref, ...siblings } = shape;
      shape = { ...target, ...siblings };
    }

    const union = shape.anyOf ? 'anyOf' : shape.oneOf ? 'oneOf' : undefined;
    if (union) {
      const kept = shape[union].filter((branch) => !isNull(branch));
      if (kept.length === 1) {
        // Optionality, not a choice. The field's own description is the more
        // specific one and survives the unwrapping.
        const inner = resolve(kept[0], depth + 1);
        return {
          node: { ...inner.node, ...(shape.description ? { description: shape.description } : {}) },
          name: inner.name ?? name,
        };
      }
      if (kept.length !== shape[union].length) {
        shape = { ...shape, [union]: kept };
      }
    }

    if (Array.isArray(shape.type)) {
      const types = shape.type.filter((type) => type !== 'null');
      shape = { ...shape, type: types.length === 1 ? types[0] : types };
    }

    return { node: shape, name };
  };

  const record = (path, leaf) => {
    const existing = found.get(path);
    found.set(path, existing ? merged(path, existing, leaf) : { ...leaf, path, order: order++ });
  };

  const descend = (node, path, seen) => {
    const { node: resolved, name } = resolve(node);

    // A hint can declare a whole subtree to be one control — `inset4` writes
    // four numbers, `position` writes a point. Descending would produce four
    // orphan sliders beside the control that already owns them.
    if (path !== '' && terminals.some((suffix) => endsWith(path, suffix))) {
      record(path, describe(resolved, name, semanticOf(name, [])));
      return;
    }

    // `Scene` does not contain itself, but a definition that did would walk
    // forever. Cheap to guard, and the failure is a hung build.
    if (name && seen.includes(name)) {
      return;
    }
    const deeper = name ? [...seen, name] : seen;

    const branches = resolved.anyOf ?? resolved.oneOf;
    if (branches) {
      const scalars = branches.map((branch) => resolve(branch).node).filter(isScalar);
      if (scalars.length > 0) {
        record(path, describe(collapse(resolved, scalars), name, semanticOf(name, scalars)));
      }
      for (const branch of branches) {
        const { node: shape } = resolve(branch);
        if (!isScalar(shape)) {
          descend(branch, path, deeper);
        }
      }
      return;
    }

    if (resolved.properties) {
      for (const [key, child] of Object.entries(resolved.properties)) {
        descend(child, `${path}/${escapeToken(key)}`, deeper);
      }
      return;
    }

    if (resolved.type === 'array' && resolved.items) {
      descend(resolved.items, `${path}/${WILDCARD}`, deeper);
      return;
    }

    // A map: `theme.palette`, `theme.fonts`. Its keys are author-chosen, so the
    // manifest describes the value and the control owns adding and removing.
    if (resolved.type === 'object' && resolved.additionalProperties) {
      descend(resolved.additionalProperties, `${path}/${WILDCARD}`, deeper);
      return;
    }

    record(path, describe(resolved, name, semanticOf(name, [])));
  };

  descend(schema, '', []);
  return [...found.values()].sort((a, b) => a.order - b.order);
}

/**
 * Every leaf the schema can address either renders, sits inside a control that
 * owns it, or is excluded on purpose. A leaf that is none of those throws.
 *
 * The walk happens **twice** — once with terminals and once without — because
 * comparing the manifest against itself would prove nothing: the manifest is
 * derived from the walk, so every leaf it visits gets a control by
 * construction. Only the second walk knows what a terminal swallowed.
 *
 * Two different mechanisms come out of that, and they catch different things:
 *
 * * A leaf with no owner **throws** here. That is a subtree orphaned by an
 *   exclusion at its root — a whole panel disappearing because one line was
 *   added to `EXCLUSIONS`.
 * * A leaf a terminal absorbed is **named** in `absorbed`, which the generator
 *   writes into the file. Adding a field under `Position` is legal — the
 *   position widget may well be the right owner — but it cannot happen
 *   silently: the generated file changes, `check:manifest` fails until someone
 *   regenerates, and the diff says which path the widget just adopted. A count
 *   alone would say only that the number moved.
 */
export function checkCoverage(schema, { terminals = [], exclusions = [] } = {}) {
  const complete = walkSchema(schema, {});
  const visible = walkSchema(schema, { terminals });
  const excluded = new Set(exclusions.map((exclusion) => exclusion.path));

  const stale = [...excluded].filter((path) => !complete.some((leaf) => leaf.path === path));
  if (stale.length > 0) {
    throw new Error(
      `excluded but no longer in the schema:\n  ${stale.join('\n  ')}\n` +
        'Remove them from EXCLUSIONS in hints.ts.',
    );
  }

  // An exclusion covers itself and nothing else. A subtree that vanishes
  // because its root was excluded is the failure this is looking for.
  const owners = visible.map((leaf) => leaf.path).filter((path) => !excluded.has(path));
  const orphans = complete
    .filter((leaf) => !excluded.has(leaf.path))
    .filter(
      (leaf) => !owners.some((owner) => leaf.path === owner || leaf.path.startsWith(`${owner}/`)),
    )
    .map((leaf) => leaf.path);

  if (orphans.length > 0) {
    throw new Error(
      `these schema leaves have no control and no exclusion:\n  ${orphans.join('\n  ')}\n` +
        'Give each one a control, or an entry in EXCLUSIONS in hints.ts saying why a\n' +
        'control would be wrong. Constraint #8: no property reachable only through a\n' +
        'preset, a template or the AI.',
    );
  }

  // Named, not counted: the diff has to be able to say which path a widget took
  // ownership of.
  const absorbed = complete
    .filter((leaf) => !excluded.has(leaf.path) && !owners.includes(leaf.path))
    .map((leaf) => leaf.path);

  return {
    /** Every addressable leaf, as if no control owned a subtree. */
    leaves: complete.length,
    /** Entries in the manifest. More than `direct`: a terminal is a control
     *  that stands for leaves the flat walk counts separately. */
    controls: owners.length,
    /** Leaves with a control of their own. `direct + absorbed + excluded === leaves`. */
    direct: complete.length - absorbed.length - excluded.size,
    excluded: excluded.size,
    absorbed,
  };
}

/**
 * What one leaf holds, in the terms the manifest publishes.
 *
 * `semantic` is passed in rather than read back off `node`, because by the time
 * a union has been collapsed into one slot the union shape is gone — and the
 * union shape is exactly what says a value has a semantic form. Reading the
 * collapsed node loses the `preset` marker on `pose`, `layout` and `shadow`,
 * which is what drives §8.2's modified dot and revert arrow.
 */
function describe(node, name, semantic) {
  const leaf = { type: kindOf(node), ref: name };

  const choices = choicesOf(node);
  if (choices.length > 0) {
    leaf.choices = choices;
  }

  const range = rangeOf(node);
  if (range) {
    leaf.range = range;
  }

  if (semantic) {
    leaf.semantic = semantic;
  }

  if (node.description) {
    leaf.description = node.description;
  }

  return leaf;
}

/**
 * The scalar branches of a union, as one leaf.
 *
 * `ColorRef` is `"@token" | "#RRGGBB"` and `Dimension` is `number | "auto" |
 * "12%"` — one slot the author types one value into, not two controls.
 */
function collapse(union, scalars) {
  const choices = scalars.flatMap(choicesOf);
  const patterns = scalars.map((scalar) => scalar.pattern).filter(Boolean);
  const numeric = scalars.find((scalar) => scalar.type === 'number' || scalar.type === 'integer');

  return {
    description: union.description,
    // A union of enums is still an enum. A union that mixes a number with a
    // string form (`auto`, `50%`) is typed by its numeric branch, because that
    // is the form a slider writes.
    type: choices.length > 0 && !numeric ? 'string' : (numeric?.type ?? 'string'),
    ...(choices.length > 0 ? { enum: choices } : {}),
    ...(patterns.length > 0 ? { pattern: patterns.join('|') } : {}),
    ...(numeric ? { minimum: numeric.minimum, maximum: numeric.maximum } : {}),
  };
}

function isNull(node) {
  return node.type === 'null';
}

function isScalar(node) {
  const branches = node.anyOf ?? node.oneOf;
  if (branches) {
    // `ShadowPreset` is itself an enum plus a const. A union of scalars is one.
    return branches.filter((branch) => !isNull(branch)).every(isScalar);
  }
  return !node.properties && !node.additionalProperties && node.type !== 'array';
}

function kindOf(node) {
  if (choicesOf(node).length > 0) {
    return 'enum';
  }
  return Array.isArray(node.type) ? (node.type.find((t) => t !== 'null') ?? 'string') : node.type;
}

function choicesOf(node) {
  if (node.const !== undefined) {
    return [node.const];
  }
  if (node.enum) {
    return [...node.enum];
  }
  const branches = node.anyOf ?? node.oneOf;
  return branches ? branches.flatMap(choicesOf) : [];
}

/** `uint8`, `int32` — a storage width rather than a described format. */
const INTEGER_WIDTH = /^u?int(8|16|32|64|128)$/;

/**
 * The bounds a slot declares, where they say something.
 *
 * A sized integer is bounded by its own type: `schemars` writes `u16` as
 * 0…65535, which is true and tells the rail nothing — a font weight rendered as
 * a slider across 65 536 positions is worse than a numeric field. Only bounds
 * that are not merely the width become a range, so a declared one still wins.
 */
function rangeOf(node) {
  if (node.minimum === undefined || node.maximum === undefined) {
    return undefined;
  }
  if (INTEGER_WIDTH.test(node.format ?? '')) {
    return undefined;
  }
  return { min: node.minimum, max: node.maximum };
}

/**
 * Which semantic form this slot accepts, if any (§8.2).
 *
 * Read from the *type*, not the path: `ColorRef` means the same thing wherever
 * it appears, and a path-keyed table would need a row for every slot that uses
 * one — the drift constraint #8 exists to prevent, in a different file.
 *
 * `branches` are already resolved. Asking the union itself would mean asking
 * `{ $ref }` nodes what values they offer, and a reference offers none until it
 * is followed.
 */
function semanticOf(name, branches) {
  switch (name) {
    case 'ColorRef':
    case 'FontRef':
      return 'token';
    case 'Position':
      return 'named-region';
    case 'Dimension':
      return 'auto';
    default:
      break;
  }

  // Everything else that offers a named form offers a preset: `Pose`,
  // `Layout`, `Shadow`, and any union that grows one later.
  return branches.some((branch) => choicesOf(branch).length > 0) ? 'preset' : undefined;
}

/**
 * Two branches of a union describing the same slot.
 *
 * A discriminated union is exactly this: every branch declares `type` with its
 * own `const`, and the union of those consts is the dropdown that chooses
 * between them. Branches that disagree about anything else are a schema the
 * generator cannot render honestly, and it says so rather than picking one.
 */
function merged(path, existing, incoming) {
  const choices = [...new Set([...(existing.choices ?? []), ...(incoming.choices ?? [])])];
  const type = choices.length > 0 ? 'enum' : existing.type;

  if (choices.length === 0 && existing.type !== incoming.type) {
    throw new Error(
      `${path} is a ${existing.type} in one branch and a ${incoming.type} in another; ` +
        'the manifest cannot choose a widget for it',
    );
  }

  return {
    ...existing,
    type,
    ...(choices.length > 0 ? { choices } : {}),
    range: existing.range ?? incoming.range,
    semantic: existing.semantic ?? incoming.semantic,
  };
}

/** RFC 6901: a key containing `/` or `~` is escaped inside a pointer. */
function escapeToken(token) {
  return token.replaceAll('~', '~0').replaceAll('/', '~1');
}

/**
 * The hint for a path: the longest matching suffix wins.
 *
 * The longest is always unique, so no tie-break is needed and none is written.
 * Suffixes match on token boundaries, so two that both match one path are
 * nested — each is a suffix of the other, and equal lengths would make them the
 * same string. An absolute key (one starting with `/`) has to equal the whole
 * path, which is longer than any relative suffix of it. Declaration order in
 * `hints.ts` therefore never decides anything.
 */
export function hintFor(path, hints) {
  let best = {};
  let length = -1;

  for (const [suffix, hint] of Object.entries(hints)) {
    if (endsWith(path, suffix) && suffix.length > length) {
      best = hint;
      length = suffix.length;
    }
  }

  return best;
}

/**
 * The paths whose hinted widget owns everything below them.
 *
 * Read off the hints rather than listed beside them, so a path hinted with a
 * subtree-owning widget cannot also emit controls for the slots that widget
 * already writes.
 */
export function terminalsIn(hints, ownsSubtree) {
  return Object.entries(hints)
    .filter(([, hint]) => hint.kind !== undefined && ownsSubtree.includes(hint.kind))
    .map(([suffix]) => suffix);
}

/**
 * Whether a path ends in a suffix, on a token boundary.
 *
 * Suffixes are how one row covers a control that exists on two documents —
 * `device/pose` is `/frames/*​/device/pose` and `/defaults/device/pose`, which
 * are the same control. A suffix starting with `/` is an absolute path instead,
 * for the sections that exist exactly once.
 */
export function endsWith(path, suffix) {
  return suffix.startsWith('/') ? path === suffix : path.endsWith(`/${suffix}`);
}
