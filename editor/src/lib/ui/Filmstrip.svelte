<script lang="ts">
  /**
   * The frame rail. Drag a slot onto another to reorder; drop a file on one to
   * give it a screenshot.
   */
  import type { Editor } from '../app/editor.svelte';
  import FrameSlot from './FrameSlot.svelte';

  const { editor }: { editor: Editor } = $props();

  let dragging = $state<number | undefined>(undefined);
</script>

{#if editor.frameCount === 0}
  <p class="empty">
    This document has no frames. Add one in <code>scene.json</code>, or the renderer will say
    so.
  </p>
{:else}
  <!-- `role="list"`, because a `listitem` outside a list is a role with no owner. -->
  <div class="filmstrip" role="list">
    {#each editor.scene.frames as _frame, index (index)}
      <div
        draggable="true"
        ondragstart={() => (dragging = index)}
        ondragend={() => (dragging = undefined)}
        ondrop={() => {
          if (dragging !== undefined && dragging !== index) {
            editor.reorderFrames(dragging, index);
          }
          dragging = undefined;
        }}
        role="listitem"
      >
        <FrameSlot {editor} frame={index} />
      </div>
    {/each}
  </div>
{/if}

<style>
  .filmstrip {
    display: flex;
    gap: 0.75rem;
    overflow-x: auto;
    padding: 1rem;
    align-items: flex-start;
  }
  .empty {
    color: #9aa6c4;
    font: 14px/1.6 system-ui;
    padding: 1rem;
  }
</style>
