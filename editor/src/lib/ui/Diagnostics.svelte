<script lang="ts">
  /**
   * Everything the renderer said, and everything the worker refused.
   *
   * Three lists rather than one: a diagnostic is about the document and its
   * author can act on it; a host error is the editor calling the worker wrong
   * and its author cannot; and the last export's complaints are about files
   * that were actually written, which outlive the repaint that follows them.
   * Merging any of them would bury the others.
   */
  import type { Editor } from '../app/editor.svelte';
  import { frameOf } from '../app/editor.svelte';

  const { editor }: { editor: Editor } = $props();
</script>

<aside>
  {#if editor.hostErrors.length > 0}
    <ul class="host">
      {#each editor.hostErrors as error, index (index)}
        <li><code>{error.kind}</code> {error.message}</li>
      {/each}
    </ul>
  {/if}

  {#if editor.lastExport}
    <p class="export">
      Exported {editor.lastExport.written}
      {editor.lastExport.written === 1 ? 'image' : 'images'}.
    </p>
    {#if editor.lastExport.diagnostics.length > 0}
      <ul>
        {#each editor.lastExport.diagnostics as item, index (index)}
          <li class:error={item.severity === 'error'}>
            <span class="where">export</span>
            <span class="what">{item.message}</span>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}

  {#if editor.diagnostics.length === 0}
    <p class="clean">No diagnostics.</p>
  {:else}
    <ul>
      {#each editor.diagnostics as item, index (index)}
        <li class:error={item.severity === 'error'}>
          {#if frameOf(item) !== undefined}
            <span class="where">frame {frameOf(item)! + 1}</span>
          {/if}
          <span class="what">{item.message}</span>
          {#if item.fix_hint}
            <span class="hint">{item.fix_hint}</span>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</aside>

<style>
  aside {
    border-top: 1px solid #1d2536;
    padding: 0.6rem 1rem;
    font: 13px/1.6 system-ui;
    max-height: 22vh;
    overflow-y: auto;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    gap: 0.5rem;
    color: #d7bf7a;
  }
  li.error {
    color: #ff9aa8;
  }
  .host li {
    color: #ff9aa8;
  }
  .where {
    color: #9aa6c4;
    min-width: 5rem;
  }
  .hint {
    color: #9aa6c4;
  }
  .clean {
    color: #6f7b96;
    margin: 0;
  }
  .export {
    color: #9aa6c4;
    margin: 0 0 0.3rem;
  }
</style>
