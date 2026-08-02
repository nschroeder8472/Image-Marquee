<script lang="ts">
  /**
   * The raw JSON drawer (§8.1). CodeMirror over the buffer, with the same
   * `Diagnostic` stream the rest of the editor uses.
   *
   * Bidirectional, with one rule deciding which direction wins: the buffer
   * belongs to the author while it is dirty, so a preview repaint never
   * rewrites text under a cursor. Committing sends the whole document through
   * the Edit Model as one command, which is what makes a paste undoable.
   */
  import { autocompletion } from '@codemirror/autocomplete';
  import { defaultKeymap, history, historyKeymap } from '@codemirror/commands';
  import { json } from '@codemirror/lang-json';
  import { lintGutter, setDiagnostics } from '@codemirror/lint';
  import type { Diagnostic as LintDiagnostic } from '@codemirror/lint';
  import { EditorState } from '@codemirror/state';
  import { EditorView, keymap } from '@codemirror/view';

  import { untrack } from 'svelte';

  import type { Editor } from '../app/editor.svelte';
  import type { Diagnostic } from '../scene/generated';
  import { createJsonBuffer } from './buffer';

  const { editor }: { editor: Editor } = $props();

  /** How long the text must sit still before it is sent off to be validated. */
  const QUIET_MS = 350;

  let host: HTMLDivElement;
  let view: EditorView | undefined;
  let open = $state(false);
  let complaints = $state<readonly Diagnostic[]>([]);

  /**
   * Seeded from the document as it stands at mount, deliberately: from here on
   * the sync effect below decides when the buffer takes a new one, and reading
   * `editor.scene` reactively here would make *this* line fight that rule.
   */
  const buffer = untrack(() => createJsonBuffer(editor.scene));
  /** Mirrored, because the buffer is plain TypeScript and the buttons are not. */
  let dirty = $state(false);
  /**
   * True while *this component* is writing into the view.
   *
   * CodeMirror reports its own dispatches through the same update listener as
   * a keystroke, so without this every re-sync marks the buffer dirty — and a
   * dirty buffer is never synced again, which freezes the drawer on the first
   * document change and leaves discard unable to clear itself.
   */
  let writing = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  /**
   * The document changed elsewhere. Ignored while the buffer is dirty — that
   * is the rule the whole component exists to keep.
   */
  $effect(() => {
    const scene = editor.scene;
    if (buffer.dirty) {
      return;
    }

    // Synced whether or not the drawer is open. Gating this on the view meant a
    // drawer opened after any edit showed the document as it was at boot — the
    // buffer had simply never been told, and `EditorState.create` reads it.
    buffer.syncFromDocument(scene);
    if (view && view.state.doc.toString() !== buffer.text) {
      write(() =>
        view!.dispatch({
          changes: { from: 0, to: view!.state.doc.length, insert: buffer.text },
          // The cursor stays where it was: a repaint should not move it.
          selection: view!.state.selection,
          scrollIntoView: false,
        }),
      );
    }
  });

  $effect(() => {
    if (!open || view) {
      return;
    }

    view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: buffer.text,
        extensions: [
          json(),
          history(),
          lintGutter(),
          autocompletion(),
          keymap.of([...defaultKeymap, ...historyKeymap]),
          EditorView.updateListener.of((update) => {
            if (update.docChanged && !writing) {
              typed(update.state.doc.toString());
            }
          }),
          EditorView.theme({ '&': { fontSize: '12px' }, '.cm-scroller': { fontFamily: 'ui-monospace, monospace' } }, { dark: true }),
        ],
      }),
    });

    return () => {
      clearTimeout(timer);
      view?.destroy();
      view = undefined;
    };
  });

  /** Runs a dispatch that must not read back as the author typing. */
  function write(change: () => void) {
    writing = true;
    try {
      change();
    } finally {
      writing = false;
    }
  }

  function typed(text: string) {
    buffer.edit(text);
    dirty = buffer.dirty;
    clearTimeout(timer);
    // Validated on a pause rather than on every keystroke: a document being
    // typed is invalid for most of its life, and complaining about every
    // half-written token says nothing useful.
    timer = setTimeout(() => {
      void validate(text);
    }, QUIET_MS);
  }

  async function validate(text: string) {
    try {
      const found = await editor.validateText(text);
      // A later keystroke has already superseded this answer.
      if (buffer.text !== text) {
        return;
      }
      buffer.report(found);
      complaints = found;
      show(found);
    } catch {
      // The worker is gone; the shell reports that on its own channel. Leaving
      // the last complaints on screen beats replacing them with a lie.
    }
  }

  function show(found: readonly Diagnostic[]) {
    if (!view) {
      return;
    }
    view.dispatch(setDiagnostics(view.state, found.map((item) => marker(view!, item))));
  }

  /** A document-space diagnostic, placed on the line its pointer names. */
  function marker(target: EditorView, item: Diagnostic): LintDiagnostic {
    const at = locate(target.state.doc.toString(), item.path);
    return {
      from: at,
      to: at,
      severity: item.severity === 'error' ? 'error' : 'warning',
      message: item.fix_hint ? `${item.message} — ${item.fix_hint}` : item.message,
    };
  }

  /**
   * Where a JSON Pointer's last token appears in the text.
   *
   * Deliberately approximate: this is a gutter marker, not a parser, and a
   * marker on the right line beats a second JSON implementation kept in step
   * with the first.
   */
  function locate(text: string, pointer: string): number {
    const token = pointer.split('/').filter(Boolean).pop();
    if (!token) {
      return 0;
    }
    const found = text.indexOf(`"${token}"`);
    return found === -1 ? 0 : found;
  }

  function commit() {
    const result = buffer.apply();
    if (result.kind === 'invalid') {
      complaints = result.diagnostics;
      show(result.diagnostics);
      return;
    }

    editor.edit.apply({ t: 'replaceDocument', scene: result.scene });
    dirty = buffer.dirty;
    complaints = [];
  }

  function discard() {
    buffer.reset(editor.scene);
    complaints = [];
    if (view) {
      write(() =>
        view!.dispatch({ changes: { from: 0, to: view!.state.doc.length, insert: buffer.text } }),
      );
    }
    dirty = buffer.dirty;
  }

  const errors = $derived(complaints.filter((item) => item.severity === 'error').length);
</script>

<section class="drawer" class:open>
  <header>
    <button class="toggle" onclick={() => (open = !open)}>
      {open ? '▾' : '▴'} scene.json
    </button>
    {#if open}
      {#if errors > 0}
        <span class="errors">{errors} error{errors === 1 ? '' : 's'}</span>
      {/if}
      <button onclick={discard} disabled={!dirty}>discard</button>
      <button class="apply" onclick={commit} disabled={!dirty}>apply</button>
    {/if}
  </header>
  <div class="editor" bind:this={host} hidden={!open}></div>
</section>

<style>
  .drawer {
    border-top: 1px solid #1e2740;
    background: #0d1326;
  }
  header {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.3rem 0.6rem;
    font: 12px/1.5 system-ui;
  }
  header button {
    background: #1a2340;
    color: #e6ecf7;
    border: 1px solid #2a3556;
    border-radius: 3px;
    padding: 0.15rem 0.5rem;
    cursor: pointer;
    font: inherit;
  }
  header button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .toggle {
    margin-right: auto;
    font-family: ui-monospace, monospace;
  }
  .apply {
    background: #22407e;
  }
  .errors {
    color: #ff9aa8;
  }
  .editor {
    height: 16rem;
    overflow: auto;
  }
</style>
