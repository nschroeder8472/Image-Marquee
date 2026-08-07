import { describe, expect, it, vi } from 'vitest';

import type { RenderSession, TemplateInfo } from '../render';
import { createGallery, type GalleryContext } from './gallery';

const TEMPLATES: TemplateInfo[] = [
  { id: 'aurora', name: 'Aurora', description: 'mesh', license: 'CC0-1.0', frames: 2 },
  { id: 'spotlight', name: 'Spotlight', description: 'glass', license: 'CC0-1.0', frames: 2 },
];

function context(overrides: Partial<GalleryContext> = {}): GalleryContext {
  return {
    screenshots: () => ['shots/01.png', 'shots/02.png'],
    currentSceneJson: () => '{"version":1}',
    device: () => 'iphone-6.9',
    locale: () => 'en-US',
    ...overrides,
  };
}

/**
 * A stand-in session, built without a cast so the compiler reports an interface
 * that grew a method this double does not answer — the same rule `pool.test.ts`
 * follows for the bridge. A cast here would keep compiling while the gallery
 * called something that no longer exists.
 */
function sessionReturning(overrides: Partial<RenderSession> = {}): RenderSession {
  const unused = <T>(name: string) =>
    vi.fn((): T => {
      throw new Error(`${name} is not part of this test`);
    });

  return {
    registerSurfaces: unused('registerSurfaces'),
    releaseSurface: unused('releaseSurface'),
    ensureFonts: unused('ensureFonts'),
    ensureAssets: unused('ensureAssets'),
    ensureStrings: unused('ensureStrings'),
    resizeSurface: unused('resizeSurface'),
    putAsset: unused('putAsset'),
    requestPreview: unused('requestPreview'),
    exportAll: unused('exportAll'),
    expandAt: unused('expandAt'),
    validate: unused('validate'),
    suggestPalette: unused('suggestPalette'),
    onDiagnostics: unused('onDiagnostics'),
    onPreviewMeta: unused('onPreviewMeta'),
    onHostError: unused('onHostError'),
    dispose: unused('dispose'),
    templates: vi.fn(async () => TEMPLATES),
    applyTemplate: vi.fn(async () => ({
      sceneJson: '{"version":1,"frames":[]}',
      locksKept: [],
      locksDropped: [],
    })),
    renderThumbnail: vi.fn(async () => new Uint8Array([0x89, 0x50, 0x4e, 0x47])),
    ...overrides,
  };
}

describe('the template gallery', () => {
  it('lists what the renderer ships rather than a table of its own', async () => {
    const session = sessionReturning();
    const gallery = createGallery(session, context());

    const listed = await gallery.list();

    expect(listed.map((template) => template.id)).toEqual(['aurora', 'spotlight']);
  });

  it('renders a card for every template', async () => {
    const session = sessionReturning();
    const gallery = createGallery(session, context());

    const cards = await gallery.cards();

    expect(cards).toHaveLength(2);
    expect(cards.every((card) => card.thumbnail !== undefined)).toBe(true);
  });

  it('previews each template on the project’s own screenshots', async () => {
    const session = sessionReturning();
    const gallery = createGallery(session, context());

    await gallery.cards();

    // The whole reason cards are rendered rather than bundled: a card shows
    // what applying would produce, on this project's pictures.
    expect(session.applyTemplate).toHaveBeenCalledWith(
      'aurora',
      ['shots/01.png', 'shots/02.png'],
      null,
    );
  });

  it('renders cards one at a time rather than flooding the worker', async () => {
    let inFlight = 0;
    let peak = 0;
    const session = sessionReturning({
      renderThumbnail: vi.fn(async () => {
        inFlight += 1;
        peak = Math.max(peak, inFlight);
        await Promise.resolve();
        inFlight -= 1;
        return new Uint8Array([0x89]);
      }),
    });
    const gallery = createGallery(session, context());

    await gallery.cards();

    // One preview worker paints the canvas too; N templates at once would queue
    // every one of them ahead of the frame the user is looking at.
    expect(peak).toBe(1);
  });

  it('still lists a template whose card could not be drawn', async () => {
    const session = sessionReturning({
      renderThumbnail: vi.fn(async () => {
        throw new Error('no screenshot');
      }),
    });
    const gallery = createGallery(session, context());

    const cards = await gallery.cards();

    expect(cards).toHaveLength(2);
    expect(cards[0]?.thumbnail).toBeUndefined();
    expect(cards[0]?.unavailable).toContain('no screenshot');
  });

  it('passes the current document when preparing, so locks survive the swap', async () => {
    const session = sessionReturning();
    const gallery = createGallery(session, context());

    await gallery.prepare('aurora');

    // §8.5: locked properties survive a template swap — which they can only do
    // if the renderer is told what they currently are.
    expect(session.applyTemplate).toHaveBeenCalledWith(
      'aurora',
      ['shots/01.png', 'shots/02.png'],
      '{"version":1}',
    );
  });

  it('reports the locks a swap could not carry', async () => {
    const session = sessionReturning({
      applyTemplate: vi.fn(async () => ({
        sceneJson: '{}',
        locksKept: ['/frames/0/caption/text'],
        locksDropped: ['/frames/6/caption/text'],
      })),
    });
    const gallery = createGallery(session, context());

    const prepared = await gallery.prepare('aurora');

    expect(prepared.locksDropped).toEqual(['/frames/6/caption/text']);
  });

  it('prepares without committing anything', async () => {
    const session = sessionReturning();
    const gallery = createGallery(session, context());

    const prepared = await gallery.prepare('aurora');

    // The document comes back for the caller to put through the edit model,
    // which is what makes applying a template one undo entry (§2.6).
    expect(prepared.sceneJson).toBe('{"version":1,"frames":[]}');
  });

  it('hands back no card for a picker that closed while it was rendering', async () => {
    const session = sessionReturning({
      renderThumbnail: vi.fn(async () => {
        gallery.cancel();
        return new Uint8Array([0x89]);
      }),
    });
    const gallery = createGallery(session, context());

    const cards = await gallery.cards();

    // A blob produced for a picker that has closed is one nobody will show and
    // nobody will free.
    expect(cards[0]?.thumbnail).toBeUndefined();
  });

  /**
   * Regression. `dispose` used to latch, and the gallery is created once per
   * editor — so closing the picker turned every later card into "no preview"
   * for the rest of the session, silently and with nothing on screen saying
   * why. Cancelling has to be per-open, not permanent.
   */
  it('renders a fresh set of cards after the picker is closed and reopened', async () => {
    const session = sessionReturning();
    const gallery = createGallery(session, context());

    await gallery.cards();
    gallery.cancel();
    const reopened = await gallery.cards();

    expect(reopened).toHaveLength(2);
    expect(reopened.every((card) => card.thumbnail !== undefined)).toBe(true);
  });

  it('stops rendering the cards a closed picker was still waiting on', async () => {
    let rendered = 0;
    const session = sessionReturning({
      renderThumbnail: vi.fn(async () => {
        rendered += 1;
        gallery.cancel();
        return new Uint8Array([0x89]);
      }),
    });
    const gallery = createGallery(session, context());

    await gallery.cards();

    // Two templates, cancelled during the first: the second must not be
    // rendered at all, rather than rendered and then thrown away.
    expect(rendered).toBe(1);
  });
});
