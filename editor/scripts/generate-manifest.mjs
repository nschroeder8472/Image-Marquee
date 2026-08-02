// Regenerates `src/lib/manifest/manifest.gen.ts` from the Rust schema.
//
//   npm run gen:manifest     write the file
//   npm run check:manifest   fail if writing it would change anything (CI)
//
// Two guarantees, and the second is the point of the whole arrangement:
//
// * **Regeneration is a no-op.** Same guard as `generated.ts` — without it, a
//   generated file silently becomes hand-maintained the first time someone
//   patches the output directly.
// * **Coverage.** Every leaf the schema can address has a control or an
//   explicit exclusion with a reason. This is what makes constraint #8 — "no
//   property reachable only through a preset, template or the AI" — an enforced
//   property rather than an intention that decays on the next schema addition.
//
// `hints.ts` is TypeScript and this is Node, so the hints are transpiled with
// the `typescript` the project already pins rather than parsed by hand or
// duplicated into a second format.

import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import ts from 'typescript';

import { checkCoverage, endsWith, hintFor, terminalsIn, walkSchema } from './lib/manifest.mjs';

const EDITOR = dirname(dirname(fileURLToPath(import.meta.url)));
const MANIFEST = join(EDITOR, 'src', 'lib', 'manifest');
const TARGET = join(MANIFEST, 'manifest.gen.ts');
const HINTS = join(MANIFEST, 'hints.ts');

/** Default step by type, where no hint says otherwise. */
const STEP = { integer: 1, number: 0.01 };

function emitSchema() {
  const json = execFileSync(
    'cargo',
    ['run', '--quiet', '--package', 'marquee-scene', '--bin', 'emit-schema'],
    { cwd: dirname(EDITOR), encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 },
  );
  return JSON.parse(json);
}

/**
 * Loads `hints.ts` as a module.
 *
 * Type-only imports erase, so the transpiled output has no imports left and a
 * data URL is enough. Authoring the hints in JavaScript instead would cost the
 * type checking that keeps a typo in a widget kind from reaching the rail.
 */
async function loadHints() {
  const source = readFileSync(HINTS, 'utf8');
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
    fileName: 'hints.ts',
  });

  return import(`data:text/javascript;base64,${Buffer.from(outputText, 'utf8').toString('base64')}`);
}

function groupFor(path, rules, fallback) {
  return rules.find((rule) => path.includes(rule.match))?.group ?? fallback;
}

/**
 * `rotateY` → `Rotate Y`, `letterSpacing` → `Letter Spacing`.
 *
 * A derived label is not a good label — it is a label that exists, so a field
 * added to the schema is editable before anyone writes a row for it.
 */
function labelFor(path) {
  const token = path.split('/').filter((part) => part !== '*').pop() ?? '';
  return token
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2')
    .replace(/^./, (first) => first.toUpperCase());
}

/** The widget a leaf gets when no hint upgrades it. */
function kindFor(leaf) {
  if (leaf.choices) {
    return 'enum';
  }
  switch (leaf.type) {
    case 'boolean':
      return 'toggle';
    case 'number':
    case 'integer':
      return leaf.range ? 'slider' : 'numeric';
    default:
      return 'text';
  }
}

function entryFor(leaf, hints) {
  const hint = hintFor(leaf.path, hints.HINTS);
  const range = leaf.range
    ? { ...leaf.range, step: hint.step ?? STEP[leaf.type] ?? 1 }
    : undefined;

  return {
    path: leaf.path,
    kind: hint.kind ?? kindFor(leaf),
    label: hint.label ?? labelFor(leaf.path),
    group: hint.group ?? groupFor(leaf.path, hints.GROUP_RULES, hints.DEFAULT_GROUP),
    order: hint.order ?? leaf.order,
    ...(range ? { range } : {}),
    ...(leaf.choices ? { choices: leaf.choices } : {}),
    ...(leaf.semantic ? { semantic: leaf.semantic } : {}),
    ...(hint.unit ? { unit: hint.unit } : {}),
    ...(styles(leaf.path, hints.IDENTITY) ? { style: true } : {}),
  };
}

