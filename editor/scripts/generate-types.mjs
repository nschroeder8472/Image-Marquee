// Regenerates `src/lib/scene/generated.ts` from the Rust schema.
//
//   npm run gen:types     write the file
//   npm run check:types   fail if writing it would change anything (CI)
//
// The check is constraint #14: without it, generated-from-Rust silently becomes
// hand-maintained-in-TypeScript the first time someone patches the output
// directly, which is the parallel implementation the TS/Rust boundary rule
// exists to forbid. `json-schema-to-typescript` is pinned to an exact version
// for the same reason — a formatter change would read as a source change.

import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { compile } from 'json-schema-to-typescript';

const EDITOR = dirname(dirname(fileURLToPath(import.meta.url)));
const TARGET = join(EDITOR, 'src', 'lib', 'scene', 'generated.ts');

const BANNER = `/* eslint-disable */
/**
 * GENERATED FILE — do not edit.
 *
 * Regenerate with \`npm run gen:types\` from \`editor/\`. CI runs
 * \`npm run check:types\` and fails on any diff.
 */`;

function emitSchema() {
  const json = execFileSync(
    'cargo',
    ['run', '--quiet', '--package', 'marquee-scene', '--bin', 'emit-schema', '--', '--bundle'],
    { cwd: dirname(EDITOR), encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 },
  );
  return JSON.parse(json);
}

// A field that documents itself comes out of `schemars` as `{ $ref, description }`.
// The generator cannot name that node — it has keywords the definition does not —
// so it clones the whole interface under a numbered alias (`FrameSpec1`). Moving
// the reference under `allOf` leaves the description in place as a JSDoc comment
// and lets the named type be reused.
function referencesByThemselves(node) {
  if (Array.isArray(node)) return node.map(referencesByThemselves);
  if (node === null || typeof node !== 'object') return node;

  const rewritten = Object.fromEntries(
    Object.entries(node).map(([key, value]) => [key, referencesByThemselves(value)]),
  );
  if (!('$ref' in rewritten) || Object.keys(rewritten).length === 1) return rewritten;

  const { $ref, ...siblings } = rewritten;
  return { ...siblings, allOf: [{ $ref }] };
}

async function render() {
  const declarations = await compile(referencesByThemselves(emitSchema()), 'GeneratedTypes', {
    bannerComment: BANNER,
    additionalProperties: false,
    style: { singleQuote: true },
  });
  return declarations.replaceAll('\r\n', '\n');
}

const generated = await render();

if (process.argv.includes('--check')) {
  const current = readFileSync(TARGET, 'utf8').replaceAll('\r\n', '\n');
  if (current !== generated) {
    console.error(
      'generated.ts is out of date with the Rust schema.\n' +
        'Run `npm run gen:types` in editor/ and commit the result.',
    );
    process.exit(1);
  }
  console.log('generated.ts matches the schema.');
} else {
  mkdirSync(dirname(TARGET), { recursive: true });
  writeFileSync(TARGET, generated, 'utf8');
  console.log(`wrote ${TARGET}`);
}
