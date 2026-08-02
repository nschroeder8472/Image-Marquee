<script lang="ts">
  /**
   * A family name or a `@token` into `theme.fonts`. The list of families the
   * project actually has is the server's to know, so this offers the theme's
   * tokens and accepts anything typed.
   */
  import { asText, type ControlProps } from '../props';

  const props: ControlProps = $props();
  /**
   * A JSON Pointer is full of slashes, and an id containing one is legal HTML
   * but not a valid CSS selector — so `querySelector` on it throws, in tests
   * and in any code that later tries to find this element.
   */
  const listId = $derived(`fonts-${props.path.replace(/[^\w-]+/g, '-')}`);
</script>

<input
  type="text"
  aria-label={props.entry.label}
  list={listId}
  value={asText(props)}
  disabled={props.locked}
  onchange={(event) => props.change(event.currentTarget.value)}
/>
<datalist id={listId}>
  {#each props.tokens as token (token)}
    <option value={`@${token}`}></option>
  {/each}
</datalist>

<style>
  input {
    flex: 1 1 auto;
    min-width: 0;
  }
</style>
