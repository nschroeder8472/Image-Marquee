<script lang="ts">
  /**
   * §8.2's named region and the free point it expands to, as one affordance.
   *
   * Picking a region writes the region; touching X or Y writes a point. That
   * substitution is exactly what the Edit Model records an origin for, so the
   * revert arrow above can put the region back.
   */
  import type { ControlProps } from '../props';

  const props: ControlProps = $props();

  const region = $derived(typeof props.value === 'string' ? props.value : '');
  const point = $derived.by(() => {
    for (const candidate of [props.value, props.display]) {
      if (typeof candidate === 'object' && candidate !== null && 'x' in candidate) {
        return candidate as { x: number; y: number };
      }
    }
    return { x: 0, y: 0 };
  });

  function move(axis: 'x' | 'y', next: number) {
    props.change({ ...point, [axis]: next });
  }
</script>

<div class="position">
  <select
    value={region}
    disabled={props.locked}
    onchange={(event) => props.change(event.currentTarget.value)}
  >
    {#if region === ''}
      <option value="" disabled selected>free</option>
    {/if}
    {#each props.entry.choices ?? [] as choice (choice)}
      <option value={choice}>{choice}</option>
    {/each}
  </select>
  {#each ['x', 'y'] as const as axis (axis)}
    <label>
      <span>{axis}</span>
      <input
        type="number"
        step="1"
        value={point[axis]}
        disabled={props.locked}
        onchange={(event) => move(axis, event.currentTarget.valueAsNumber)}
      />
    </label>
  {/each}
</div>

<style>
  .position {
    display: flex;
    gap: 0.35rem;
    align-items: center;
    flex-wrap: wrap;
  }
  label {
    display: flex;
    align-items: center;
    gap: 0.2rem;
  }
  input {
    width: 4.5rem;
  }
  span {
    color: #9aa6c4;
    font-size: 11px;
  }
</style>
