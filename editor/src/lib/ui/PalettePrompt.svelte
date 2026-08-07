<script lang="ts">
  /**
   * "Theme from screenshot": four proposed swatches, accepted or dismissed.
   *
   * Proposed rather than applied, because the colours come from an image and
   * the document is the author's. Accepting writes all four as one command, so
   * one undo puts the old palette back.
   */
  import type { Editor } from '../app/editor.svelte';
  import type { PaletteSuggestion } from '../render';

  const { editor, onclose }: { editor: Editor; onclose: () => void } = $props();

  let suggestion = $state<PaletteSuggestion | undefined>(undefined);
  let failure = $state<string | undefined>(undefined);
  let skipped = $state<readonly string[]>([]);

  const SLOTS = ['bg', 'text', 'accent', 'muted'] as const;

  $effect(() => {
    let live = true;
    const pending = editor.suggestPalette();

    if (!pending) {
      // No frame names a screenshot yet, so there is nothing to read a palette
      // from. Said rather than guessed at: a palette invented here would theme
      // the set to an image that is not in it.
      failure = 'no frame has a screenshot to read a palette from yet';
      return;
    }

    pending
      .then((proposed) => {
        if (live) {
          suggestion = proposed;
        }
      })
      .catch((error: unknown) => {
        if (live) {
          failure = error instanceof Error ? error.message : String(error);
        }
      });

    return () => {
      live = false;
    };
  });

  function accept(): void {
    if (!suggestion) {
      return;
    }
    const result = editor.palette.commit(suggestion);
    skipped = result.skippedLocked;
    if (skipped.length === 0) {
      onclose();
    }
  }
</script>

<section class="palette" aria-label="Theme from screenshot">
  <header>
    <strong>Theme from screenshot</strong>
    <button type="button" onclick={onclose}>Close</button>
  </header>

  {#if failure}
    <p class="failure" role="alert">{failure}</p>
  {:else if suggestion}
    <ul>
      {#each SLOTS as slot (slot)}
        <li>
          <span class="swatch" style="background: {suggestion[slot].color}"></span>
          <span class="name">{slot}</span>
          <span class="hex">{suggestion[slot].color}</span>
          <span class="from">{suggestion[slot].source}</span>
        </li>
      {/each}
    </ul>

    {#if skipped.length > 0}
      <p class="skipped" role="status">
        Applied. {skipped.length} locked
        {skipped.length === 1 ? 'entry was' : 'entries were'} left alone: {skipped.join(', ')}.
        <button type="button" onclick={onclose}>Dismiss</button>
      </p>
    {:else}
      <button type="button" class="accept" onclick={accept}>Apply palette</button>
    {/if}
  {:else}
    <p class="waiting">Reading the screenshot…</p>
  {/if}
</section>

<style>
  .palette {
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
    margin: 0 0 0.6rem;
    padding: 0;
  }
  li {
    display: grid;
    grid-template-columns: auto auto;
    gap: 0 0.5rem;
    align-items: center;
  }
  .swatch {
    grid-row: span 3;
    width: 2.4rem;
    height: 2.4rem;
    border-radius: 0.3rem;
    border: 1px solid #2b3448;
  }
  .hex,
  .from {
    color: #9aa6c4;
    font-size: 12px;
  }
  .failure {
    color: #ff9a9a;
  }
  .skipped {
    color: #d19a00;
  }
  button {
    background: #151b28;
    color: inherit;
    border: 1px solid #2b3448;
    border-radius: 0.35rem;
    padding: 0.3rem 0.6rem;
    cursor: pointer;
  }
</style>
