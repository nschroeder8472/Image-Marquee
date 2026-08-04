/// <reference lib="webworker" />

/**
 * The preview worker: one WASM instance, and the canvases it paints into.
 *
 * §3.3 puts the preview path in its own dedicated worker so that a slider drag
 * never touches the main thread. The canvases were transferred here once at
 * startup, so a finished frame goes straight onto its surface — no transfer per
 * frame, and no main-thread paint work at all.
 *
 * This file is a switchboard. It holds no rules: every decision about what to
 * render, what a diagnostic means, and what a missing surface implies belongs
 * to the WASM session it wraps.
 *
 * Since Phase 5 the export pool spawns its own instances of this same module —
 * §3.3 keeps the *preview* worker dedicated, not the file. A pool worker is
 * never sent an `init`, because `renderExport` answers with PNG bytes and needs
 * no canvas at all.
 */

import init, { MarqueeSession } from '../lib/wasm/marquee_wasm';
import type {
  ExpandResponse,
  ExportResponse,
  FromWorker,
  HostErrorShape,
  PreviewResponse,
  ToWorker,
  ValidateResponse,
} from '../lib/render/protocol';

const worker = self as unknown as DedicatedWorkerGlobalScope;

let session: MarqueeSession | undefined;

/** Queued until the module is instantiated, so a fast host cannot outrun it. */
const ready = init().then(() => {
  session = new MarqueeSession();
  post({ t: 'ready' });
});

worker.addEventListener('message', (event: MessageEvent<ToWorker>) => {
  void ready.then(() => handle(event.data));
});

function handle(message: ToWorker): void {
  if (!session) {
    return;
  }

  try {
    apply(session, message);
  } catch (error) {
    post({ t: 'hostError', seq: seqOf(message), ...described(error) });
  }
}

function apply(session: MarqueeSession, message: ToWorker): void {
  switch (message.t) {
    case 'init':
      for (const { surfaceId, canvas } of message.surfaces) {
        session.register_surface(surfaceId, canvas);
      }
      return;

    case 'putFont':
      session.put_font(message.faceId, new Uint8Array(message.bytes));
      return;

    case 'putAsset':
      session.put_asset(message.path, message.hash, new Uint8Array(message.bytes));
      return;

    case 'mapAsset':
      session.map_asset(message.path, message.hash);
      return;

    case 'putStrings':
      session.put_strings(message.locale, message.table);
      return;

    case 'setAssetBudget':
      session.set_asset_budget(message.bytes);
      return;

    case 'resizeSurface':
      session.resize_surface(message.surfaceId, message.w, message.h);
      return;

    case 'releaseSurface':
      session.release_surface(message.surfaceId);
      return;

    case 'renderPreview': {
      const response = session.render_preview(message.req) as PreviewResponse;
      post({ t: 'diagnostics', seq: response.seq, items: response.diagnostics });
      post({
        t: 'previewPainted',
        seq: response.seq,
        painted: response.painted,
        bounds: response.bounds,
        computed: response.computed,
      });
      return;
    }

    case 'renderExport': {
      const response = session.render_export(message.req) as ExportResponse;
      post({ t: 'diagnostics', seq: response.seq, items: response.diagnostics });
      // Transferred rather than copied: the bytes are a whole PNG and the
      // worker has no further use for them.
      const png = toBuffer(response.png);
      post(
        { t: 'exportPng', seq: response.seq, frame: response.frame, slug: response.slug, png },
        [png],
      );
      return;
    }

    case 'expandAt': {
      const response = session.expand_at(message.scene_json, message.path) as ExpandResponse;
      post({
        t: 'expanded',
        seq: message.seq,
        value: response.value,
        provenance: response.provenance,
      });
      return;
    }

    case 'validate': {
      const response = session.validate(message.scene_json) as ValidateResponse;
      // Answered, never announced. These describe the drawer's buffer, and the
      // `diagnostics` listeners are showing what the canvas is painting.
      post({ t: 'validated', seq: message.seq, diagnostics: response.diagnostics });
      return;
    }
  }
}

function post(message: FromWorker, transfer: Transferable[] = []): void {
  worker.postMessage(message, transfer);
}

/**
 * A `HostError` crosses as the structure the protocol describes. Anything else
 * thrown here is a defect in this file, and says so rather than arriving as
 * `undefined`.
 */
function described(error: unknown): HostErrorShape {
  const shape = error as Partial<HostErrorShape> | undefined;
  return typeof shape?.kind === 'string' && typeof shape?.message === 'string'
    ? { kind: shape.kind, message: shape.message }
    : { kind: 'worker-defect', message: String(error) };
}

/**
 * Which request an error belongs to, where the message names one.
 *
 * Every message that carries a sequence number is listed. `expand_at` reports
 * an unexpandable path as a `HostError` by design, so an omission here would
 * not be an unlabelled error — it would be a promise on the main thread that
 * never settles, and a drag that never starts.
 */
function seqOf(message: ToWorker): number {
  switch (message.t) {
    case 'renderPreview':
    case 'renderExport':
      return message.req.seq;
    case 'expandAt':
    case 'validate':
      return message.seq;
    default:
      return 0;
  }
}

function toBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.buffer.slice(
    bytes.byteOffset,
    bytes.byteOffset + bytes.byteLength,
  ) as ArrayBuffer;
}
