/**
 * The scene document as TypeScript holds it: generated types, a structural
 * store, and the autosave timing that carries edits back to disk.
 */

export type { Diagnostic, FrameSpec, Scene } from './generated';
export { createSceneStore } from './store';
export type { SceneListener, SceneStore, Unsubscribe } from './store';
export { startAutosave } from './autosave';
export type { Autosave, SaveScene } from './autosave';
