<script lang="ts">
  /**
   * One row of the rail: a label, the primitive its manifest entry asks for,
   * and the two affordances §8.2 and §8.5 name — a revert arrow beside a value
   * that was expanded, and a lock toggle on everything.
   *
   * The dispatch is a lookup, not a chain of conditionals about which property
   * this is. A control knows its widget kind and nothing else about what it
   * edits, which is what keeps the rail a projection of the manifest rather
   * than a panel per element type.
   */
  import type { Editor } from '../app/editor.svelte';
  import { isRejected, type DragSession } from '../edit';
  import type { ManifestEntry } from '../manifest';
  import { valueAt } from '../pointer';
  import type { ControlProps } from './props';
  import Color from './controls/Color.svelte';
  import Enum from './controls/Enum.svelte';
  import File from './controls/File.svelte';
  import Font from './controls/Font.svelte';
  import Inset4 from './controls/Inset4.svelte';
  import Numeric from './controls/Numeric.svelte';
  import Position from './controls/Position.svelte';
  import Slider from './controls/Slider.svelte';
  import Text from './controls/Text.svelte';
  import Toggle from './controls/Toggle.svelte';

  interface Props {
    editor: Editor;
    entry: ManifestEntry;
  }

  const { editor, entry }: Props = $props();

  const WIDGETS = {
    slider: Slider,
    numeric: Numeric,
    toggle: Toggle,
    enum: Enum,
    text: Text,
    color: Color,
    font: Font,
    file: File,
    inset4: Inset4,
    position: Position,
  } as const;

  /** A gesture, while one is open. Discrete controls never set it. */
  let session: DragSession | undefined;

  const scene = $derived(editor.scene);
  const value = $derived(valueAt(scene, entry.path));
  /**
   * These three read document state through the Edit Model, which is not itself
   * reactive — so the document is named here to make the dependency real.
   * Re-deriving the lock rule locally instead would give one lock two meanings.
   */
  const display = $derived.by(() => {
    void scene;
    return editor.edit.displayAt(entry.path);
  });
  const origin = $derived.by(() => {
    void scene;
    return editor.edit.originAt(entry.path);
  });
  const locked = $derived.by(() => {
    void scene;
    return editor.edit.isLocked(entry.path);
  });
  /**
   * The theme's own token names, for the slots that accept one. Read from the
   * document rather than from a list kept beside it, so a token added in the
   * palette is offered by every control that could use it.
   */
  const tokens = $derived(
    Object.keys((entry.kind === 'font' ? scene.theme?.fonts : scene.theme?.palette) ?? {}),
  );

  // Named `bound`, not `props`: a local called `props` shadows the `$props` rune.
  const bound: ControlProps = $derived({
    entry,
    path: entry.path,
    value,
    display,
    origin: origin === undefined ? undefined : JSON.stringify(origin),
    locked,
    tokens,
    begin() {
      const started = editor.edit.beginDrag(entry.path);
      session = isRejected(started) ? undefined : started;
    },
    change(next: unknown) {
      if (session) {
        session.update(next);
        return;
      }
      // No gesture open, so this is a discrete edit and one command by itself.
      editor.edit.apply({ t: 'set', path: entry.path, value: next });
    },
    commit() {
      session?.commit();
      session = undefined;
    },
    abort() {
      session?.abort();
      session = undefined;
    },
  });

  const Widget = $derived(WIDGETS[entry.kind as keyof typeof WIDGETS]);
</script>

<div class="control" class:locked>
  <span class="name">
    {entry.label}
    {#if origin}
      <button
        class="revert"
        title={`Back to ${JSON.stringify(origin)}`}
        onclick={() => editor.edit.revertToOrigin(entry.path)}
      >
        <span class="dot" aria-hidden="true"></span>
        <span class="visually-hidden">Revert {entry.label}</span>
      </button>
    {/if}
  </span>

  <div class="widget">
    {#if Widget}
      <Widget {...bound} />
    {:else}
      <!--
        A widget kind the manifest asked for and the rail does not implement.
        Said out loud rather than rendered as an empty row: a control that is
        silently missing is constraint #8 decaying where nobody can see it.
      -->
      <span class="missing">no <code>{entry.kind}</code> control yet</span>
    {/if}
  </div>

  <button
    class="lock"
    class:on={locked}
    title={locked ? 'Unlock this property' : 'Lock this property'}
    onclick={() => editor.edit.toggleLock(entry.path)}
  >
    {locked ? '🔒' : '🔓'}
  </button>
</div>

<style>
  .control {
    display: grid;
    grid-template-columns: 9rem 1fr auto;
    gap: 0.5rem;
    align-items: center;
    padding: 0.2rem 0.6rem;
    font: 12px/1.5 system-ui;
  }
  .control.locked .widget {
    opacity: 0.55;
  }
  .name {
    color: #c3ccdf;
    display: flex;
    align-items: center;
    gap: 0.3rem;
    overflow-wrap: anywhere;
  }
  .widget {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    min-width: 0;
  }
  .revert {
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
    line-height: 0;
  }
  .dot {
    display: inline-block;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #5b8cff;
  }
  .lock {
    background: none;
    border: none;
    cursor: pointer;
    font-size: 11px;
    opacity: 0.5;
  }
  .lock.on {
    opacity: 1;
  }
  .missing {
    color: #ffb27a;
    font-size: 11px;
  }
  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
</style>
