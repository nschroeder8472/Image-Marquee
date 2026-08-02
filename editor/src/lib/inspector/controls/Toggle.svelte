<script lang="ts">
  import type { ControlProps } from '../props';

  const props: ControlProps = $props();
</script>

<input
  type="checkbox"
  aria-label={props.entry.label}
  checked={props.value === true}
  disabled={props.locked}
  onchange={(event) => props.change(event.currentTarget.checked)}
/>
