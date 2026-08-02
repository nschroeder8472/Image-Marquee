<script lang="ts">
  /**
   * Four sides as one control (§8.3), with a link toggle.
   *
   * It owns the whole subtree, so it writes the object rather than four
   * separate slots — which is also what makes a four-sided change one undo.
   */
  import type { ControlProps } from '../props';

  const props: ControlProps = $props();

  const SIDES = ['top', 'right', 'bottom', 'left'] as const;
  type Side = (typeof SIDES)[number];

  let linked = $state(true);

  const inset = $derived(
    (typeof props.value === 'object' && props.value !== null
      ? (props.value as Partial<Record<Side, number>>)
      : {}) satisfies Partial<Record<Side, number>>,
  );

  const step = $derived(props.entry.range?.step ?? 1);

  function write(side: Side, next: number) {
    props.change(
      linked
        ? { top: next, right: next, bottom: next, left: next }
        : { ...{ top: 0, right: 0, bottom: 0, left: 0 }, ...inset, [side]: next },
    );
  }
</script>

<div class="inset">
  <label class="link">
    <input type="checkbox" bind:checked={linked} disabled={props.locked} />
    link
  </label>
  {#each SIDES as side (side)}
    <label class="side">
      <span>{side.charAt(0)}</span>
      <input
        type="number"
        {step}
        value={inset[side] ?? 0}
        disabled={props.locked}
        onchange={(event) => write(side, event.currentTarget.valueAsNumber)}
      />
    </label>
  {/each}
</div>

<style>
  .inset {
    display: flex;
    gap: 0.35rem;
    align-items: center;
    flex-wrap: wrap;
  }
  .side {
    display: flex;
    align-items: center;
    gap: 0.2rem;
  }
  .side input {
    width: 4rem;
  }
  .side span,
  .link {
    color: #9aa6c4;
    font-size: 11px;
  }
  .link {
    display: flex;
    align-items: center;
    gap: 0.2rem;
  }
</style>
