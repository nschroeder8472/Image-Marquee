/**
 * What every control primitive is handed.
 *
 * One shape for all of them, because the rail is a projection of the selection
 * over the manifest rather than a hand-authored panel per element type — a
 * primitive that needed to know *which* property it was editing would be a
 * panel in disguise.
 *
 * The four callbacks are the drag protocol. A control the pointer drags — a
 * slider, a gizmo — calls `begin`, then `change` at whatever rate the pointer
 * moves, then `commit` or `abort`; the whole gesture becomes one command. A
 * control that changes discretely — a dropdown, a toggle, a text field on blur
 * — calls `change` alone, which is one command by itself.
 */

import type { ManifestEntry, SemanticKind } from '../manifest';

export interface ControlProps {
  readonly entry: ManifestEntry;
  /** Concrete JSON Pointer, with every `*` already bound. */
  readonly path: string;
  /** What the document holds. May be a semantic form: `"iso-left"`, `"@accent"`. */
  readonly value: unknown;
  /** What to draw. The last preview's concrete value where `value` is semantic. */
  readonly display: unknown;
  /** Set once expansion has replaced a semantic form here. Drives the revert arrow. */
  readonly origin: string | undefined;
  readonly locked: boolean;
  /**
   * Token names this slot accepts, bare. `ColorRef` takes palette tokens and
   * `FontRef` takes font tokens, so which set is the entry's business, not the
   * primitive's.
   */
  readonly tokens: readonly string[];

  begin(): void;
  change(next: unknown): void;
  commit(): void;
  abort(): void;
}

/**
 * Whether the document's own value is a semantic form the control should show
 * as such — a dropdown reading `iso-left` rather than a number.
 */
export function showsSemantic(value: unknown, semantic: SemanticKind | undefined): boolean {
  return semantic !== undefined && typeof value === 'string';
}

/**
 * The number a control should show, or `undefined` where there is none.
 *
 * **Not the range's minimum.** A slot the document leaves empty is inheriting
 * from `defaults` or resolving from a preset, and neither value is available
 * here — the cascade happens in Rust, and `computed` carries only what layout
 * worked out. Substituting the minimum puts a specific, wrong number in front
 * of the author: a flat device reading "Tilt −45°", a device rendering at 0.82
 * reading "Scale 0.2". Empty is true; a plausible number is not.
 */
export function asNumber(props: ControlProps): number | undefined {
  for (const candidate of [props.value, props.display]) {
    if (typeof candidate === 'number') {
      return candidate;
    }
  }
  return undefined;
}

/** Where an unset slider's thumb sits: mid-range, so it leans neither way. */
export function midpoint(props: ControlProps): number {
  const range = props.entry.range;
  return range ? (range.min + range.max) / 2 : 0;
}

/** The value a text-shaped control should sit at. */
export function asText(props: ControlProps): string {
  for (const candidate of [props.value, props.display]) {
    if (typeof candidate === 'string') {
      return candidate;
    }
  }
  return '';
}
