/* eslint-disable */
/**
 * GENERATED FILE — do not edit.
 *
 * Regenerate with `npm run gen:types` from `editor/`. CI runs
 * `npm run check:types` and fails on any diff.
 */

/**
 * Serialized because §8.2's write-back and the inspector's expansion-on-touch
 * both read these across the WASM boundary.
 */
export type ConcreteValue =
  | {
      number: number;
    }
  | {
      color: Rgba;
    }
  | {
      point: Point;
    }
  | {
      angles: PoseAngles;
    }
  | {
      text: string;
    };
/**
 * sRGB colour as #RGB, #RRGGBB or #RRGGBBAA.
 */
export type Rgba = string;
/**
 * An angle in degrees. Named so a bare `f32` cannot be passed where an angle
 * is meant.
 */
export type Degrees = number;
export type DeviceSide = 'left' | 'right' | 'top' | 'bottom';
export type CutoutKind = 'notch' | 'island' | 'hole';
/**
 * Identifies a device class in the catalog, e.g. `iphone-6.9`.
 */
export type DeviceId = string;
export type DiagnosticCode =
  | {
      code: 'unknown-key';
    }
  | {
      code: 'malformed-json';
    }
  | {
      code: 'invalid-value';
    }
  | {
      code: 'unsupported-version';
    }
  | {
      code: 'unknown-device';
    }
  | {
      code: 'unresolved-token';
    }
  | {
      code: 'missing-asset';
    }
  | {
      code: 'missing-string-key';
    }
  | {
      code: 'glyph-coverage';
      codepoints: string[];
    }
  | {
      code: 'dimension-mismatch';
      expected: SizePx;
      got: SizePx;
    }
  | {
      code: 'missing-store-size';
    }
  | {
      code: 'conflicting-fields';
      ignored: string;
      in_favour_of: string;
    }
  | {
      code: 'unsupported-feature';
      feature: string;
    }
  | {
      code: 'value-out-of-range';
      max: number;
      min: number;
    }
  | {
      code: 'frame-count-exceeded';
      count: number;
    }
  | {
      code: 'caption-overflow';
      lines_needed: number;
      max_lines: number;
      min_size_px: number;
    }
  | {
      code: 'patch-rejected-by-lock';
    };
/**
 * RFC 6901 JSON Pointer. Ordered so it can key a `BTreeMap` deterministically.
 */
export type JsonPointer = string;
/**
 * `Deserialize` as well as `Serialize`, unlike the rest of the diagnostic
 * types: a severity travels *back* across the WASM boundary on a contact-sheet
 * row, because the browser exports one frame per call and the host holds the
 * rows until the run ends. Nothing else here round-trips.
 */
export type Severity = 'error' | 'warning';
/**
 * Four corners, clockwise from the shape's own top-left. What a rotated device
 * or a turned caption becomes once its transform has been applied.
 *
 * Here rather than in the renderer's IR for the same reason `Rect` and `Point`
 * are: it crosses to TypeScript, so its schema is generated rather than
 * hand-written, which needs a home the schema emitter can see.
 *
 * The order is the shape's own, never the screen's — corner 0 is the same
 * physical corner at every angle, which is what lets a handle stay on the
 * corner it was placed on when a device turns past 90°.
 *
 * @minItems 4
 * @maxItems 4
 */
export type Quad = [Point, Point, Point, Point];
/**
 * Where a concrete value came from. Drives the inspector's modified dot and
 * revert arrow (§8.2).
 *
 * Externally tagged, matching [`crate::SemanticOrigin`]: several variants are
 * bare strings, so an untagged enum would resolve every one of them to the
 * first variant.
 */
export type Provenance =
  | ('literal' | 'auto' | 'cascaded')
  | {
      preset: string;
    }
  | {
      token: TokenName;
    };
/**
 * A palette or font token key. Stored **bare** — the leading `@` belongs to
 * the reference syntax, not to the name, so `theme.palette` keys and
 * `"@accent"` references share one type.
 */
