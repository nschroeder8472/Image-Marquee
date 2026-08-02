/**
 * The decisions a schema cannot make.
 *
 * Widget choice, labels, panel grouping and ordering are genuinely UI and have
 * no business in the domain crate. Validity ranges and the list of legal values
 * are the other way round — they are domain facts `check_invariants` should be
 * enforcing anyway, so they come from the schema and are deliberately absent
 * here. Two sources for one range is two answers to one question.
 *
 * **Keyed by path suffix, longest match first.** `device/pose` covers
 * `/frames/*​/device/pose` *and* `/defaults/device/pose`, because they are the
 * same control on two documents; `background/angle` covers the sheet's as well
 * as every frame's. Writing each out in full would mean a schema addition
 * needing two identical rows, which is the drift this file exists to avoid.
 *
 * Nothing here is required. A field added to the schema tomorrow gets its
 * type's default widget and a label derived from its name, and appears in the
 * rail on the next regeneration. It only needs a row here if it deserves
 * better.
 */

import type { GroupId, Hint, WidgetKind } from './types';

/**
 * Which panel a path belongs to. First match wins, so `box` precedes the text
 * block that contains it.
 */
export const GROUP_RULES: readonly { readonly match: string; readonly group: GroupId }[] = [
  { match: '/box/', group: 'box' },
  { match: '/device/', group: 'device' },
  { match: '/caption/', group: 'text' },
  { match: '/subcaption/', group: 'text' },
  { match: '/overlays/', group: 'overlay' },
  { match: '/background/', group: 'background' },
  { match: '/output/', group: 'output' },
  { match: '/theme/', group: 'theme' },
];

/** Where a path matches no rule. `/frames/*​/space`, `/sheet/continuous`. */
export const DEFAULT_GROUP: GroupId = 'frame';

/**
 * Widget kinds that own everything below their path.
 *
 * An `Inset` is four numbers §8.3 calls a single 4-side control with a link
 * toggle; a `Position` is a named region *and* the free point it expands to on
 * drag (§8.2), which is one affordance rather than two. The walk stops at any
 * path hinted with one of these, and the coverage check counts the subtree as
 * covered.
 *
 * **Derived, not listed.** A hand-maintained list of terminal paths beside the
 * hints is two statements of one fact, and they drifted immediately: six paths
 * were hinted `position` while only three were listed, so the rail rendered a
 * point widget *and* separate X/Y fields writing the same two slots. Owning a
 * subtree is a property of the widget, so it is read off the widget.
 */
export const OWNS_SUBTREE: readonly WidgetKind[] = [
  'inset4',
  'position',
  'gradient-stops',
  'mesh-blobs',
  'overlay-stack',
];

/**
 * Schema leaves deliberately without a control.
 *
 * Each needs a reason, and the reason has to be that a control would be wrong
 * — not that one has not been written yet. An unlisted uncovered leaf fails the
 * coverage check, which is what makes constraint #8 enforced rather than
 * intended.
 */
export const EXCLUSIONS: readonly { readonly path: string; readonly why: string }[] = [
  {
    path: '/version',
    why: 'Changing it is a migration, not an edit. §7 makes it the one field a document may not default.',
  },
  {
    path: '/meta/locks/*',
    why: 'Written by the lock toggle on the property it names (Flow R). A rail control listing pointers would be a second, worse way to lock things.',
  },
  {
    path: '/meta/origins/*',
    why: 'Written by expansion on first touch and cleared by the revert arrow (§8.2). Nothing else may set it, or the arrow starts lying about what a value used to be.',
  },
  {
    path: '/meta/origins/*/preset',
    why: 'Inside an origin record. See `/meta/origins/*`.',
  },
  {
    path: '/meta/origins/*/token',
    why: 'Inside an origin record. See `/meta/origins/*`.',
  },
  {
    path: '/meta/origins/*/named',
    why: 'Inside an origin record. See `/meta/origins/*`.',
  },
];

/**
 * Identity, not style. Excluded from copy-style and apply-to-all (Flow S).
 *
 * Pasting a style over eight frames must not give all eight the same screenshot
 * or the same caption — that is not a style, it is the content.
 */
export const IDENTITY: readonly string[] = [
  'device/source',
  'caption/text',
  'caption/key',
  'subcaption/text',
  'subcaption/key',
];

