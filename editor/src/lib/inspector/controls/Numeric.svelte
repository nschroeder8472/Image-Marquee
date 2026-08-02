<script lang="ts">
  /**
   * An unbounded number. Arrow keys step it; the browser owns that.
   *
   * Blank where the document holds nothing — the slot is inheriting from
   * `defaults` or resolving from a preset, and this cannot know which. A number
   * invented to fill the box would read as the author's own choice.
   */
  import { asNumber, type ControlProps } from '../props';

  const props: ControlProps = $props();

  const at = $derived(asNumber(props));
</script>

<input
  type="number"
  aria-label={props.entry.label}
  step={props.entry.range?.step ?? 'any'}
  value={at ?? ''}
  placeholder="inherited"
  disabled={props.locked}
  onchange={(event) => props.change(event.currentTarget.valueAsNumber)}
/>
{#if props.entry.unit}<span class="unit">{props.entry.unit}</span>{/if}

<style>
  input {
    width: 6rem;
  }
  input::placeholder {
    color: #5d6a8a;
    font-style: italic;
  }
  .unit {
    color: #9aa6c4;
    font-size: 11px;
  }
</style>
