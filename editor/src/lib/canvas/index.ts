/**
 * Canvas Interaction: the overlay above the worker-owned surface, and the
 * geometry it hit-tests and snaps with.
 */

export { createCanvasInteraction } from './interaction';
export type { CanvasInteraction } from './interaction';
export { DEFAULT_SNAP, isFrame } from './geometry';
export type { Guide, HandleKind, Point, SnapConfig, SnapTarget } from './geometry';
export { default as Overlay } from './Overlay.svelte';
