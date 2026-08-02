<script lang="ts">
  /**
   * One frame: the surface the worker paints into, and the target you drop a
   * screenshot on.
   *
   * The canvas is handed to the editor on mount and belongs to the worker from
   * then on — nothing here ever draws.
   */
  import { untrack } from 'svelte';

  import type { Editor } from '../app/editor.svelte';
  import Overlay from '../canvas/Overlay.svelte';

  interface Props {
    editor: Editor;
    frame: number;
  }

  const { editor, frame }: Props = $props();

  let canvas: HTMLCanvasElement;
  let over = $state(false);

  const complaints = $derived(editor.complaintsFor(frame));
  const errors = $derived(complaints.filter((item) => item.severity === 'error').length);

  /**
   * The handoff, once per element.
   *
   * `attach` is read through `untrack` because it *reads* editor state on its
   * way to registering the surface — the device it sizes against, the document
   * it paints. Tracked, this effect would re-run on every edit and every device
   * change, and its second run would hand the worker a canvas whose control was
   * already transferred. `attach` refuses that anyway; this keeps the effect
   * from being asked in the first place, so its dependencies are what its body
   * names: the frame and its canvas.
   */
  $effect(() => {
    const slot = { frame, canvas };
    untrack(() => editor.attach(slot.frame, slot.canvas));
    return () => untrack(() => editor.detach(slot.frame));
  });

  async function dropped(event: DragEvent) {
    over = false;
    const file = event.dataTransfer?.files?.[0];
    if (file) {
      await editor.dropOnFrame(frame, file);
    }
  }
</script>

<figure
  class="slot"
  class:over
  ondragover={(event) => {
    event.preventDefault();
    over = true;
  }}
  ondragleave={() => (over = false)}
  ondrop={(event) => {
    event.preventDefault();
    void dropped(event);
  }}
  role="group"
  aria-label={`Frame ${frame + 1}`}
>
  <!--
    No `width`/`height` here. The element's size belongs to whoever owns the
    canvas, and after `attach` that is the worker — a device change arrives as
    `resizeSurface`, not as an attribute this template rewrites underneath it.
  -->
  <!--
    The overlay is a sibling of the canvas inside a positioned wrapper, never a
    child of it: a `<canvas>` has no layout children, and the surface belongs to
    the worker in any case.
  -->
  <div class="surface">
    <canvas bind:this={canvas}></canvas>
    <Overlay {editor} {frame} />
  </div>

  <figcaption>
    <span class="index">{frame + 1}</span>
    {#if complaints.length > 0}
      <span class="badge" class:error={errors > 0} title={complaints.map((c) => c.message).join('\n')}>
        {complaints.length}
      </span>
    {/if}
    <span class="spacer"></span>
    <button type="button" onclick={() => editor.duplicateFrame(frame)} title="Duplicate">⧉</button>
    <button type="button" onclick={() => editor.deleteFrame(frame)} title="Delete">✕</button>
  </figcaption>
</figure>

<style>
  .slot {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 0.4rem;
    border: 2px dashed transparent;
    border-radius: 0.5rem;
    padding: 0.4rem;
  }
  .slot.over {
    border-color: #5b8cff;
    background: #5b8cff18;
  }
  .surface {
    position: relative;
    display: flex;
  }
  canvas {
    display: block;
    max-height: 60vh;
    width: auto;
    background: #11151f;
    border-radius: 0.35rem;
  }
  figcaption {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    font: 12px/1.4 system-ui;
    color: #9aa6c4;
  }
  .spacer {
    flex: 1;
  }
  .badge {
    background: #6b5d1f;
    color: #ffe9a3;
    border-radius: 999px;
    padding: 0 0.45rem;
  }
  .badge.error {
    background: #6b1f2a;
    color: #ffd0d6;
  }
  button {
    background: none;
    border: 1px solid #2b3448;
    color: inherit;
    border-radius: 0.3rem;
    cursor: pointer;
    padding: 0 0.35rem;
  }
</style>