export type TokenName = string;
export type Background =
  | {
      color: ColorRef;
      type: 'solid';
    }
  | {
      angle?: Degrees;
      stops: GradientStop[];
      type: 'linear-gradient';
    }
  | {
      at: Position;
      r: Dimension;
      stops: GradientStop[];
      type: 'radial-gradient';
    }
  | {
      at: Position;
      from?: Degrees;
      stops: GradientStop[];
      type: 'conic-gradient';
    }
  | {
      base: ColorRef;
      blobs: MeshBlob[];
      seed: Seed;
      type: 'mesh';
    }
  | {
      blur?: number;
      brightness?: number;
      fit?: ImageFit & string;
      pan?: Position & string;
      saturation?: number;
      src: AssetRef;
      type: 'image';
      zoom?: number;
    }
  | {
      angle?: Degrees;
      color: ColorRef;
      kind: PatternKind;
      spacing: Dimension;
      thickness: Dimension;
      type: 'pattern';
    };
export type ColorRef = Rgba;
export type Position =
  | NamedRegion
  | string
  | {
      x: Dimension;
      y: Dimension;
    };
/**
 * One of the nine named regions of a frame. Also serves as an anchor point.
 */
export type NamedRegion =
  'top-left' | 'top' | 'top-right' | 'left' | 'center' | 'right' | 'bottom-left' | 'bottom' | 'bottom-right';
export type Dimension = number | string;
/**
 * Seed for procedural noise and mesh placement. Explicit so the same document
 * produces the same pixels on every run (constraint #3).
 */
export type Seed = number;
export type ImageFit = ('cover' | 'contain') | 'panorama';
/**
 * Project-relative path to an asset. Path containment is enforced at the
 * driver boundary, not here — the domain crate has no filesystem.
 */
export type AssetRef = string;
export type PatternKind = 'dots' | 'lines' | 'grid' | 'crosshatch';
export type TextAlign = 'left' | 'center' | 'right';
export type BoxFit = 'hug' | 'fixed' | 'full-width';
/**
 * A frosted panel behind a text block: a preset name, or the values it
 * expands to.
 *
 * Same semantic/concrete pairing as [`Shadow`] and `Pose`, so §8.2's
 * expansion-on-touch is a variant swap rather than a special case — and so a
 * bundled template can say `"glass": "frosted"` instead of pinning numbers a
 * user has no way to snap back to.
 */
export type Glass = GlassPreset | GlassSpec;
export type GlassPreset = 'none' | 'frosted' | 'clear';
/**
 * A drop shadow: a preset name, or the values it expands to.
 *
 * Same semantic/concrete pairing as `Pose` and `ColorRef`, so §8.2's
 * expansion-on-touch is a variant swap rather than a special case.
 */
export type Shadow = ShadowPreset | ShadowSpec;
export type ShadowPreset = ('none' | 'soft' | 'medium' | 'hard') | 'contact';
/**
 * How glyph interiors are painted. `color` covers the common case; this is the
 * escape hatch for gradient and image-clipped type.
 */
export type TextFill =
  | {
      color: ColorRef;
      type: 'solid';
    }
  | {
      angle: Degrees;
      stops: GradientStop[];
      type: 'gradient';
    }
  | {
      src: AssetRef;
      type: 'clipped-image';
    };
export type FontRef = string | FontSpec;
/**
 * A font family name as the author wrote it, e.g. `Noto Sans`.
 */
export type FamilyName = string;
/**
 * Key into `strings/{locale}.json` for a localized caption.
 */
export type StringKey = string;
/**
 * Device orientation: a preset name, or the angles it expands to.
 */
export type Pose = PosePreset | PoseAngles;
export type PosePreset =
  'flat' | 'tilt-left' | 'tilt-right' | 'iso-left' | 'iso-right' | 'hero-crop' | 'lean-back' | 'duo-stagger';
/**
 * A mirrored copy of the device below its own baseline: a preset name, or the
 * values it expands to.
 *
 * A field on the device rather than an `Overlay`, though §12 calls it one:
 * overlays are handed a rectangle and stack over a composed *background*,
 * which happens before any element is emitted — so an overlay cannot know
 * where the device is, and a reflection is defined entirely by that.
 */
export type Reflection = ReflectionPreset | ReflectionSpec;
export type ReflectionPreset = 'none' | 'subtle' | 'mirror';
export type Layout = LayoutPreset | CustomLayout;
export type LayoutPreset = 'caption-top' | 'caption-bottom' | 'hero-crop';
/**
 * A stackable effect drawn over a composed surface (§5.4).
 */
