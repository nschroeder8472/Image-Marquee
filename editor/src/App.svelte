<script lang="ts">
  /** The shell. Boots once, then gets out of the way. */
  import { boot } from './lib/app/boot';
  import type { Editor } from './lib/app/editor.svelte';
  import ConflictPrompt from './lib/ui/ConflictPrompt.svelte';
  import Diagnostics from './lib/ui/Diagnostics.svelte';
  import Filmstrip from './lib/ui/Filmstrip.svelte';
  import Toolbar from './lib/ui/Toolbar.svelte';

  let editor = $state<Editor | undefined>(undefined);
  let failure = $state<string | undefined>(undefined);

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
  <Toolbar {editor} />
  <Filmstrip {editor} />
  <Diagnostics {editor} />
  <ConflictPrompt {editor} />
{:else}
  <p class="waiting">Opening the project…</p>
{/if}

<style>
  :global(body) {
    margin: 0;
    background: #0b1020;
    color: #e6ecf7;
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
