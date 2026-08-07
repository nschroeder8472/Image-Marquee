/**
 * The `/api` client and the `/ws` subscription.
 *
 * Infrastructure: this is the only place in the editor that knows a server
 * exists. It moves bytes and revisions and has no opinion about documents —
 * nothing here parses a scene beyond `JSON.parse`, and nothing derives a value
 * from one.
 *
 * Two things it does own, because they are transport concerns:
 *
 * * **Revisions.** `getScene` reads the `ETag`, `putScene` sends `If-Match`,
 *   and a 409 comes back as a value rather than an exception — a conflict is a
 *   normal outcome of two windows on one project, and the prompt that resolves
 *   it is a feature.
 * * **Staying subscribed.** A socket that dies quietly makes capability 4 fail
 *   invisibly: the file stays the source of truth, but the editor stops hearing
 *   about it. Reconnection is what keeps "external edits hot-reload" true past
 *   the first server restart.
 */

import type { Scene } from '../scene/generated';
import type { Unsubscribe } from '../scene/store';
import {
  BridgeError,
  type AssetEntry,
  type FontFaceEntry,
  type OutputTarget,
  type ProjectInfo,
  type PutSceneResult,
  type SceneChanged,
} from './protocol';

/** How long to wait before the first reconnection attempt, and its ceiling. */
const RECONNECT_MS = 500;
const RECONNECT_CEILING_MS = 10_000;

export interface ProjectBridge {
  getProject(): Promise<ProjectInfo>;
  getScene(): Promise<{ scene: Scene; revision: string }>;
  putScene(scene: Scene, ifMatch: string): Promise<PutSceneResult>;
  listAssets(): Promise<AssetEntry[]>;
  getAssetBytes(path: string): Promise<ArrayBuffer>;
  postAsset(path: string, bytes: ArrayBuffer): Promise<AssetEntry>;
  listFonts(): Promise<FontFaceEntry[]>;
  getFontBytes(faceId: string): Promise<ArrayBuffer>;
  /**
   * `strings/{locale}.json` as text, because that is what the WASM session
   * takes — parsing and re-serializing here would be two chances to change it.
   */
  getStrings(locale: string): Promise<string>;
  postExport(target: OutputTarget, bytes: ArrayBuffer): Promise<void>;
  /**
   * The review page for a finished run, written where `marquee render` writes
   * its own. HTML the WASM session built — this only carries it.
   */
  postContactSheet(html: string): Promise<void>;
  watchScene(listener: (change: SceneChanged) => void): Unsubscribe;
}

export interface BridgeOptions {
  /** Where the API lives. Same origin by default — the app is always served. */
  origin?: string;
  /** Injected so the client is testable without a server. */
  fetch?: typeof globalThis.fetch;
  connect?: (url: string) => WebSocketLike;
  /** Injected so a reconnect test does not wait in real time. */
  delay?: (ms: number) => Promise<void>;
}

/** The part of `WebSocket` this module uses. */
export interface WebSocketLike {
  addEventListener(type: 'message', listener: (event: { data: unknown }) => void): void;
  addEventListener(type: 'close' | 'error', listener: () => void): void;
  close(): void;
}

export function createProjectBridge(options: BridgeOptions = {}): ProjectBridge {
  const origin = options.origin ?? '';
  const call = options.fetch ?? globalThis.fetch.bind(globalThis);
  const connect = options.connect ?? ((url: string) => new WebSocket(url) as WebSocketLike);
  const delay = options.delay ?? ((ms: number) => new Promise((done) => setTimeout(done, ms)));

  const url = (path: string) => `${origin}${path}`;

  async function ok(path: string, init?: RequestInit): Promise<Response> {
    const response = await call(url(path), init);
    if (!response.ok) {
      throw new BridgeError(response.status, path, await reason(response));
    }
    return response;
  }

  return {
    async getProject() {
      return (await ok('/api/project')).json() as Promise<ProjectInfo>;
    },

    async getScene() {
      const response = await ok('/api/scene');
      return { scene: (await response.json()) as Scene, revision: revisionOf(response, '/api/scene') };
    },

    async putScene(scene, ifMatch) {
      const response = await call(url('/api/scene'), {
        method: 'PUT',
        headers: { 'If-Match': `"${ifMatch}"`, 'Content-Type': 'application/json' },
        body: JSON.stringify(scene, null, 2),
      });

      if (response.status === 409) {
        return {
          kind: 'conflict',
          theirs: (await response.json()) as Scene,
          revision: revisionOf(response, '/api/scene'),
        };
      }
      if (!response.ok) {
        throw new BridgeError(response.status, '/api/scene', await reason(response));
      }

      const { revision } = (await response.json()) as { revision: string };
      return { kind: 'saved', revision };
    },

    async listAssets() {
      return (await ok('/api/assets')).json() as Promise<AssetEntry[]>;
    },

    async getAssetBytes(path) {
      return (await ok(`/api/asset/${escapePath(path)}`)).arrayBuffer();
    },

    async postAsset(path, bytes) {
      const query = new URLSearchParams({ path });
      const response = await ok(`/api/asset?${query}`, { method: 'POST', body: bytes });
      return response.json() as Promise<AssetEntry>;
    },

    async listFonts() {
      return (await ok('/api/fonts')).json() as Promise<FontFaceEntry[]>;
    },

    async getFontBytes(faceId) {
      return (await ok(`/api/fonts/${encodeURIComponent(faceId)}`)).arrayBuffer();
    },

    async getStrings(locale) {
      return (await ok(`/api/strings/${encodeURIComponent(locale)}`)).text();
    },

    async postExport(target, bytes) {
      const query = new URLSearchParams({
        locale: target.locale,
        device: target.device,
        index: String(target.index),
        slug: target.slug,
      });
      await ok(`/api/export?${query}`, { method: 'POST', body: bytes });
    },

    async postContactSheet(html) {
      await ok('/api/contact-sheet', { method: 'POST', body: html });
    },

    watchScene(listener) {
      return subscribe(socketUrl(origin), listener, connect, delay);
    },
  };
}

