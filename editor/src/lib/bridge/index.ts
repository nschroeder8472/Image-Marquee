/**
 * The only part of the editor that knows a server exists.
 */

export { createProjectBridge } from './client';
export type { BridgeOptions, ProjectBridge, WebSocketLike } from './client';
export { BridgeError } from './protocol';
export type {
  AssetEntry,
  FontFaceEntry,
  OutputTarget,
  ProjectInfo,
  PutSceneResult,
  SceneChanged,
} from './protocol';
