/**
 * What a control is, in the terms the rail renders.
 *
 * Hand-written and shared by both halves of the manifest: `manifest.gen.ts`
 * holds only data, and `hints.ts` holds only the decisions a schema cannot
 * make. Keeping the types here is what lets the generated file be regenerated
 * without a hand edit ever landing in it.
 */

/**
 * The primitives the inspector implements.
 *
 * The first eight cover a type each; the last five own a subtree that has no
 * meaning split apart — four inset numbers are one padding control, and a
 * gradient's stops are a list you drag, not a table of numbers.
 */
export type WidgetKind =
  | 'slider'
  | 'numeric'
  | 'toggle'
  | 'enum'
  | 'text'
  | 'color'
  | 'font'
  | 'file'
  | 'inset4'
  | 'position'
  | 'shadow'
  | 'gradient-stops'
  | 'mesh-blobs'
  | 'overlay-stack';

/** Which panel of the rail a control belongs to. Follows §8.3's headings. */
export type GroupId =
  | 'device'
  | 'text'
  | 'box'
  | 'background'
  | 'overlay'
  | 'frame'
  | 'output'
  | 'theme';

/**
 * A value's semantic form, where it has one (§8.2).
 *
 * Read from the schema type rather than the path: `ColorRef` means the same
 * thing wherever it appears, so a path-keyed table would need a row per slot —
 * and would drift from the schema the first time a new slot used one.
 */
export type SemanticKind = 'preset' | 'token' | 'named-region' | 'auto';

export type Unit = 'px' | 'deg' | 'x' | '%' | 'mm' | 'ms';

/** One editable slot, as a JSON Pointer template with `*` for every element. */
export interface ManifestEntry {
  /** e.g. `/frames/*​/device/pose`. `*` binds to an index or a map key. */
  readonly path: string;
  readonly kind: WidgetKind;
  readonly label: string;
  readonly group: GroupId;
  readonly order: number;
  /** Bounds come from the schema; the step is a UI decision and comes from hints. */
  readonly range?: { readonly min: number; readonly max: number; readonly step: number };
  readonly choices?: readonly string[];
  readonly semantic?: SemanticKind;
  readonly unit?: Unit;
  /** Participates in copy-style and apply-to-all (Flow S). */
  readonly style?: boolean;
}

/** What a human decided about one path, over what the schema could say. */
export interface Hint {
  readonly kind?: WidgetKind;
  readonly label?: string;
  readonly group?: GroupId;
  readonly order?: number;
  readonly step?: number;
  readonly unit?: Unit;
  readonly style?: boolean;
  /**
   * Stop the walk here: this path is one control that owns everything below it.
   * The coverage check counts the whole subtree as covered.
   */
  readonly terminal?: boolean;
}
