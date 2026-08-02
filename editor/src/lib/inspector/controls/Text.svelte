<script lang="ts">
  /**
   * Committed on change rather than on every keystroke: the stack should hold
   * "the caption became this", not one entry per letter typed.
   */
  import { asText, type ControlProps } from '../props';

  const props: ControlProps = $props();
</script>

<input
  type="text"
  aria-label={props.entry.label}
  value={asText(props)}
  disabled={props.locked}
  onchange={(event) => props.change(event.currentTarget.value)}
/>

<style>
  input {
    flex: 1 1 auto;
    min-width: 0;
  }
</style>
