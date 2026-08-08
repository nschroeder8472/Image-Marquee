<script lang="ts">
  /**
   * The selection layer, sitting above one frame's canvas.
   *
   * A DOM overlay rather than anything drawn into the surface: the surface
   * belongs to the worker from the moment it was transferred, and nothing on
   * the main thread may paint into it. Handles, guides and the rubber band are
   * ordinary elements positioned over it.
   *
   * Coordinates come in as client pixels and go out as sheet pixels. The
   * transform is read from the frame's own published rect — the editor never
   * works out where a frame sits, because that is layout, and layout happens
   * once, in Rust (constraint #4).
   */
  import type { Editor } from '../app/editor.svelte';
  import type { Rect } from '../scene/generated';
  import { cornersOf, handleAnchors, type Corners, type HandleKind, type Point } from './geometry';

  interface Props {
    editor: Editor;
    frame: number;
  }

  const { editor, frame }: Props = $props();

  let host: HTMLDivElement;
  let band = $state<Rect | undefined>(undefined);
  let bandFrom: Point | undefined;

  const interaction = $derived(editor.canvas);
  /**
   * Read from the editor's mirror, not from `interaction.bounds`.
   *
   * The interaction model is plain TypeScript — testable without a browser
   * precisely because it is not reactive — so reading its field here would
   * compute once at mount, when no preview has finished and bounds are empty,
   * and never again. Every outline, handle and hit-test target would be
   * missing, with each half working perfectly in isolation.
   */
  const bounds = $derived(editor.bounds);
  /** Sparse, and read from the same mirror for the same reason as `bounds`. */
  const outlines = $derived(editor.outlines);
  const frameRect = $derived(bounds[`/frames/${frame}`]);
  const selection = $derived(editor.editState.selection);

  /**
   * Everything inside this frame that has a published rect. Nested elements —
   * a caption and the box behind it — are all listed; `hitTest` picks the
   * smallest one under the pointer, so the inner one wins a click.
   */
  const mine = $derived(
    Object.entries(bounds)
      .filter(([path]) => path.startsWith(`/frames/${frame}/`))
      .map(([path, rect]) => [path, outlines[path] ?? cornersOf(rect)] as const),
  );

  /** Sheet pixels per client pixel, from the frame's own rect and the box on screen. */
  function scale(): number {
    const box = host?.getBoundingClientRect();
    return box && frameRect && box.width > 0 ? frameRect.w / box.width : 1;
  }

  function sheetPoint(event: PointerEvent | MouseEvent): Point {
    const box = host.getBoundingClientRect();
    const factor = scale();
    return {
      x: (frameRect?.x ?? 0) + (event.clientX - box.left) * factor,
      y: (frameRect?.y ?? 0) + (event.clientY - box.top) * factor,
    };
  }

  /** A sheet-space rect as a percentage box inside this frame's overlay. */
  function place(rect: Rect): string {
    if (!frameRect) {
      return 'display:none';
    }
    const left = ((rect.x - frameRect.x) / frameRect.w) * 100;
    const top = ((rect.y - frameRect.y) / frameRect.h) * 100;
    return `left:${left}%;top:${top}%;width:${(rect.w / frameRect.w) * 100}%;height:${(rect.h / frameRect.h) * 100}%`;
  }

  /** A sheet-space point as a percentage position inside this frame's overlay. */
  function at(point: Point): { left: number; top: number } {
    if (!frameRect) {
      return { left: 0, top: 0 };
    }
    return {
      left: ((point.x - frameRect.x) / frameRect.w) * 100,
      top: ((point.y - frameRect.y) / frameRect.h) * 100,
    };
  }

  /** An outline as an SVG polygon, in the same percentage space. */
  function polygon(shape: Corners): string {
    return shape.map((corner) => `${at(corner).left},${at(corner).top}`).join(' ');
  }

  /**
   * A handle, pinned to its anchor and pushed clear of the shape.
   *
   * The standoff is in client pixels rather than sheet units, so a handle keeps
   * its size and its gap at every zoom — which is why `handleAnchors` hands back
   * a direction instead of a position it has already offset.
   */
  function pin(anchor: { at: Point; out: Point }): string {
    const { left, top } = at(anchor.at);
    const push = `translate(-50%, -50%) translate(${anchor.out.x * STANDOFF}px, ${anchor.out.y * STANDOFF}px)`;
    return `left:${left}%;top:${top}%;transform:${push}`;
  }

  /** How far outside the shape a handle sits, in client pixels. */
  const STANDOFF = 14;

  function down(event: PointerEvent) {
    if (!frameRect) {
      return;
    }
    const at = sheetPoint(event);
    const hit = interaction.hitTest(at);
    host.setPointerCapture(event.pointerId);

    if (!hit) {
      // Empty space: start a rubber band. `shift` keeps what is already chosen.
      if (!event.shiftKey) {
        editor.edit.select([], 'replace');
      }
      bandFrom = at;
      band = { x: at.x, y: at.y, w: 0, h: 0 };
      return;
    }

    editor.edit.select([hit], event.shiftKey ? 'toggle' : 'replace');
    interaction.beginHandleDrag('move', hit, at);
  }

  function move(event: PointerEvent) {
    if (!frameRect) {
      return;
    }
    const at = sheetPoint(event);

    if (bandFrom) {
      band = {
        x: Math.min(bandFrom.x, at.x),
        y: Math.min(bandFrom.y, at.y),
        w: Math.abs(at.x - bandFrom.x),
        h: Math.abs(at.y - bandFrom.y),
      };
      return;
    }

    interaction.dragTo(at);
  }

  function up(event: PointerEvent) {
    host.releasePointerCapture(event.pointerId);

    if (bandFrom && band) {
      editor.edit.select(interaction.hitTestRegion(band), event.shiftKey ? 'add' : 'replace');
      bandFrom = undefined;
      band = undefined;
      return;
    }
    interaction.endDrag();
  }

  function grab(handle: HandleKind, path: string, event: PointerEvent) {
    event.stopPropagation();
    host.setPointerCapture(event.pointerId);
    interaction.beginHandleDrag(handle, path, sheetPoint(event));
  }
