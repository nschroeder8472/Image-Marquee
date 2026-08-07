/**
 * Theming the set from the screenshot it sells (§12, Phase 7).
 *
 * The colours are read in the renderer — `analyze` counts the pixels, and the
 * domain's `palette` policy decides which of them is `bg` and which can carry
 * a caption. Nothing here picks a colour; this is the surface that proposes
 * them and, on acceptance, writes them.
 *
 * The write is one command, so accepting a palette is one undo. Locked entries
 * are skipped and named, exactly as the bulk operations already do — §8.5's
 * locks apply to a palette as much as to a caption.
 */

import type { PaletteSuggestion, RenderSession } from '../render';
import type { BulkResult, EditModel } from './types';

/** Where `theme.palette` lives, and the four entries §7's example names. */
const PALETTE = '/theme/palette';
const SLOTS = ['bg', 'text', 'accent', 'muted'] as const;

export type PaletteSlotName = (typeof SLOTS)[number];

export interface PaletteAction {
  /**
   * A palette proposed from one screenshot. Rejects where the asset has not
   * been uploaded — this build never fetches, so the honest answer is to say
   * the bytes are not here.
   */
  suggest(assetPath: string): Promise<PaletteSuggestion>;
  /** Writes the four entries as one undoable command. */
  commit(suggestion: PaletteSuggestion): BulkResult;
}

export function createPaletteAction(
  session: RenderSession,
  edit: EditModel,
): PaletteAction {
  return {
    suggest(assetPath) {
      return session.suggestPalette(assetPath);
    },

    commit(suggestion) {
      const written: string[] = [];
      const skippedLocked: string[] = [];

      for (const slot of SLOTS) {
        const path = `${PALETTE}/${slot}`;
        if (edit.isLocked(path)) {
          // A locked palette entry is one the author pinned deliberately —
          // hand-tuned against their own brand, most likely, which is exactly
          // the value an extracted palette would overwrite.
          skippedLocked.push(path);
          continue;
        }
        edit.apply({ t: 'set', path, value: suggestion[slot].color });
        written.push(path);
      }

      return { written, skippedLocked };
    },
  };
}

/**
 * The screenshot a palette is read from, by default.
 *
 * The first frame's, because that is the one the store shows first and the one
 * a set is themed around. `null` where no frame names a screenshot yet, which
 * the caller reports rather than guessing at.
 */
export function defaultSource(edit: EditModel): string | null {
  const source = edit.valueAt('/frames/0/device/source');
  return typeof source === 'string' && source.length > 0 ? source : null;
}
