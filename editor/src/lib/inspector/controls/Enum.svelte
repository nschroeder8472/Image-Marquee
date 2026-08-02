<script lang="ts">
  /**
   * The dropdown, and §8.2's whole point: after expansion has overwritten
   * `"iso-left"` with concrete angles, the list still offers the presets and
   * shows that none of them is currently selected. Reverting is the arrow in
   * the chrome above, not an entry in here.
   */
  import type { ControlProps } from '../props';

  const props: ControlProps = $props();

  const chosen = $derived(typeof props.value === 'string' ? props.value : '');
</script>

<select
  value={chosen}
  aria-label={props.entry.label}
  disabled={props.locked}
  onchange={(event) => props.change(event.currentTarget.value)}
>
  {#if chosen === ''}
    <!-- The document holds an expanded value, so no preset is the answer. -->
    <option value="" disabled selected>custom</option>
  {/if}
  {#each props.entry.choices ?? [] as choice (choice)}
    <option value={choice}>{choice}</option>
  {/each}
</select>

<style>
  select {
    flex: 1 1 auto;
    min-width: 0;
  }
</style>
