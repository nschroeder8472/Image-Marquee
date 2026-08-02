<script lang="ts">
  /**
   * A slider paired with a numeric field. §8.3 asks for both on every bounded
   * property, and they write the same slot through the same gesture — which is
   * the §8.4 criterion in miniature.
   *
   * Without a range from the schema there is nothing to slide along, so the
   * field stands alone rather than inventing bounds the validator would not
   * agree with.
   *
   * **A gesture has to end however the pointer ends.** `pointerup` only fires
   * if the pointer was still over the input, and `pointercancel` — an
   * interrupted touch, a browser gesture taking over — fires *instead* of it.
   * Either one left unhandled leaves the gesture open, and with it autosave
   * suspended for the rest of the session: the document silently stops reaching
   * disk and nothing on screen says so. `change` fires on release either way,
   * and committing twice is a no-op.
   */
  import { asNumber, midpoint, type ControlProps } from '../props';

  const props: ControlProps = $props();

  const at = $derived(asNumber(props));
  const range = $derived(props.entry.range);
  /**
   * A range input has to sit somewhere, and an unset slot has no value to sit
   * at. Mid-range, dimmed, with the number beside it blank: parked rather than
   * pointing at a minimum the author never chose.
   */
  const unset = $derived(at === undefined);
  const thumb = $derived(at ?? midpoint(props));
</script>

{#if range}
  <input
    type="range"
    min={range.min}
    max={range.max}
    step={range.step}
    value={thumb}
    class:unset
    title={unset ? 'Not set here — inherited or from a preset' : undefined}
    disabled={props.locked}
    aria-label={props.entry.label}
    onpointerdown={() => props.begin()}
    oninput={(event) => props.change(event.currentTarget.valueAsNumber)}
    onchange={() => props.commit()}
    onpointerup={() => props.commit()}
    onpointercancel={() => props.abort()}
    onkeydown={(event) => event.key === 'Escape' && props.abort()}
  />
{/if}
<input
  class="number"
  type="number"
  aria-label={props.entry.label}
  min={range?.min}
  max={range?.max}
  step={range?.step ?? 'any'}
  value={at ?? ''}
  placeholder="inherited"
  disabled={props.locked}
  onchange={(event) => props.change(event.currentTarget.valueAsNumber)}
/>
{#if props.entry.unit}<span class="unit">{props.entry.unit}</span>{/if}

<style>
  input[type='range'] {
    flex: 1 1 auto;
    min-width: 0;
  }
  .number {
    width: 5.5rem;
  }
  .number::placeholder {
    color: #5d6a8a;
    font-style: italic;
  }
  .unset {
    opacity: 0.45;
  }
  .unit {
    color: #9aa6c4;
    font-size: 11px;
  }
</style>