export type Overlay =
  | {
      grain?: number;
      opacity?: number;
      seed?: Seed;
      type: 'noise';
    }
  | {
      intensity: number;
      radius: number;
      softness: number;
      type: 'vignette';
    }
  | {
      direction: ScrimDirection;
      strength: number;
      type: 'scrim';
    }
  | {
      sigma: number;
      type: 'blur';
    };
export type ScrimDirection = 'top' | 'bottom' | 'left' | 'right';
/**
 * Which coordinate space a frame's art is placed in (§5.1).
 */
export type CoordSpace = 'frame' | 'sheet';
/**
 * BCP 47 locale tag as written by the author, e.g. `en-US`.
 */
export type LocaleId = string;
/**
 * Externally tagged rather than untagged: all four forms are strings, so an
 * untagged enum would resolve every one of them to the first variant.
 */
export type SemanticOrigin =
  | 'auto'
  | {
      preset: string;
    }
  | {
      token: TokenName;
    }
  | {
      named: NamedRegion;
    };
export type OutputFormat = 'png';
export type NamingScheme = 'fastlane' | 'sequential';
/**
 * Scene schema version. Required, never defaulted — an unversioned document
 * silently adopting the current build's assumptions is the one migration
 * failure that cannot be recovered from.
 */
export type SchemaVersion = number;

/**
 * The bundle's root. A wrapper with no meaning of its own — it exists so one
 * `$defs` block covers every type that crosses to TypeScript, and the
 * interface it produces is an artifact nothing imports.
 *
 * The six beyond `Scene` are what the boundaries carry: diagnostics on every
 * call, element bounds, the true corners of the turned ones and computed values
 * on a preview, the provenance an expansion reports, and the device catalog
 * `/api/project` publishes. None is reachable from `Scene` itself, and all of
 * them are schema types — so they are generated rather than hand-written, like
 * everything else that crosses.
 */
export interface GeneratedTypes {
  bounds: Rect;
  computed: ConcreteValue;
  device: DeviceSpec;
  diagnostic: Diagnostic;
  outline: Quad;
  provenance: Provenance;
  scene: Scene;
}
export interface Rect {
  h: number;
  w: number;
  x: number;
  y: number;
}
export interface Point {
  x: number;
  y: number;
}
export interface PoseAngles {
  /**
   * Focal length in millimetres. Low is dramatic, high is near-orthographic.
   */
  focal: number;
  rotateX: Degrees;
  /**
   * §8.3's stated range. Declared here rather than in the editor's hints so
   * the slider and [`Scene::check_invariants`] cannot disagree about what a
   * legal tilt is — one bound, read by both.
   *
   * `extend`, not `range`: these are `Degrees`, and a newtype field emits a
   * `$ref`. `schemars` drops `range` there **silently** — the annotation
   * compiles, the bound never reaches the schema, and the slider is
   * unbounded with nothing to say why. `extend` writes the keywords beside
   * the reference, where a reader resolving it finds them. The three ranges
   * differ per axis, so they cannot live on `Degrees` itself.
   */
  rotateY: Degrees;
  rotateZ: Degrees;
}
/**
 * Everything the renderer needs to draw a device and everything compliance
 * needs to check one.
 */
export interface DeviceSpec {
  bezel: Bezel;
  buttons?: Button[];
  cutout?: Cutout | null;
  id: DeviceId;
  /**
   * Human-facing name, e.g. `iPhone 16 Pro Max (6.9")`.
   */
  label: string;
  /**
   * The screenshot area, in pixels.
   */
  screen: SizePx;
  /**
   * Exact dimensions the store accepts for this class. An export that does
   * not match one of these is rejected, never silently resized (§5.5).
   */
  storeSizes: SizePx[];
  /**
   * Body depth used by the §5.3 thickness extrusion.
   */
  thickness: number;
}
export interface Bezel {
  color: Rgba;
  cornerRadius: number;
  width: number;
}
export interface Button {
  length: number;
  /**
   * Distance from the top-left corner of that side, in pixels.
   */
  offset: number;
  side: DeviceSide;
}
export interface Cutout {
  cornerRadius: number;
  kind: CutoutKind;
  /**
   * Position and size within the screen area.
   */
  rect: Rect;
}
/**
 * Integer pixel dimensions. Store compliance is checked in whole pixels, so a
 * float here would invite a rounding argument at the one place §5.5 forbids it.
 */
