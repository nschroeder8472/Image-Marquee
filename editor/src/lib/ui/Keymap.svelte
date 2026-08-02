<script lang="ts">
  /**
   * The shell's keyboard map.
   *
   * On the window rather than on any one surface: undo should work wherever the
   * focus happens to be, and Escape has to reach a live gesture during a
   * pointer drag — which is exactly when no overlay holds focus.
   *
   * Nothing here decides what a key *does* to the document. Each binding calls
   * the same Edit Model method the rail and the gizmos call, so a nudge and a
   * drag land on one stack.
   */
  import type { Editor } from '../app/editor.svelte';

  const { editor }: { editor: Editor } = $props();

  /** §8.4: one pixel, ten with shift. */
  const STEP = 1;
  const COARSE = 10;

  const ARROWS: Record<string, { x: number; y: number }> = {
    ArrowLeft: { x: -1, y: 0 },
    ArrowRight: { x: 1, y: 0 },
    ArrowUp: { x: 0, y: -1 },
    ArrowDown: { x: 0, y: 1 },
  };

  /**
   * Whether the key belongs to whatever the author is typing into.
   *
   * A text field, a number field or the JSON drawer owns its own arrows and its
   * own undo — intercepting them here would make the caption box unusable.
   */
  function typing(target: EventTarget | null): boolean {
    // Not every keydown targets an element — `window` and `document` are both
    // possible — and `closest` on one of those is a TypeError that takes the
    // whole keymap down with it, undo included.
    if (!(target instanceof Element)) {
      return false;
    }
    return (
      (target instanceof HTMLElement && target.isContentEditable) ||
      ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName) ||
      target.closest('.cm-editor') !== null
    );
  }

  function pressed(event: KeyboardEvent) {
    // Escape reaches a gesture wherever focus is: a drag abandoned only when
    // the canvas happens to be focused is a drag you cannot abandon.
    if (event.key === 'Escape') {
      editor.canvas.cancelDrag();
      return;
    }

    if (typing(event.target)) {
      return;
    }

    const meta = event.metaKey || event.ctrlKey;

    if (meta && event.key.toLowerCase() === 'z') {
      event.preventDefault();
      if (event.shiftKey) {
        editor.edit.redo();
        return;
      }
      editor.edit.undo();
      return;
    }

    const arrow = ARROWS[event.key];
    if (arrow) {
      const selection = [...editor.editState.selection];
      if (selection.length === 0) {
        return;
      }
      event.preventDefault();
      const by = event.shiftKey ? COARSE : STEP;
      editor.canvas.nudge(selection, arrow.x * by, arrow.y * by);
    }
  }
</script>

<svelte:window onkeydown={pressed} />
