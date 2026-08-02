/**
 * The manifest, addressed by what the author has selected.
 *
 * The right rail is a **projection of the selection over the manifest**, not a
 * hand-authored panel per element type. A field added to the schema appears in
 * the rail because it appears in the manifest — which is the same reason the
 * coverage check exists, seen from the other end.
 */

import { parsePointer } from '../pointer';
import { MANIFEST } from './manifest.gen';
import type { ManifestEntry } from './types';

/** The token a manifest path uses for "every element". */
const WILDCARD = '*';

/**
 * Concrete entries for a selection, with every `*` bound.
 *
 * An entry belongs to a selected path when the two agree token for token as far
 * as the selection goes, counting `*` as agreeing with anything. Selecting
 * `/frames/2/device` yields `/frames/2/device/scale`, `/frames/2/device/pose`
 * and the rest of that device's inventory, in group and order.
 *
 * Entries whose remaining `*` cannot be bound — the selection stops above an
 * array, as `/frames/2/background` does above `/stops/​*​/color` — are returned
 * with the wildcard still in place. The control that owns a list is the one
 * that knows how many rows it has; the manifest only says the list is editable.
 */
export function resolveManifest(
  selection: ReadonlySet<string>,
  manifest: readonly ManifestEntry[] = MANIFEST,
): ManifestEntry[] {
  const selected = [...selection].map(parsePointer);

  return manifest
    .flatMap((entry) => {
      const template = parsePointer(entry.path);
      const bound = selected
        .filter((path) => covers(template, path))
        .map((path) => bind(entry, template, path));
      return bound;
    })
    .sort(byGroupThenOrder);
}

/**
 * Whether an entry's template lies under a selected path.
 *
 * The selection is the prefix: it names an element, and the entry names
 * something inside it. A template shorter than the selection cannot be inside
 * it — `/frames/2/device/scale` does not belong to a selection of
 * `/frames/2/device/scale/precision`, which is not a thing anyway.
 */
function covers(template: readonly string[], selected: readonly string[]): boolean {
  if (template.length <= selected.length) {
    return false;
  }
  return selected.every((token, at) => template[at] === WILDCARD || template[at] === token);
}

/** The entry with each `*` replaced by the token the selection put there. */
function bind(
  entry: ManifestEntry,
  template: readonly string[],
  selected: readonly string[],
): ManifestEntry {
  const bound = template.map((token, at) =>
    token === WILDCARD ? (selected[at] ?? WILDCARD) : token,
  );

  return { ...entry, path: bound.map((token) => `/${escapeToken(token)}`).join('') };
}

/** Panels in a stable order, controls within a panel in the order hints gave. */
function byGroupThenOrder(left: ManifestEntry, right: ManifestEntry): number {
  return (
    left.group.localeCompare(right.group) ||
    left.order - right.order ||
    left.path.localeCompare(right.path)
  );
}

function escapeToken(token: string): string {
  return token.replaceAll('~', '~0').replaceAll('/', '~1');
}