export interface SizePx {
  h: number;
  w: number;
}
export interface Diagnostic {
  code: DiagnosticCode;
  /**
   * A command or edit that would fix it, e.g. `marquee fonts add noto-sans-jp`.
   */
  fix_hint?: string | null;
  message: string;
  /**
   * Where in the document, e.g. `/frames/3/caption`. The MCP contract (§9.2)
   * is built on these being accurate.
   */
  path: JsonPointer;
  severity: Severity;
}
export interface Scene {
  /**
   * Cascades into every frame. Same type as a frame, so `defaults` can
   * express anything a frame can.
   */
  defaults?: FrameSpec;
  frames: FrameSpec[];
  meta?: Meta;
  output?: Output;
  sheet?: SheetSpec;
  theme?: Theme;
  /**
   * Required, never defaulted. An unversioned document silently adopting
   * whatever the current build assumes is the one migration failure that
   * cannot be recovered from.
   */
  version: SchemaVersion;
}
/**
 * One type for both `defaults` and each `frames[i]`. The cascade is
 * FrameSpec-over-FrameSpec, so there is no capability gap between the two and
 * no second type to keep in sync as the schema grows.
 */
export interface FrameSpec {
  background?: Background | null;
  caption?: TextBlock | null;
  device?: DeviceElement | null;
  layout?: Layout | null;
  overlays?: Overlay[] | null;
  space?: CoordSpace | null;
  /**
   * Excluded from shared sheet-space art; carries its own background (§5.1).
   */
  standalone?: boolean | null;
  subcaption?: TextBlock | null;
}
/**
 * One stop on a gradient ramp. `at` is a 0…1 offset along the ramp.
 */
export interface GradientStop {
  at: number;
  color: ColorRef;
}
export interface MeshBlob {
  at: Position;
  color: ColorRef;
  r: Dimension;
}
export interface TextBlock {
  align?: TextAlign | null;
  /**
   * Prefer visually balanced line breaks over greedy fill.
   */
  balance?: boolean | null;
  /**
   * The container behind the text — how you get "text in a red box" (§8.3).
   */
  box?: BoxSpec | null;
  color?: ColorRef | null;
  fill?: TextFill | null;
  font?: FontRef | null;
  /**
   * Lookup into `strings/{locale}.json` (§11).
   */
  key?: StringKey | null;
  letterSpacing?: number | null;
  lineHeight?: number | null;
  maxLines?: number | null;
  opacity?: number | null;
  position?: Position | null;
  rotation?: Degrees | null;
  shadow?: Shadow | null;
  /**
   * `Dimension::Auto` here is the §6.5 autoFit case — layout computes it.
   */
  size?: Dimension | null;
  stroke?: Stroke | null;
  /**
   * Literal text. When `key` is also set the localized lookup wins, and
   * resolution reports a `ConflictingFields` warning rather than discarding
   * authored content silently.
   */
  text?: string | null;
}
export interface BoxSpec {
  borderColor?: ColorRef | null;
  borderWidth?: Dimension | null;
  fill?: ColorRef | null;
  fillOpacity?: number | null;
  fit?: BoxFit | null;
  /**
   * Frosts whatever is drawn behind the box (§12, Phase 7).
   */
  glass?: Glass | null;
  padding?: Inset | null;
  radius?: Dimension | null;
  shadow?: Shadow | null;
}
/**
 * What glass adds to a box that already has a fill, a radius and a border.
 *
 * No tint field: `BoxSpec::fill` and `fill_opacity` already composite over the
 * blurred backdrop, and a second colour painting the same pixels would be two
 * controls for one outcome — with §2.4 obliging the inspector to show both.
 */
export interface GlassSpec {
  /**
   * Backdrop blur radius, in device pixels.
   */
  blur: number;
  /**
   * Brightness of the inner top edge — the highlight that makes a panel read
   * as a pane of glass rather than a hole cut in the art.
   */
  rim: number;
}
/**
 * Four-sided inset in pixels: margins, padding, source trim.
 */
