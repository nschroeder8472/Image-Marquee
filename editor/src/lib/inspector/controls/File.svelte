<script lang="ts">
  /**
   * A project-relative asset path. Shown as text and never as a file picker:
   * the document references paths inside the project, and a picker would hand
   * back one from anywhere on disk. Dropping a file on a frame is the way in —
   * that route writes the file to the server first, so the document never
   * points at something absent.
   */
  import { asText, type ControlProps } from '../props';

  const props: ControlProps = $props();
</script>

<input
  type="text"
  aria-label={props.entry.label}
  value={asText(props)}
  placeholder="not set"
  disabled={props.locked}
  onchange={(event) => props.change(event.currentTarget.value)}
/>

<style>
  input {
    flex: 1 1 auto;
    min-width: 0;
    font-family: ui-monospace, monospace;
  }
</style>
