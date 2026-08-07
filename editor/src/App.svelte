<script lang="ts">
  /** The shell. Boots once, then gets out of the way. */
  import { boot } from './lib/app/boot';
  import type { Editor } from './lib/app/editor.svelte';
  import Drawer from './lib/drawer/Drawer.svelte';
  import Inspector from './lib/inspector/Inspector.svelte';
  import ConflictPrompt from './lib/ui/ConflictPrompt.svelte';
  import Diagnostics from './lib/ui/Diagnostics.svelte';
  import Filmstrip from './lib/ui/Filmstrip.svelte';
  import Gallery from './lib/ui/Gallery.svelte';
  import PalettePrompt from './lib/ui/PalettePrompt.svelte';
  import Keymap from './lib/ui/Keymap.svelte';
  import Toolbar from './lib/ui/Toolbar.svelte';

  let editor = $state<Editor | undefined>(undefined);
  let failure = $state<string | undefined>(undefined);
  /**
   * One panel at a time. Both render in the preview worker, and two open at
   * once would queue a gallery's renders behind a palette's decode for no
   * benefit — there is one thing a person is doing.
   */
  let panel = $state<'gallery' | 'palette' | undefined>(undefined);

  $effect(() => {
    let started: Editor | undefined;
    boot()
      .then((ready) => {
        started = ready;
        editor = ready;
      })
      .catch((error: unknown) => {
        failure = error instanceof Error ? error.message : String(error);
      });

    return () => started?.dispose();
  });
</script>

{#if failure}
  <p class="failure">The project could not be opened: {failure}</p>
{:else if editor}
  <Keymap {editor} />
  <Toolbar
    {editor}
    onopenGallery={() => (panel = panel === 'gallery' ? undefined : 'gallery')}
    onopenPalette={() => (panel = panel === 'palette' ? undefined : 'palette')}
  />
  {#if panel === 'gallery'}
    <Gallery {editor} onclose={() => (panel = undefined)} />
  {:else if panel === 'palette'}
    <PalettePrompt {editor} onclose={() => (panel = undefined)} />
  {/if}
  {#if editor.historyLost}
    <p class="notice" role="status">
      The undo history was cleared because the document was replaced
      {editor.historyLost === 'external-adopt' ? 'by an edit outside this editor' : 'by the copy on disk'}.
      <button onclick={() => editor?.dismissHistoryLost()}>dismiss</button>
    </p>
  {/if}
  <div class="workspace">
    <div class="middle">
      <Filmstrip {editor} />
      <Diagnostics {editor} />
    </div>
    <Inspector {editor} />
  </div>
  <Drawer {editor} />
  <ConflictPrompt {editor} />
{:else}
  <p class="waiting">Opening the project…</p>
{/if}

<style>
  /**
   * A full-height column, so the rail scrolls inside itself and the drawer
   * stays where it was put. Without the bound the workspace grows to whatever
   * the rail's ~360 controls need, and opening the drawer scrolls it off the
   * bottom of a very long page — a toggle with no visible effect.
   */
  :global(html),
  :global(body) {
    height: 100%;
  }
  :global(body) {
    margin: 0;
    background: #0b1020;
    color: #e6ecf7;
  }
  /**
   * The mount target is between `body` and this layout, so the column has to
   * start there — a height on `body` alone stops at a `div` that grows to fit
   * its content, which is the whole rail.
   */
  :global(#app) {
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .workspace {
    display: flex;
    align-items: stretch;
    flex: 1 1 auto;
    min-height: 0;
  }
  .middle {
    flex: 1 1 auto;
    min-width: 0;
    overflow: auto;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.8rem;
    background: #2a2340;
    color: #e6d7ff;
    font: 12px/1.5 system-ui;
    display: flex;
    gap: 0.5rem;
    align-items: center;
  }
  .notice button {
    background: none;
    border: 1px solid #5b4d8a;
    border-radius: 3px;
    color: inherit;
    cursor: pointer;
    font: inherit;
    padding: 0 0.4rem;
  }
  .failure,
  .waiting {
    font: 14px/1.6 system-ui;
    padding: 2rem;
  }
  .failure {
    color: #ff9aa8;
  }
</style>
