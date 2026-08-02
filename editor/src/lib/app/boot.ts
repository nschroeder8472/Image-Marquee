/**
 * Flow H: from an empty page to a first paint.
 *
 * The order matters and is the design's, not an accident:
 *
 * 1. `/api/project` — what devices exist and which faces this project has.
 * 2. `/api/scene` — the document and the revision that identifies it.
 * 3. The worker comes up and takes the fonts and the string tables.
 * 4. `/api/assets` — **hashes, not bytes**, so only what the worker lacks is
 *    fetched. On a reload that is usually nothing.
 *
 * Surfaces are deliberately absent from this list. They arrive as the filmstrip
 * mounts its canvases, because a canvas cannot be transferred before it exists.
 */

import { createProjectBridge, type ProjectBridge } from '../bridge';
import { createRenderSession, type RenderSession, type WorkerLike } from '../render';
import { createSceneStore } from '../scene';
import { Editor } from './editor.svelte';

export interface BootOptions {
  bridge?: ProjectBridge;
  worker?: WorkerLike;
}

export async function boot(options: BootOptions = {}): Promise<Editor> {
  const bridge = options.bridge ?? createProjectBridge();
  const worker = options.worker ?? previewWorker();
  const session = createRenderSession(worker, bridge);

  const project = await bridge.getProject();
  const { scene, revision } = await bridge.getScene();
  const store = createSceneStore(scene, revision);

  // Fonts before assets: a document renders text without its screenshots, and
  // the first paint is worth more than the last few megabytes.
  await session.ensureFonts(project.font_index);
  await session.ensureStrings(scene.output?.locales ?? []);

  await session.ensureAssets(await bridge.listAssets());

  return new Editor({ project, store, bridge, session });
}

/**
 * The dedicated preview worker (§3.3), as a module worker so the WASM glue's
 * own imports resolve.
 */
function previewWorker(): WorkerLike {
  return new Worker(new URL('../../worker/preview.ts', import.meta.url), {
    type: 'module',
  }) as unknown as WorkerLike;
}

export type { RenderSession };
