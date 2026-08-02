/**
 * The raw JSON drawer: a text buffer with its own lifecycle, and CodeMirror
 * over it.
 */

export { createJsonBuffer, serialize } from './buffer';
export type { ApplyResult, JsonBuffer } from './buffer';
export { default as Drawer } from './Drawer.svelte';