/**
 * Whether copy-style carries this path (Flow S).
 *
 * Only inside a frame: `/defaults` and the globals are not what a selection
 * copies from. Identity paths are excluded because pasting a style over eight
 * frames must not give all eight the same screenshot or the same caption.
 */
function styles(path, identity) {
  return path.startsWith('/frames/') && !identity.some((suffix) => endsWith(path, suffix));
}

function render(entries, exclusions, counts) {
  const rows = entries
    .map((entry) => `  ${JSON.stringify(entry)},`)
    .join('\n');
  const reasons = exclusions
    .map((exclusion) => `  // ${exclusion.why}\n  ${JSON.stringify(exclusion.path)},`)
    .join('\n');
  const absorbed = counts.absorbed.map((path) => `  ${JSON.stringify(path)},`).join('\n');

  return `/* eslint-disable */
/**
 * GENERATED FILE — do not edit.
 *
 * Regenerate with \`npm run gen:manifest\` from \`editor/\`. CI runs
 * \`npm run check:manifest\`, which fails on any diff and on any schema leaf
 * that has neither a control nor an entry in EXCLUSIONS.
 *
 * ${counts.leaves} addressable schema leaves: ${counts.direct} with a control of
 * their own, ${counts.absorbed.length} owned by a control that covers a subtree,
 * ${counts.excluded} deliberately excluded. ${counts.controls} controls in all —
 * more than ${counts.direct}, because a control owning a subtree is one entry
 * standing for several leaves.
 */

import type { ManifestEntry } from './types';

export const MANIFEST: readonly ManifestEntry[] = [
${rows}
];

/**
 * Schema leaves deliberately without a control, with the reason each was
 * excluded. The coverage check reads this; an unlisted uncovered leaf fails CI.
 */
export const EXCLUSIONS: readonly string[] = [
${reasons}
];

/**
 * Schema leaves a control above them owns whole — an \`inset4\`'s four numbers, a
 * \`position\`'s point. Each has a control; none has one of its own.
 *
 * Listed by name rather than counted so that a field added under one of those
 * controls shows up here as a line in the diff. That widget may well be the
 * right owner, but it has to be somebody's decision rather than something the
 * generator did quietly.
 */
export const ABSORBED: readonly string[] = [
${absorbed}
];
`;
}

const hints = await loadHints();
const schema = emitSchema();
// Derived from the hints themselves: a path hinted with a widget that owns a
// subtree must not also emit controls for the slots that widget writes.
const terminals = terminalsIn(hints.HINTS, hints.OWNS_SUBTREE);
const counts = checkCoverage(schema, { terminals, exclusions: hints.EXCLUSIONS });

const excludedPaths = new Set(hints.EXCLUSIONS.map((exclusion) => exclusion.path));
const entries = walkSchema(schema, { terminals })
  .filter((leaf) => !excludedPaths.has(leaf.path))
  .map((leaf) => entryFor(leaf, hints));

const generated = render(entries, hints.EXCLUSIONS, counts);
const summary = `${counts.controls} controls, ${counts.absorbed.length} absorbed, ${counts.excluded} excluded`;

if (process.argv.includes('--check')) {
  const current = readFileSync(TARGET, 'utf8').replaceAll('\r\n', '\n');
  if (current !== generated) {
    console.error(
      'manifest.gen.ts is out of date with the Rust schema or with hints.ts.\n' +
        'Run `npm run gen:manifest` in editor/ and commit the result.',
    );
    process.exit(1);
  }
  console.log(`manifest.gen.ts matches the schema: ${summary}.`);
} else {
  writeFileSync(TARGET, generated, 'utf8');
  console.log(`wrote ${TARGET}: ${summary}.`);
}
