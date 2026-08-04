// Capability 5, checked: does the browser export the same file as the CLI?
//
//   npm run check:identity
//
// §2.7 and constraint #2 both rest on one claim — that the WASM build and the
// native CLI produce byte-identical PNGs from the same scene. Nothing else in
// the repository tests it, because nothing else runs both. `tiny-skia` compiles
// its SIMD path differently for wasm32 than for x86-64, so this is the check
// that would catch a float difference before it reached a store submission.
//
// The browser half goes through `serve` rather than reading files directly: the
// editor discovers assets from `/api/assets` and faces from `/api/fonts` and
// uploads both, so running the real routes exercises Flow H and Flow L instead
// of a shortcut that only this script would ever take. The fonts matter as much
// as the assets — a session left on its own built-in face is comparing a
// different font set against the CLI's and reporting the result as identity.

import { execFileSync, spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

import { encodePng } from './lib/png.mjs';

const EDITOR = dirname(dirname(fileURLToPath(import.meta.url)));
const REPO = dirname(EDITOR);
const SPEC_EXAMPLE = join(REPO, 'docs', 'examples', 'spec-section-7.json');
const DEVICE = 'iphone-6.9';
const LOCALE = 'en-US';
const PORT = 8793;

const run = (command, args, options = {}) =>
  execFileSync(command, args, { cwd: REPO, encoding: 'utf8', stdio: 'pipe', ...options });

/** A project holding the spec's own document and screenshots for it. */
function scaffold() {
  const root = mkdtempSync(join(tmpdir(), 'marquee-identity-'));
  const scene = JSON.parse(readFileSync(SPEC_EXAMPLE, 'utf8'));

  // §6.1's own caption shape, because §13.2's colour glyphs are the newest way
  // the two targets could disagree: a COLRv1 lock is gradient fills and layer
  // composites, which is exactly where `tiny-skia`'s wasm32 and x86-64 SIMD
  // paths would diverge if they were going to. The document's `fallbacks`
  // already names the emoji family.
  scene.frames[0].caption.text += ' 🔒';
  writeFileSync(join(root, 'scene.json'), JSON.stringify(scene, null, 2));

  mkdirSync(join(root, 'shots', LOCALE), { recursive: true });
  const sources = scene.frames.map((frame) => frame.device.source);
  sources.forEach((source, index) => {
    // A gradient rather than a flat fill: a single colour would agree between
    // two decoders by accident, and the point is to move real pixels through
    // the scaler and the compositor.
    const png = encodePng(320, 693, (x, y) => [
      (x * 3 + index * 40) % 256,
      (y * 2) % 256,
      (x + y + index * 90) % 256,
      255,
    ]);
    writeFileSync(join(root, source), png);
  });

  return { root, frames: sources.length };
}

/** What `marquee render` writes, in frame order. */
function nativeFrames(root) {
  run(join(REPO, 'target', 'release', 'marquee'), [
    '-C',
    root,
    'render',
    '--devices',
    DEVICE,
    '--locales',
    LOCALE,
  ]);

  const out = join(root, 'out', LOCALE, DEVICE);
  return readdirSync(out)
    .filter((name) => name.endsWith('.png'))
    .sort((a, b) => Number.parseInt(a, 10) - Number.parseInt(b, 10))
    .map((name) => readFileSync(join(out, name)));
}

async function serving(root) {
  const server = spawn(join(REPO, 'target', 'release', 'marquee'), [
    '-C',
    root,
    'serve',
    '--port',
    String(PORT),
  ]);

  const base = `http://127.0.0.1:${PORT}`;
  for (let attempt = 0; attempt < 50; attempt += 1) {
    try {
      await fetch(`${base}/api/project`);
      return { base, stop: () => server.kill() };
    } catch {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
  }
  server.kill();
  throw new Error('the server did not come up');
}

/** What the WASM driver produces, through the routes the editor uses. */
async function wasmFrames(base, count) {
  // `wasm-bindgen --target nodejs` emits CommonJS, and this package is a
  // module — so the generated directory declares its own module type rather
  // than the harness reaching for a loader workaround.
  const glue = join(EDITOR, 'src', 'lib', 'wasm-node');
  writeFileSync(join(glue, 'package.json'), '{ "type": "commonjs" }\n');

  const { MarqueeSession } = createRequire(import.meta.url)(join(glue, 'marquee_wasm.js'));
  const session = new MarqueeSession();

  const sceneJson = await (await fetch(`${base}/api/scene`)).text();

  // Faces, in the order the server lists them — which is the order the native
  // driver loads them in, and therefore the order this session must hold them
  // in for `FontSet::first` and the §6.3 fallback walk to agree across targets.
  // Uploading them at all is not optional: the bundled set is two faces since
  // Phase 5, and a session running on its own built-in copy would be comparing
  // a different font set against the CLI's and calling the result identity.
  const faces = await (await fetch(`${base}/api/fonts`)).json();
  for (const face of faces) {
    const bytes = new Uint8Array(
      await (await fetch(`${base}/api/fonts/${face.face_id}`)).arrayBuffer(),
    );
    session.put_font(face.face_id, bytes);
  }

  // Flow H: hashes first, then only the bytes this session does not hold.
  const assets = await (await fetch(`${base}/api/assets`)).json();
  for (const asset of assets) {
    const bytes = new Uint8Array(
      await (await fetch(`${base}/api/asset/${asset.path}`)).arrayBuffer(),
    );
    session.put_asset(asset.path, asset.hash, bytes);
  }

  // Flow L: one frame at a time, at 1×, returning PNG bytes rather than pixels.
  const rendered = [];
  for (let frame = 0; frame < count; frame += 1) {
    const response = session.render_export({
      scene_json: sceneJson,
      device: DEVICE,
      locale: LOCALE,
      frame,
      seq: frame,
    });
    const fatal = response.diagnostics.filter((item) => item.severity === 'error');
    if (fatal.length > 0) {
      throw new Error(`frame ${frame}: ${fatal.map((item) => item.message).join('; ')}`);
    }
    rendered.push(Buffer.from(response.png));
  }
  return rendered;
}

function compare(native, wasm) {
  if (native.length !== wasm.length) {
    return `different byte counts — CLI ${native.length}, WASM ${wasm.length}`;
  }
  const at = native.findIndex((byte, index) => byte !== wasm[index]);
  return at === -1
    ? null
    : `first difference at byte ${at}: CLI 0x${native[at].toString(16)}, WASM 0x${wasm[at].toString(16)}`;
}

const project = scaffold();
let server;
let failures = 0;

try {
  const native = nativeFrames(project.root);
  server = await serving(project.root);
  const wasm = await wasmFrames(server.base, project.frames);

  for (let frame = 0; frame < project.frames; frame += 1) {
    const difference = compare(native[frame], wasm[frame]);
    if (difference) {
      failures += 1;
      console.error(`frame ${frame}: DIFFERS — ${difference}`);
    } else {
      console.log(`frame ${frame}: identical (${native[frame].length} bytes)`);
    }
  }
} finally {
  server?.stop();
  rmSync(project.root, { recursive: true, force: true });
}

if (failures > 0) {
  console.error(`\n${failures} frame(s) differ — §2.7 is not holding.`);
  process.exit(1);
}
console.log('\nEvery frame is byte-identical across targets (§2.7, constraint #2).');
