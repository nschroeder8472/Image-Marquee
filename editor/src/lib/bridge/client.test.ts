import { describe, expect, it, vi } from 'vitest';

import type { Scene } from '../scene/generated';
import { createProjectBridge, type WebSocketLike } from './client';
import { BridgeError, type SceneChanged } from './protocol';

const REVISION = 'a'.repeat(64);
const OTHER = 'b'.repeat(64);

function aScene(caption = 'one'): Scene {
  return {
    version: 1,
    output: { devices: ['iphone-6.9'] },
    frames: [{ caption: { text: caption } }],
  };
}

/** Answers whatever the test set up, and records what it was asked. */
function server(answer: (url: string, init?: RequestInit) => Response) {
  const calls: { url: string; init?: RequestInit }[] = [];
  const fetch = vi.fn(async (url: string | URL | Request, init?: RequestInit) => {
    calls.push({ url: String(url), init });
    return answer(String(url), init);
  });
  return { calls, fetch: fetch as unknown as typeof globalThis.fetch };
}

function json(body: unknown, init: ResponseInit = {}): Response {
  return new Response(JSON.stringify(body), {
    ...init,
    headers: { 'Content-Type': 'application/json', ...init.headers },
  });
}

describe('reading the project', () => {
  it('reports the document and the revision that identifies it', async () => {
    const { fetch } = server(() =>
      json(aScene(), { headers: { ETag: `"${REVISION}"` } }),
    );
    const bridge = createProjectBridge({ fetch });

    const { scene, revision } = await bridge.getScene();

    expect(scene.frames).toHaveLength(1);
    expect(revision).toBe(REVISION);
  });

  it('unquotes the revision, because a quoted one never matches', async () => {
    const { fetch } = server(() => json(aScene(), { headers: { ETag: `"${REVISION}"` } }));
    const bridge = createProjectBridge({ fetch });

    const { revision } = await bridge.getScene();

    expect(revision).not.toContain('"');
  });

  /**
   * An empty revision is accepted by `putScene` and comes back much later as a
   * conflict that never resolves — the hardest possible place to work out what
   * went wrong.
   */
  it('refuses a scene response that carries no revision', async () => {
    const { fetch } = server(() => json(aScene()));
    const bridge = createProjectBridge({ fetch });

    await expect(bridge.getScene()).rejects.toThrow('no ETag');
  });

  it('reports what the server said when it refuses', async () => {
    const { fetch } = server(() => json({ error: 'no such file' }, { status: 404 }));
    const bridge = createProjectBridge({ fetch });

    await expect(bridge.getScene()).rejects.toBeInstanceOf(BridgeError);
    await expect(bridge.getScene()).rejects.toThrow('no such file');
  });

  it('asks for a string table as text, which is what the session takes', async () => {
    const { fetch, calls } = server(() => new Response('{"caption.1":"Jedes Wort"}'));
    const bridge = createProjectBridge({ fetch });

    const table = await bridge.getStrings('de-DE');

    expect(table).toBe('{"caption.1":"Jedes Wort"}');
    expect(calls[0]?.url).toBe('/api/strings/de-DE');
  });
});

describe('saving the document', () => {
  it('sends the revision it expects, quoted the way an ETag is', async () => {
    const { fetch, calls } = server(() => json({ revision: OTHER }));
    const bridge = createProjectBridge({ fetch });

    await bridge.putScene(aScene(), REVISION);

    expect(calls[0]?.init?.method).toBe('PUT');
    expect((calls[0]?.init?.headers as Record<string, string>)['If-Match']).toBe(`"${REVISION}"`);
  });

  it('reports the new revision when the save lands', async () => {
    const { fetch } = server(() => json({ revision: OTHER }));
    const bridge = createProjectBridge({ fetch });

    const result = await bridge.putScene(aScene(), REVISION);

    expect(result).toEqual({ kind: 'saved', revision: OTHER });
  });

  /**
   * A 409 is an expected outcome of two windows on one project. Through the
   * failure channel it would reach a `catch` that swallows it, and the conflict
   * prompt — a feature — would silently never appear.
   */
  it('returns a conflict as a value, not as a thrown error', async () => {
    const { fetch } = server(() =>
      json(aScene('theirs'), { status: 409, headers: { ETag: `"${OTHER}"` } }),
    );
    const bridge = createProjectBridge({ fetch });

    const result = await bridge.putScene(aScene('mine'), REVISION);

    expect(result.kind).toBe('conflict');
    if (result.kind === 'conflict') {
      expect(result.theirs.frames[0]?.caption?.text).toBe('theirs');
      expect(result.revision).toBe(OTHER);
    }
  });

  it('still throws for a refusal that is not a conflict', async () => {
    const { fetch } = server(() => json({ error: 'If-Match is required' }, { status: 428 }));
    const bridge = createProjectBridge({ fetch });

    await expect(bridge.putScene(aScene(), REVISION)).rejects.toThrow('If-Match is required');
  });
});

