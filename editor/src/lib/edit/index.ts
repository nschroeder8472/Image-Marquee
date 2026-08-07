/**
 * The Edit Model: the single funnel every mutation passes through.
 */

export { createEditModel } from './model';
export type { EditModelParts } from './model';
export { createPaletteAction, defaultSource } from './palette';
export type { PaletteAction, PaletteSlotName } from './palette';
export { isRejected } from './types';
export type {
  BulkResult,
  Command,
  DragSession,
  EditIntent,
  EditModel,
  EditState,
  InvalidationReason,
  Rejected,
  SelectMode,
  StyleClip,
  Write,
} from './types';