/** Per-path overrides, keyed by path suffix. Longest match wins. */
export const HINTS: Readonly<Record<string, Hint>> = {
  // ---- device -------------------------------------------------------------
  'device/source': { kind: 'file', label: 'Source screenshot', order: 10 },
  sourceInset: { kind: 'inset4', label: 'Source inset', unit: 'px', step: 1, order: 20 },
  'device/pose': { kind: 'enum', label: 'Pose preset', order: 30 },
  'pose/rotateY': { kind: 'slider', label: 'Tilt (Y)', unit: 'deg', step: 0.5, order: 31 },
  'pose/rotateX': { kind: 'slider', label: 'Pitch (X)', unit: 'deg', step: 0.5, order: 32 },
  'pose/rotateZ': { kind: 'slider', label: 'Roll (Z)', unit: 'deg', step: 0.5, order: 33 },
  'pose/focal': { kind: 'slider', label: 'Perspective', unit: 'mm', step: 10, order: 34 },
  'device/scale': { kind: 'slider', label: 'Scale', unit: 'x', step: 0.01, order: 40 },
  'device/position': { kind: 'position', label: 'Position', unit: 'px', order: 50 },
  'device/anchor': { label: 'Anchor', order: 55 },
  'device/thickness': { kind: 'slider', label: 'Thickness', unit: 'px', step: 1, order: 60 },
  'device/bezelColor': { kind: 'color', label: 'Bezel colour', order: 70 },
  'device/bezelWidth': { kind: 'slider', label: 'Bezel width', unit: 'px', step: 1, order: 71 },
  'device/cornerRadius': { kind: 'slider', label: 'Corner radius', unit: 'px', step: 1, order: 72 },
  'bezelImage/src': { kind: 'file', label: 'Bezel image', order: 75 },
  screenInset: { kind: 'inset4', label: 'Screen inset', unit: 'px', step: 1, order: 76 },
  'glare/opacity': { kind: 'slider', label: 'Glare opacity', step: 0.01, order: 80 },
  'glare/angle': { kind: 'slider', label: 'Glare angle', unit: 'deg', step: 1, order: 81 },

  // ---- shadow (device, text and box all carry one) ------------------------
  shadow: { kind: 'enum', label: 'Shadow preset', order: 90 },
  'shadow/offset/x': { kind: 'numeric', label: 'Shadow offset X', unit: 'px', step: 1, order: 91 },
  'shadow/offset/y': { kind: 'numeric', label: 'Shadow offset Y', unit: 'px', step: 1, order: 92 },
  'shadow/blur': { kind: 'slider', label: 'Shadow blur', unit: 'px', step: 1, order: 93 },
  'shadow/spread': { kind: 'slider', label: 'Shadow spread', unit: 'px', step: 1, order: 94 },
  'shadow/opacity': { kind: 'slider', label: 'Shadow opacity', step: 0.01, order: 95 },
  'shadow/color': { kind: 'color', label: 'Shadow colour', order: 96 },
  'shadow/elevation': { kind: 'slider', label: 'Elevation', unit: 'px', step: 1, order: 97 },

  // ---- text ---------------------------------------------------------------
  text: { kind: 'text', label: 'Text', order: 10 },
  key: { kind: 'text', label: 'String key', order: 11 },
  font: { kind: 'font', label: 'Font', order: 20 },
  size: { kind: 'slider', label: 'Size', unit: 'px', step: 1, order: 30 },
  lineHeight: { kind: 'slider', label: 'Line height', unit: 'x', step: 0.01, order: 31 },
  letterSpacing: { kind: 'slider', label: 'Letter spacing', unit: 'px', step: 0.1, order: 32 },
  align: { label: 'Alignment', order: 33 },
  balance: { kind: 'toggle', label: 'Balance lines', order: 34 },
  maxLines: { kind: 'numeric', label: 'Max lines', step: 1, order: 35 },
  color: { kind: 'color', label: 'Colour', order: 40 },
  'fill/type': { kind: 'enum', label: 'Fill type', order: 41 },
  'stroke/color': { kind: 'color', label: 'Stroke colour', order: 45 },
  'stroke/width': { kind: 'slider', label: 'Stroke width', unit: 'px', step: 0.5, order: 46 },
  rotation: { kind: 'slider', label: 'Rotation', unit: 'deg', step: 0.5, order: 50 },
  opacity: { kind: 'slider', label: 'Opacity', step: 0.01, order: 51 },
  'caption/position': { kind: 'position', label: 'Position', unit: 'px', order: 60 },
  'subcaption/position': { kind: 'position', label: 'Position', unit: 'px', order: 60 },

  // ---- box ----------------------------------------------------------------
  'box/fill': { kind: 'color', label: 'Fill', order: 10 },
  'box/fillOpacity': { kind: 'slider', label: 'Fill opacity', step: 0.01, order: 11 },
  'box/radius': { kind: 'slider', label: 'Corner radius', unit: 'px', step: 1, order: 12 },
  padding: { kind: 'inset4', label: 'Padding', unit: 'px', step: 1, order: 13 },
  'box/borderWidth': { kind: 'slider', label: 'Border width', unit: 'px', step: 0.5, order: 14 },
  'box/borderColor': { kind: 'color', label: 'Border colour', order: 15 },
  'box/fit': { label: 'Fit', order: 16 },

  // ---- background ---------------------------------------------------------
  'background/type': { kind: 'enum', label: 'Background type', order: 10 },
  'background/color': { kind: 'color', label: 'Colour', order: 11 },
  'background/angle': { kind: 'slider', label: 'Angle', unit: 'deg', step: 1, order: 12 },
  'background/from': { kind: 'slider', label: 'Sweep from', unit: 'deg', step: 1, order: 13 },
  'background/at': { kind: 'position', label: 'Centre', order: 14 },
  'background/r': { kind: 'slider', label: 'Radius', unit: 'px', step: 1, order: 15 },
  'background/base': { kind: 'color', label: 'Base colour', order: 16 },
  'background/src': { kind: 'file', label: 'Image', order: 20 },
  'background/fit': { label: 'Fit', order: 21 },
  'background/pan': { kind: 'position', label: 'Pan', order: 22 },
  'background/zoom': { kind: 'slider', label: 'Zoom', unit: 'x', step: 0.01, order: 23 },
  'background/blur': { kind: 'slider', label: 'Blur', unit: 'px', step: 1, order: 24 },
  'background/brightness': { kind: 'slider', label: 'Brightness', step: 0.01, order: 25 },
  'background/saturation': { kind: 'slider', label: 'Saturation', step: 0.01, order: 26 },
  'background/kind': { kind: 'enum', label: 'Pattern', order: 30 },
  'background/spacing': { kind: 'slider', label: 'Spacing', unit: 'px', step: 1, order: 31 },
  'background/thickness': { kind: 'slider', label: 'Line thickness', unit: 'px', step: 0.5, order: 32 },
  'background/seed': { kind: 'numeric', label: 'Seed', step: 1, order: 40 },
  'stops/*/at': { kind: 'slider', label: 'Stop position', step: 0.01, order: 50 },
  'stops/*/color': { kind: 'color', label: 'Stop colour', order: 51 },
  'blobs/*/at': { kind: 'position', label: 'Blob centre', order: 60 },
  'blobs/*/color': { kind: 'color', label: 'Blob colour', order: 61 },
  'blobs/*/r': { kind: 'slider', label: 'Blob radius', unit: 'px', step: 1, order: 62 },

  // ---- overlays -----------------------------------------------------------
  'overlays/*/type': { kind: 'enum', label: 'Overlay', order: 10 },
  'overlays/*/opacity': { kind: 'slider', label: 'Opacity', step: 0.01, order: 11 },
  'overlays/*/grain': { kind: 'slider', label: 'Grain scale', step: 0.1, order: 12 },
  'overlays/*/seed': { kind: 'numeric', label: 'Seed', step: 1, order: 13 },
  'overlays/*/intensity': { kind: 'slider', label: 'Intensity', step: 0.01, order: 14 },
  'overlays/*/radius': { kind: 'slider', label: 'Radius', step: 0.01, order: 15 },
  'overlays/*/softness': { kind: 'slider', label: 'Softness', step: 0.01, order: 16 },
  'overlays/*/direction': { label: 'Direction', order: 17 },
  'overlays/*/strength': { kind: 'slider', label: 'Strength', step: 0.01, order: 18 },
  'overlays/*/sigma': { kind: 'slider', label: 'Blur radius', unit: 'px', step: 0.5, order: 19 },

  // ---- frame and layout ---------------------------------------------------
  layout: { kind: 'enum', label: 'Layout preset', order: 5 },
  captionAt: { kind: 'position', label: 'Caption at', order: 6 },
  subcaptionAt: { kind: 'position', label: 'Subcaption at', order: 7 },
  deviceAt: { kind: 'position', label: 'Device at', order: 8 },
  margins: { kind: 'inset4', label: 'Margins', unit: 'px', step: 1, order: 9 },
  standalone: { kind: 'toggle', label: 'Standalone frame', order: 90 },
  space: { label: 'Coordinate space', order: 91 },
  '/sheet/continuous': { kind: 'toggle', label: 'Continuous sheet', order: 1 },

  // ---- globals ------------------------------------------------------------
  '/meta/name': { kind: 'text', label: 'Project name', order: 1 },
  '/meta/locale': { kind: 'text', label: 'Locale', order: 2 },
  '/output/devices/*': { kind: 'enum', label: 'Device class', order: 10 },
  '/output/locales/*': { kind: 'text', label: 'Locale', order: 11 },
  '/output/format': { label: 'Format', order: 12 },
  '/output/naming': { label: 'File naming', order: 13 },
  '/theme/palette/*': { kind: 'color', label: 'Palette colour', order: 20 },
  '/theme/fonts/*/family': { kind: 'font', label: 'Family', order: 21 },
  '/theme/fonts/*/weight': { kind: 'numeric', label: 'Weight', step: 100, order: 22 },
  '/theme/fonts/*/italic': { kind: 'toggle', label: 'Italic', order: 23 },
  '/theme/fallbacks/*': { kind: 'font', label: 'Fallback family', order: 24 },
};