/**
 * Holds a socket open, reopening it after it drops.
 *
 * Backoff doubles to a ceiling rather than retrying tightly: a server that is
 * down stays down for a while, and a reconnect storm helps nobody. It never
 * gives up, because the thing on the other end is a local process the user is
 * expected to restart.
 */
function subscribe(
  url: string,
  listener: (change: SceneChanged) => void,
  connect: (url: string) => WebSocketLike,
  delay: (ms: number) => Promise<void>,
): Unsubscribe {
  let socket: WebSocketLike | undefined;
  let wanted = true;
  let backoff = RECONNECT_MS;

  const open = () => {
    if (!wanted) {
      return;
    }

    socket = connect(url);
    socket.addEventListener('message', (event) => {
      // A frame that will not parse says nothing about the document; dropping
      // it is better than tearing down a working socket over it. `wanted` is
      // re-checked because closing a socket does not unqueue what it already
      // received, and a cancelled subscription must go quiet immediately.
      const change = wanted ? parseChange(event.data) : undefined;
      if (change) {
        backoff = RECONNECT_MS;
        listener(change);
      }
    });

    const reopen = () => {
      if (!wanted) {
        return;
      }
      const waited = backoff;
      backoff = Math.min(backoff * 2, RECONNECT_CEILING_MS);
      void delay(waited).then(open);
    };
    socket.addEventListener('close', reopen);
    socket.addEventListener('error', reopen);
  };

  open();

  return () => {
    wanted = false;
    socket?.close();
  };
}

function parseChange(data: unknown): SceneChanged | undefined {
  if (typeof data !== 'string') {
    return undefined;
  }
  try {
    const change = JSON.parse(data) as SceneChanged;
    return typeof change?.revision === 'string' && typeof change?.body === 'string'
      ? change
      : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Where `/ws` lives, absolutely.
 *
 * A `WebSocket` cannot be opened against a relative path the way `fetch` can,
 * so the same-origin default has to be resolved against the page rather than
 * left as `/ws` — which constructs fine in a test and throws in a browser.
 */
function socketUrl(origin: string): string {
  const base = origin || globalThis.location?.origin || '';
  return `${base.replace(/^http/, 'ws')}/ws`;
}

/**
 * An `ETag` is a quoted string. Comparing it raw against a bare revision is
 * how a revision silently never matches.
 *
 * A response with no `ETag` at all is a failure here rather than an empty
 * string: an empty revision is accepted by `putScene` and surfaces much later
 * as a conflict that never resolves, which is the hardest possible place to
 * work out what went wrong.
 */
function revisionOf(response: Response, url: string): string {
  const tag = response.headers.get('ETag');
  if (!tag) {
    throw new BridgeError(response.status, url, 'the response carried no ETag');
  }
  return tag.replace(/^"|"$/g, '');
}

/**
 * Each segment is encoded separately: the asset route is a wildcard, so the
 * slashes are structure and everything else — spaces, `#`, a `%` in a file
 * name — is content that has to survive the trip.
 */
function escapePath(path: string): string {
  return path.split('/').map(encodeURIComponent).join('/');
}

async function reason(response: Response): Promise<string> {
  const body = await response.text().catch(() => '');
  try {
    return (JSON.parse(body) as { error?: string }).error ?? body;
  } catch {
    return body || response.statusText;
  }
}
