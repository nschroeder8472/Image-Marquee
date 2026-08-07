<script lang="ts">
  /** Device class, save state, and the export button. */
  import type { Editor } from '../app/editor.svelte';

  const {
    editor,
    onopenGallery,
    onopenPalette,
  }: { editor: Editor; onopenGallery: () => void; onopenPalette: () => void } = $props();

  const busy = $derived(editor.exporting !== undefined);
</script>

<header>
  <strong>marquee</strong>

  <label>
    Device
    <select
      value={editor.device}
      disabled={busy}
      onchange={(event) => editor.changeDevice(event.currentTarget.value)}
    >
      {#each editor.project.devices as device (device.id)}
        <option value={device.id}>{device.label}</option>
      {/each}
    </select>
  </label>

  <button type="button" disabled={busy} onclick={onopenGallery}>Templates</button>
  <button type="button" disabled={busy} onclick={onopenPalette}>Theme from shot</button>

  <span class="spacer"></span>

  <span class="state">
    {#if editor.exporting}
      Exporting {editor.exporting.device} — frame {editor.exporting.frame + 1} of
      {editor.exporting.total}
    {:else if editor.saving}
      Saving…
    {:else}
      Saved
    {/if}
  </span>

  <button type="button" disabled={busy} onclick={() => void editor.exportAll()}>
    Export all
  </button>
</header>

<style>
  header {
    display: flex;
    align-items: center;
    gap: 1rem;
    padding: 0.6rem 1rem;
    border-bottom: 1px solid #1d2536;
    font: 14px/1.4 system-ui;
  }
  .spacer {
    flex: 1;
  }
  .state {
    color: #9aa6c4;
    font-size: 13px;
  }
  select,
  button {
    background: #151b28;
    color: inherit;
    border: 1px solid #2b3448;
    border-radius: 0.35rem;
    padding: 0.3rem 0.6rem;
  }
  button {
    cursor: pointer;
  }
  button[disabled] {
    opacity: 0.5;
    cursor: default;
  }
</style>
