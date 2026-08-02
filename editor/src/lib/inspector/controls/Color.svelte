<script lang="ts">
  /**
   * A colour well beside the text the document actually holds — because that
   * text may be `@accent`, which no colour input can represent. Typing a token
   * writes the token; using the well writes a literal, which is the expansion
   * §8.2 describes.
   */
  import { asText, type ControlProps } from '../props';

  const props: ControlProps = $props();

  const written = $derived(asText(props));
  /** What the well shows: the resolved colour when the document holds a token. */
  const swatch = $derived(
    /^#[0-9a-fA-F]{3,8}$/.test(written)
      ? written
      : typeof props.display === 'string' && props.display.startsWith('#')
        ? props.display
        : '#000000',
  );
</script>

<input
  type="color"
  value={swatch.slice(0, 7)}
  disabled={props.locked}
  onpointerdown={() => props.begin()}
  oninput={(event) => props.change(event.currentTarget.value)}
  onchange={() => props.commit()}
  onpointercancel={() => props.abort()}
/>
<input
  class="literal"
  type="text"
  value={written}
  disabled={props.locked}
  onchange={(event) => props.change(event.currentTarget.value)}
/>

<style>
  input[type='color'] {
    width: 2rem;
    padding: 0;
    border: none;
    background: none;
  }
  .literal {
    flex: 1 1 auto;
    min-width: 0;
    font-family: ui-monospace, monospace;
  }
</style>
