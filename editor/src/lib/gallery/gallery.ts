/**
 * The template gallery: what a project can start from (§12, Phase 7).
 *
 * Every card is a *live render* of the template already wired to this project's
 * own screenshots — not bundled art. So what the picker shows is what applying
 * produces, and a template edited without its picture being redrawn cannot
 * silently disagree with the card beside it.
 *
 * Nothing here commits. `prepare` hands back a document and the caller puts it
 * through the edit model, which is what makes applying a template one entry on
 * the same undo stack as dragging a slider (§2.6).
 */

import type { RenderSession, TemplateInfo } from '../render';

export interface GalleryCard {
  readonly template: TemplateInfo;
  /** A rendered preview of this template on the project's own screenshots. */
  readonly thumbnail: Blob | undefined;
  /** Why there is no thumbnail, when there is none. */
  readonly unavailable: string | undefined;
}

export interface PreparedTemplate {
  readonly sceneJson: string;
  readonly locksKept: readonly string[];
  /** Shown before the swap commits, never after. */
  readonly locksDropped: readonly string[];
}

export interface Gallery {
  list(): Promise<readonly TemplateInfo[]>;
  /** One card per template, each with its own preview. */
  cards(): Promise<readonly GalleryCard[]>;
  /** The document a template produces. The caller commits it. */
  prepare(id: string): Promise<PreparedTemplate>;
  /**
   * Abandons cards still rendering, so a closed picker cannot be handed
   * pictures it will never show.
   *
   * Cancellation, not disposal: the gallery holds no resources — the blobs
   * belong to whoever asked for them — and it stays usable afterwards. A
   * latching `dispose` here meant the picker worked exactly once per session
   * and then showed nothing, silently.
   */
  cancel(): void;
}

export interface GalleryContext {
  /** The screenshots this project has, in filmstrip order. */
  screenshots(): readonly string[];
  /** The document being edited, or `null` before there is one. */
  currentSceneJson(): string | null;
  device(): string;
  locale(): string;
}

export function createGallery(session: RenderSession, context: GalleryContext): Gallery {
  return new SessionGallery(session, context);
}

class SessionGallery implements Gallery {
  /**
   * Bumped by every `cancel`. A card carries the generation it started under
   * and is dropped when that no longer matches, which cancels the cards a
   * closed picker was still waiting on without closing the gallery itself.
   */
  #generation = 0;

  constructor(
    private readonly session: RenderSession,
    private readonly context: GalleryContext,
  ) {}

  list(): Promise<readonly TemplateInfo[]> {
    return this.session.templates();
  }

  async cards(): Promise<readonly GalleryCard[]> {
    const generation = this.#generation;
    const templates = await this.session.templates();

    // Sequentially, not in parallel: each card is a full render in the one
    // preview worker, and firing them all at once would queue every frame of
    // every template ahead of whatever the canvas is painting.
    const cards: GalleryCard[] = [];
    for (const template of templates) {
      if (generation !== this.#generation) {
        break;
      }
      cards.push(await this.#card(template, generation));
    }
    return cards;
  }

  async prepare(id: string): Promise<PreparedTemplate> {
    const applied = await this.session.applyTemplate(
      id,
      [...this.context.screenshots()],
      this.context.currentSceneJson(),
    );

    return {
      sceneJson: applied.sceneJson,
      locksKept: applied.locksKept,
      locksDropped: applied.locksDropped,
    };
  }

  cancel(): void {
    this.#generation += 1;
  }

  async #card(template: TemplateInfo, generation: number): Promise<GalleryCard> {
    try {
      const applied = await this.session.applyTemplate(
        template.id,
        [...this.context.screenshots()],
        // Deliberately not the current document: a card previews the template,
        // and carrying the project's locks into a picture nobody has committed
        // would show a card that is partly the document it is offering to
        // replace.
        null,
      );
      const bytes = await this.session.renderThumbnail(
        applied.sceneJson,
        this.context.device(),
        this.context.locale(),
        // The first frame only. A card per frame would be N full renders per
        // template for a picture the size of a postage stamp.
        0,
      );

      // The picker may have closed while this was rendering, and a blob nobody
      // will show is one nobody will free.
      if (generation !== this.#generation) {
        return { template, thumbnail: undefined, unavailable: 'the picker closed' };
      }
      const png = new Uint8Array(bytes).buffer as ArrayBuffer;
      return { template, thumbnail: new Blob([png], { type: 'image/png' }), unavailable: undefined };
    } catch (error) {
      // A card that cannot be drawn still lists its template: the picker's job
      // is to say what exists, and a template silently missing from the list is
      // worse than one shown without a picture.
      return { template, thumbnail: undefined, unavailable: String(error) };
    }
  }
}