export interface Inset {
  bottom?: number;
  left?: number;
  right?: number;
  top?: number;
}
export interface ShadowSpec {
  blur: number;
  color: ColorRef;
  /**
   * Height above the surface, in the same units as `thickness`. Drives the
   * contact shadow's falloff.
   */
  elevation?: number;
  offset: Point;
  opacity: number;
  spread?: number;
}
export interface FontSpec {
  family: FamilyName;
  italic?: boolean;
  weight?: number;
}
export interface Stroke {
  color: ColorRef;
  width: number;
}
export interface DeviceElement {
  anchor?: NamedRegion | null;
  bezelColor?: ColorRef | null;
  /**
   * Photoreal escape hatch (§5.2): a bezel image instead of the procedural
   * mockup.
   */
  bezelImage?: BezelImage | null;
  bezelWidth?: Dimension | null;
  cornerRadius?: Dimension | null;
  glare?: Glare | null;
  pose?: Pose | null;
  position?: Position | null;
  /**
   * The device mirrored below its own baseline (§12, Phase 7).
   */
  reflection?: Reflection | null;
  /**
   * §8.3's stated range, single-sourced here for the same reason as the
   * pose angles: the inspector's slider reads it out of the schema.
   */
  scale?: number | null;
  shadow?: Shadow | null;
  /**
   * The screenshot. The one field in the whole schema with no default (§7).
   */
  source?: AssetRef | null;
  /**
   * Trim applied to the source before it is placed — status bars, chrome.
   */
  sourceInset?: Inset | null;
  thickness?: Dimension | null;
}
export interface BezelImage {
  /**
   * Where the screen sits inside the bezel artwork.
   */
  screenInset: Inset;
  src: AssetRef;
}
export interface Glare {
  angle: Degrees;
  opacity: number;
}
export interface ReflectionSpec {
  /**
   * Space between the device's baseline and the reflection. Absent is flush.
   */
  gap?: Dimension | null;
  /**
   * How far the fade runs, as a fraction of the device's own height.
   */
  length: number;
  /**
   * Opacity where the reflection meets the device, 0–1. It fades from here.
   */
  strength: number;
}
export interface CustomLayout {
  captionAt: Position;
  deviceAt: Position;
  margins?: Inset;
  subcaptionAt: Position;
}
/**
 * Descriptive and editor metadata — everything *about* the document rather
 * than content.
 */
export interface Meta {
  locale?: LocaleId | null;
  /**
   * Properties the author pinned. Survive template swaps, apply-to-all and
   * AI regeneration (§8.5).
   */
  locks?: JsonPointer[];
  name?: string | null;
  /**
   * What a concrete value replaced when a human first touched it. Drives
   * §8.2's modified dot and revert arrow — expansion is lossy, so the origin
   * is recorded rather than recomputed.
   */
  origins?: {
    [k: string]: SemanticOrigin;
  };
}
export interface Output {
  /**
   * Empty is parseable but not renderable — `check_invariants` reports it
   * rather than failing the parse.
   */
  devices?: DeviceId[];
  format?: OutputFormat & string;
  /**
   * One export run produces every locale × device combination (§11).
   */
  locales?: LocaleId[];
  naming?: NamingScheme & string;
}
export interface SheetSpec {
  background?: Background | null;
  /**
   * Whether sheet-space art spans frame boundaries — the panorama switch.
   */
  continuous?: boolean;
  /**
   * Sibling of `background`, matching `FrameSpec`. Overlays sit over a
   * composed surface, so they survive a change of fill type.
   */
  overlays?: Overlay[] | null;
}
export interface Theme {
  /**
   * Explicitly ordered and honoured as given. Never `fontdb` iteration order
   * (§6.3).
   */
  fallbacks?: FamilyName[];
  fonts?: {
    [k: string]: FontSpec;
  };
  /**
   * `BTreeMap`, never `HashMap` — iteration order feeds serialization, and
   * `HashMap`'s is randomized per process (constraint #3).
   */
  palette?: {
    [k: string]: Rgba;
  };
}
