<script lang="ts">
  /**
   * The document changed on disk while this editor had unsaved work.
   *
   * Both answers are explicit. Phase 2 has no undo, so silently discarding
   * either side is unrecoverable — which is exactly why this is a prompt and
   * not a policy.
   */
  import type { Editor } from '../app/editor.svelte';

  const { editor }: { editor: Editor } = $props();
</script>

{#if editor.conflict}
  <div class="scrim" role="dialog" aria-modal="true" aria-label="Conflicting edits">
    <div class="prompt">
      <h2>This file changed somewhere else.</h2>
      <p>
        <code>scene.json</code> was edited outside the editor while there were unsaved changes
        here. Keeping one means losing the other.
      </p>
      <div class="counts">
        <span>Theirs: {editor.conflict.theirs.frames.length} frames</span>
        <span>Yours: {editor.scene.frames.length} frames</span>
      </div>
      <div class="answers">
        <button type="button" onclick={() => editor.keepTheirs()}>Use the file on disk</button>
        <button type="button" onclick={() => void editor.keepMine()}>
          Keep mine and overwrite
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: #05070c99;
    display: grid;
    place-items: center;
  }
  .prompt {
    background: #111725;
    border: 1px solid #2b3448;
    border-radius: 0.6rem;
    padding: 1.25rem 1.5rem;
    max-width: 32rem;
    font: 14px/1.6 system-ui;
  }
  h2 {
    margin: 0 0 0.5rem;
    font-size: 1.05rem;
  }
  .counts {
    display: flex;
    gap: 1.5rem;
    color: #9aa6c4;
    margin: 0.75rem 0;
  }
  .answers {
    display: flex;
    gap: 0.6rem;
  }
  button {
    background: #1a2233;
    color: inherit;
    border: 1px solid #2b3448;
    border-radius: 0.35rem;
    padding: 0.4rem 0.8rem;
    cursor: pointer;
  }
</style>