</script>

<div
  class="overlay"
  bind:this={host}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={() => interaction.cancelDrag()}
  role="application"
  aria-label={`Frame ${frame + 1} canvas`}
>
  <!--
    Escape belongs to the shell's keyboard map, not here: a gesture should be
    abandonable whether or not this overlay happens to hold focus, and during a
    pointer drag it usually does not.
  -->
  <!--
    One SVG for every outline in the frame. A polygon rather than a CSS outline
    because a turned element is not a box — and an unturned one is the same
    polygon through its own four corners, so there is no second path to keep in
    step. `viewBox` is the percentage space `place` already works in.
  -->
  <svg class="outlines" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
    {#each mine as [path, shape] (path)}
      <polygon class={selection.has(path) ? 'selected' : 'hoverable'} points={polygon(shape)} />
    {/each}
  </svg>

  {#each mine as [path, shape] (path)}
    {#if selection.has(path)}
      {@const anchors = handleAnchors(shape)}
      <button
        class="handle corner"
        aria-label="Scale"
        style={pin(anchors.scale)}
        onpointerdown={(event) => grab('scale-corner', path, event)}
      ></button>
      <button
        class="handle rotate"
        aria-label="Rotate"
        style={pin(anchors.rotate)}
        onpointerdown={(event) => grab('rotate', path, event)}
      ></button>
      {#if path.endsWith('/device')}
        <button
          class="handle tilt"
          aria-label="Tilt"
          style={pin(anchors.tilt)}
          onpointerdown={(event) => grab('tilt-gizmo', path, event)}
        ></button>
      {/if}
    {/if}
  {/each}

  {#each interaction.guides as guide, index (index)}
    {#if frameRect}
      <div
        class="guide {guide.kind}"
        style={place({
          x: Math.min(guide.from.x, guide.to.x),
          y: Math.min(guide.from.y, guide.to.y),
          w: Math.max(Math.abs(guide.to.x - guide.from.x), 1),
          h: Math.max(Math.abs(guide.to.y - guide.from.y), 1),
        })}
      ></div>
    {/if}
  {/each}

  {#if band}
    <div class="band" style={place(band)}></div>
  {/if}
</div>

<style>
  .overlay {
    position: absolute;
    inset: 0;
    touch-action: none;
  }
  .guide,
  .band {
    position: absolute;
  }
  /*
    The outlines layer never takes a pointer event: hit-testing is `hitTest`
    against the published shapes, not the DOM, so a polygon that swallowed
    clicks would answer with paint order instead of with area.
  */
  .outlines {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    pointer-events: none;
    overflow: visible;
  }
  .outlines polygon {
    fill: none;
    /* The viewBox is 100×100 and stretched, so a plain width would scale with
       the frame's aspect. `vector-effect` keeps the line at device pixels. */
    vector-effect: non-scaling-stroke;
  }
  .hoverable {
    stroke: transparent;
    stroke-width: 1;
  }
  .selected {
    stroke: #5b8cff;
    stroke-width: 1.5;
  }
  .handle {
    position: absolute;
    width: 9px;
    height: 9px;
    padding: 0;
    border: 1px solid #0b1020;
    border-radius: 2px;
    background: #5b8cff;
    cursor: grab;
  }
  .rotate,
  .tilt {
    border-radius: 50%;
  }
  .tilt {
    background: #ffd479;
  }
  .guide {
    background: #ff6ec7;
    pointer-events: none;
  }
  .guide.safe {
    background: #ffd479;
  }
  .band {
    background: #5b8cff22;
    border: 1px solid #5b8cff;
    pointer-events: none;
  }
</style>
