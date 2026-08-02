/**
 * The control inventory: what is editable, and what widget each slot gets.
 *
 * Half generated from `Scene::json_schema()` and half hand-decided, joined at
 * build time. Everything the rail renders comes from here — and so does the
 * Edit Model's idea of which paths are style and which are semantic.
 *
 * **Above the surfaces that read it, not inside one.** L2 lists the Control
 * Manifest and the Inspector Panel as two components; sharing a directory made
 * the application layer look like it was importing from presentation, when what
 * it imports is a generated data table about the schema. Two consumers, so it
 * sits above both.
 */

export { MANIFEST, EXCLUSIONS } from './manifest.gen';
export { resolveManifest } from './resolve';
export type { GroupId, Hint, ManifestEntry, SemanticKind, Unit, WidgetKind } from './types';
