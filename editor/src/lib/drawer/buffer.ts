/**
 * The drawer's text buffer, and who owns it when.
 *
 * Flow T's whole difficulty is one rule: **while the author is typing, the
 * document does not overwrite the text.** Re-serializing the model into the
 * buffer under a cursor destroys the edit in progress, and a hand-typed
 * document is invalid for most of the time it takes to write — so parsing on
 * every keystroke would blank the preview and bring it back continuously.
 *
 * Kept apart from CodeMirror so the lifecycle can be tested without an editor
 * widget: what this owns is *when* text and document exchange places, not how
 * the text is displayed.
 */

import type { Diagnostic, Scene } from '../scene/generated';

export type ApplyResult =
  | { kind: 'applied'; scene: Scene }
  /** Well-formed JSON, but not a document the views below could read. */
  | { kind: 'invalid'; diagnostics: Diagnostic[] };

export interface JsonBuffer {
  readonly text: string;
  /** True from the first keystroke until the buffer is applied or reset. */
  readonly dirty: boolean;
  readonly diagnostics: readonly Diagnostic[];

  /** The author typed. */
  edit(text: string): void;
  /** Ignored while dirty — see the rule above. */
  syncFromDocument(scene: Scene): void;
  /** What the worker said about the current text. */
  report(diagnostics: readonly Diagnostic[]): void;
  /** Valid parse → the scene to commit. Invalid → the buffer is kept. */
  apply(): ApplyResult;
  /** Throw the edit away and take the document again. */
  reset(scene: Scene): void;
}

export function createJsonBuffer(scene: Scene): JsonBuffer {
  return new OwnedJsonBuffer(scene);
}

/** The document as the drawer shows it. Stable key order, so a re-sync is a no-op. */
export function serialize(scene: Scene): string {
  return `${JSON.stringify(scene, null, 2)}\n`;
}

class OwnedJsonBuffer implements JsonBuffer {
  #text: string;
  #dirty = false;
  #diagnostics: readonly Diagnostic[] = [];

  constructor(scene: Scene) {
    this.#text = serialize(scene);
  }

  get text(): string {
    return this.#text;
  }

  get dirty(): boolean {
    return this.#dirty;
  }

  get diagnostics(): readonly Diagnostic[] {
    return this.#diagnostics;
  }

  edit(text: string): void {
    this.#text = text;
    this.#dirty = true;
  }

  syncFromDocument(scene: Scene): void {
    if (this.#dirty) {
      return;
    }
    this.#text = serialize(scene);
    this.#diagnostics = [];
  }

  report(diagnostics: readonly Diagnostic[]): void {
    this.#diagnostics = diagnostics;
  }

  /**
   * A parse *and* a shape check.
   *
   * `JSON.parse` proves syntax and nothing else; the cast on the next line
   * would otherwise claim a shape nothing had looked at. The renderer decides
   * what a scene *means* and says so as diagnostics — this only asks whether
   * the views below can iterate it.
   */
  apply(): ApplyResult {
    let parsed: unknown;
    try {
      parsed = JSON.parse(this.#text);
    } catch (error) {
      return { kind: 'invalid', diagnostics: [malformed(String(error))] };
    }

    const scene = parsed as Partial<Scene> | null;
    if (typeof scene !== 'object' || scene === null || !Array.isArray(scene.frames)) {
      return {
        kind: 'invalid',
        diagnostics: [malformed('a scene needs a `frames` array')],
      };
    }

    this.#dirty = false;
    return { kind: 'applied', scene: scene as Scene };
  }

  reset(scene: Scene): void {
    this.#dirty = false;
    this.#text = serialize(scene);
    this.#diagnostics = [];
  }
}

function malformed(message: string): Diagnostic {
  return {
    code: { code: 'malformed-json' },
    message,
    path: '',
    severity: 'error',
  };
}
