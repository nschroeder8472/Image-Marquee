<script lang="ts">
  /**
   * The right rail: the manifest, projected over whatever is selected.
   *
   * There is no panel per element type here and there is not meant to be. A
   * field added to the schema appears in this rail because it appears in the
   * manifest — which is the same mechanism the coverage gate protects, seen
   * from the end a person looks at.
   */
  import type { Editor } from '../app/editor.svelte';
  import { resolveManifest, type GroupId, type ManifestEntry } from '../manifest';
  import Control from './Control.svelte';

  const { editor }: { editor: Editor } = $props();

  /** Panel order. Anything the manifest grows lands at the end rather than vanishing. */
  const ORDER: readonly GroupId[] = [
    'device',
    'text',
    'box',
    'background',
    'overlay',
    'frame',
    'theme',
    'output',
  ];

  const selection = $derived(editor.editState.selection);
  const entries = $derived(resolveManifest(selection));

  const groups = $derived.by(() => {
    const byGroup = new Map<GroupId, ManifestEntry[]>();
    for (const entry of entries) {
      const found = byGroup.get(entry.group);
      if (found) {
        found.push(entry);
        continue;
      }
      byGroup.set(entry.group, [entry]);
    }

    return [...byGroup.entries()].sort(
      ([left], [right]) => rank(ORDER, left) - rank(ORDER, right),
    );
  });

  function rank(order: readonly GroupId[], group: GroupId): number {
    const at = order.indexOf(group);
    return at === -1 ? order.length : at;
  }

  let collapsed = $state<Record<string, boolean>>({});
</script>

<aside class="rail" aria-label="Inspector">
  {#if selection.size === 0}
    <p class="empty">Select a frame or an element to edit its properties.</p>
  {:else if entries.length === 0}
    <p class="empty">Nothing editable under this selection.</p>
  {:else}
    <p class="what">
      {selection.size === 1 ? [...selection][0] : `${selection.size} elements`}
    </p>
    {#each groups as [group, controls] (group)}
      <section>
        <h2>
          <button onclick={() => (collapsed[group] = !collapsed[group])}>
            <span class="chevron" class:shut={collapsed[group]}>▾</span>
            {group}
            <span class="count">{controls.length}</span>
          </button>
        </h2>
        {#if !collapsed[group]}
          {#each controls as entry (entry.path)}
            <Control {editor} {entry} />
          {/each}
        {/if}
      </section>
    {/each}
  {/if}
</aside>

<style>
  .rail {
    width: 24rem;
    flex: 0 0 auto;
    overflow-y: auto;
    border-left: 1px solid #1e2740;
    background: #0d1326;
  }
  .empty,
  .what {
    color: #9aa6c4;
    font: 12px/1.6 system-ui;
    padding: 1rem;
    margin: 0;
  }
  .what {
    font-family: ui-monospace, monospace;
    padding: 0.75rem 0.6rem 0.25rem;
    overflow-wrap: anywhere;
  }
  h2 {
    margin: 0;
    position: sticky;
    top: 0;
    background: #131b33;
  }
  h2 button {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 0.4rem;
    background: none;
    border: none;
    color: #e6ecf7;
    font: 600 11px/1 system-ui;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    padding: 0.55rem 0.6rem;
    cursor: pointer;
  }
  .chevron {
    transition: transform 120ms;
  }
  .chevron.shut {
    transform: rotate(-90deg);
  }
  .count {
    margin-left: auto;
    color: #6c7a9c;
    font-weight: 400;
  }
  section {
    border-bottom: 1px solid #1e2740;
    padding-bottom: 0.35rem;
  }
</style>
