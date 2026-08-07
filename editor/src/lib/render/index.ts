/**
 * The worker and everything that crosses into it.
 */

export { createRenderSession } from './session';
export type {
  AppliedTemplate,
  Expanded,
  ExportAllRequest,
  ExportProgress,
  ExportSummary,
  HostError,
  PreviewMeta,
  RenderSession,
  SurfaceBinding,
  WorkerLike,
} from './session';
export type {
  ContactEntry,
  ExportRequest,
  FromWorker,
  PaletteSlot,
  PaletteSuggestion,
  PreviewRequest,
  SlotSource,
  TemplateInfo,
  ToWorker,
} from './protocol';
export { collectUploads, createExportPool } from './pool';
export type {
  AssetUpload,
  ExportPool,
  ExportPoolOptions,
  ExportResult,
  ExportTarget,
} from './pool';