describe('assets and fonts', () => {
  it('uploads a dropped screenshot and reports the hash the server computed', async () => {
    const { fetch, calls } = server(() =>
      json({ path: 'shots/en-US/01.png', size: 12, hash: REVISION }, { status: 201 }),
    );
    const bridge = createProjectBridge({ fetch });

    const entry = await bridge.postAsset('shots/en-US/01.png', new ArrayBuffer(12));

    expect(entry.hash).toBe(REVISION);
    expect(calls[0]?.url).toBe('/api/asset?path=shots%2Fen-US%2F01.png');
  });

  /**
   * The asset route is a wildcard: the slashes are structure and everything
   * else is a file name that has to survive the trip intact.
   */
  it('encodes each path segment without encoding the separators', async () => {
    const { fetch, calls } = server(() => new Response(new ArrayBuffer(4)));
    const bridge = createProjectBridge({ fetch });

    await bridge.getAssetBytes('shots/en-US/hero shot #2.png');

    expect(calls[0]?.url).toBe('/api/asset/shots/en-US/hero%20shot%20%232.png');
  });

  it('encodes a face id, which is a file name and may hold spaces', async () => {
    const { fetch, calls } = server(() => new Response(new ArrayBuffer(4)));
    const bridge = createProjectBridge({ fetch });

    await bridge.getFontBytes('Noto Sans JP.ttf');

    expect(calls[0]?.url).toBe('/api/fonts/Noto%20Sans%20JP.ttf');
  });

  it('names an exported frame in the query, and sends the bytes as the body', async () => {
    const { fetch, calls } = server(() => new Response(null, { status: 204 }));
    const bridge = createProjectBridge({ fetch });

    await bridge.postExport(
      { locale: 'en-US', device: 'iphone-6.9', index: 0, slug: 'Every word' },
      new ArrayBuffer(8),
    );

    expect(calls[0]?.url).toContain('locale=en-US');
    expect(calls[0]?.url).toContain('slug=Every+word');
    expect(calls[0]?.init?.method).toBe('POST');
  });
});

/** A socket the test drives by hand. */
class FakeSocket implements WebSocketLike {
  static opened: FakeSocket[] = [];
  readonly listeners = new Map<string, (event: { data: unknown }) => void>();
  closed = false;

  constructor(readonly url: string) {
    FakeSocket.opened.push(this);
  }

  addEventListener(type: string, listener: (event: { data: unknown }) => void): void {
    this.listeners.set(type, listener);
  }

  close(): void {
    this.closed = true;
  }

  deliver(change: SceneChanged): void {
    this.listeners.get('message')?.({ data: JSON.stringify(change) });
  }

  drop(): void {
    this.listeners.get('close')?.({ data: undefined });
  }
}

describe('watching for external edits', () => {
  const noServer = () => new Response(null, { status: 404 });

  function watching() {
    FakeSocket.opened = [];
    const seen: SceneChanged[] = [];
    const bridge = createProjectBridge({
      origin: 'http://127.0.0.1:8787',
      fetch: server(noServer).fetch,
      connect: (url) => new FakeSocket(url),
      delay: async () => {},
    });
    const stop = bridge.watchScene((change) => seen.push(change));
    return { seen, stop };
  }

  /**
   * A `WebSocket` cannot be opened against a relative path the way `fetch`
   * can. `/ws` constructs fine in a test and throws in a browser, so the URL
   * the socket is actually given is worth asserting.
   */
  it('opens an absolute ws:// url', () => {
    watching();

    expect(FakeSocket.opened[0]?.url).toBe('ws://127.0.0.1:8787/ws');
  });

  it('reports a change the server broadcast', () => {
    const { seen } = watching();

    FakeSocket.opened[0]?.deliver({ revision: REVISION, body: '{"version":1}' });

    expect(seen).toEqual([{ revision: REVISION, body: '{"version":1}' }]);
  });

  it('ignores a frame that will not parse rather than tearing down the socket', () => {
    const { seen } = watching();
    const socket = FakeSocket.opened[0];

    socket?.listeners.get('message')?.({ data: 'not json' });
    socket?.deliver({ revision: REVISION, body: '{}' });

    expect(seen).toHaveLength(1);
  });

  /**
   * A socket that dies quietly makes capability 4 fail invisibly: the file is
   * still the source of truth and the editor simply stops hearing about it.
   */
  it('reopens after the connection drops', async () => {
    watching();

    FakeSocket.opened[0]?.drop();
    await vi.waitFor(() => expect(FakeSocket.opened.length).toBe(2));

    FakeSocket.opened[1]?.deliver({ revision: OTHER, body: '{}' });
    expect(FakeSocket.opened[1]?.url).toBe('ws://127.0.0.1:8787/ws');
  });

  it('stops reopening once the subscription is cancelled', async () => {
    const { stop } = watching();

    stop();
    FakeSocket.opened[0]?.drop();
    await vi.waitFor(() => expect(FakeSocket.opened[0]?.closed).toBe(true));

    expect(FakeSocket.opened).toHaveLength(1);
  });

  it('delivers nothing to a listener that unsubscribed', () => {
    const { seen, stop } = watching();

    stop();
    FakeSocket.opened[0]?.deliver({ revision: REVISION, body: '{}' });

    expect(seen).toHaveLength(0);
  });
});
