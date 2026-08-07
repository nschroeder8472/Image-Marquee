<script lang="ts">
  /**
   * The template picker (§12, Phase 7).
   *
   * Every card is a live render of that template on this project's own
   * screenshots, so what is on screen is what applying produces. Cards arrive
   * one at a time — each is a real render in the preview worker — and the panel
   * shows them as they land rather than waiting for the last.
   */
  import type { Editor } from '../app/editor.svelte';
  import type { GalleryCard } from '../gallery';

  const { editor, onclose }: { editor: Editor; onclose: () => void } = $props();

  let cards = $state<readonly GalleryCard[]>([]);
  let loading = $state(true);
  let failure = $state<string | undefined>(undefined);
  let applying = $state<string | undefined>(undefined);
  /** What the last swap could not carry. Shown until the next one. */
  let dropped = $state<readonly string[]>([]);

  /**
   * Object URLs made for the cards on screen, revoked when they are replaced.
   *
   * The gallery hands back blobs and holds no URLs itself, so the component
   * that makes one is the component that frees it — otherwise every reopen
   * leaks a render.
   */
  let urls = $state<string[]>([]);

  $effect(() => {
    let live = true;
    editor
      .galleryCards()
      .then((loaded) => {
        if (!live) {
          return;
        }
        release();
        cards = loaded;
        urls = loaded.map((card) => (card.thumbnail ? URL.createObjectURL(card.thumbnail) : ''));
        loading = false;
      })
      .catch((error: unknown) => {
        if (live) {
          failure = error instanceof Error ? error.message : String(error);
          loading = false;
        }
      });

    return () => {
      live = false;
      release();
      // Abandons cards still rendering. The gallery stays usable, so reopening
      // the picker renders a fresh set rather than a panel of blanks.
      editor.gallery.cancel();
    };
  });

  function release(): void {
    for (const url of urls) {
      if (url) {
        URL.revokeObjectURL(url);
      }
    }
    urls = [];
  }

  async function apply(id: string): Promise<void> {
    applying = id;
    try {
      const prepared = await editor.applyTemplate(id);
      dropped = prepared.locksDropped;
      // Closed only on success: a failed swap leaves the picker open with the
      // reason on screen, rather than dropping the user back onto an unchanged
      // document with nothing said.
      if (dropped.length === 0) {
        onclose();
      }
    } catch (error: unknown) {
      failure = error instanceof Error ? error.message : String(error);
    } finally {
      applying = undefined;
    }
  }
</script>

<section class="gallery" aria-label="Templates">
  <header>
    <strong>Start from a template</strong>
    <button type="button" onclick={onclose}>Close</button>
  </header>

  {#if failure}
    <p class="failure" role="alert">{failure}</p>
  {/if}

  {#if dropped.length > 0}
    <p class="dropped" role="status">
      Applied. {dropped.length} locked
      {dropped.length === 1 ? 'property' : 'properties'} had nowhere to go in the new document:
      {dropped.join(', ')}.
      <button type="button" onclick={onclose}>Dismiss</button>
    </p>
  {/if}

  {#if loading}
    <p class="waiting">Rendering previews…</p>
  {:else}
    <ul>
      {#each cards as card, index (card.template.id)}
        <li>
          <button
            type="button"
            disabled={applying !== undefined}
            onclick={() => void apply(card.template.id)}
          >
            {#if urls[index]}
              <img src={urls[index]} alt="" />
            {:else}
              <span class="missing" title={card.unavailable}>no preview</span>
            {/if}
            <strong>{card.template.name}</strong>
            <span class="description">{card.template.description}</span>
            <span class="meta">{card.template.frames} frames · {card.template.license}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .gallery {
    border-bottom: 1px solid #1d2536;
    padding: 0.8rem 1rem;
    font: 14px/1.4 system-ui;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 0.6rem;
  }
  ul {
    display: flex;
    gap: 1rem;
    list-style: none;
    margin: 0;
    padding: 0;
    overflow-x: auto;
  }
  li button {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    width: 150px;
    padding: 0.5rem;
    text-align: left;
    background: #151b28;
    color: inherit;
    border: 1px solid #2b3448;
    border-radius: 0.4rem;
    cursor: pointer;
  }
  li button[disabled] {
    opacity: 0.5;
    cursor: default;
  }
  img,
  .missing {
    display: block;
    width: 100%;
    aspect-ratio: 1320 / 2868;
    object-fit: contain;
    border-radius: 0.25rem;
    background: #0b1020;
  }
  .missing {
    display: grid;
    place-items: center;
    color: #9aa6c4;
    font-size: 12px;
  }
  .description,
  .meta {
    color: #9aa6c4;
    font-size: 12px;
  }
  .failure {
    color: #ff9a9a;
  }
  .dropped {
    color: #d19a00;
  }
  header button,
  .dropped button {
    background: #151b28;
    color: inherit;
    border: 1px solid #2b3448;
    border-radius: 0.35rem;
    padding: 0.25rem 0.6rem;
    cursor: pointer;
  }
</style>
