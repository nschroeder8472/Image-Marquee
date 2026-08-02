/**
 * The shapes `/api` and `/ws` carry.
 *
 * Hand-written, deliberately: these are envelopes the server invents — an
 * upload index, a face listing, a change notification — not pieces of the scene
 * schema. Everything that *is* part of the schema (`Scene`, `Diagnostic`,
 * `DeviceSpec`) is imported from the generated types instead, because a
 * hand-written copy of one of those would be the parallel implementation the
 * TS/Rust boundary rule forbids.
 */

import type { DeviceSpec, Scene } from '../scene/generated';

export interface ProjectInfo {
  scene_path: string;
  devices: DeviceSpec[];
  font_index: FontFaceEntry[];
}

export interface AssetEntry {
  path: string;
  size: number;
  /** `blake3`, the same hash the renderer identifies assets by. */
  hash: string;
}

export interface FontFaceEntry {
  face_id: string;
  family: string;
  weight: number;
  italic: boolean;
  size: number;
}

/** One exported frame's identity. The server owns where it lands. */
export interface OutputTarget {
  locale: string;
  device: string;
  index: number;
  slug: string;
}

export interface SceneChanged {
  revision: string;
  body: string;
}

/**
 * A discriminated union rather than a thrown error.
 *
 * A 409 is an expected outcome of normal use — two windows on one project — and
 * the conflict prompt is a feature. Routing it through the failure channel
 * invites a `catch` that swallows it.
 */
export type PutSceneResult =
  | { kind: 'saved'; revision: string }
  | { kind: 'conflict'; theirs: Scene; revision: string };

/** The server refused, or could not answer. */
export class BridgeError extends Error {
  constructor(
    readonly status: number,
    readonly url: string,
    message: string,
  ) {
    super(message);
    this.name = 'BridgeError';
  }
}
