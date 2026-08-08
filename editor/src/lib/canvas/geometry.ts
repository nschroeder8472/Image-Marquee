/**
 * Hit-testing, snapping and the frame↔sheet transform.
 *
 * Plain functions over the shapes the renderer published. Nothing here lays
 * anything out — `bounds` and `outlines` arrive from `layout`, in sheet space,
 * and this only asks which of those shapes a point is inside and what it should
 * line up with. Working a frame's origin out here instead would be laying the
 * sheet out a second time, which is exactly the drift constraint #4 forbids.
 *
 * Selection is in corners and snapping is in rectangles, on purpose: a turned
 * element has no axis-aligned edges for a guide to line up with, and §8.4's
 * guides are horizontal and vertical lines.
 */

import type { Quad, Rect } from '../scene/generated';
import { frameOf } from '../pointer';

export interface Point {
  x: number;
  y: number;
}

/**
 * The four corners of anything selectable, clockwise from its own top-left.
 *
 * Everything on this side works in corners rather than in rectangles, because
 * a posed device is not a rectangle and never was — `cornersOf` makes the
 * unturned case take the identical path rather than a branch beside it.
 */
export type Corners = Quad;

export function cornersOf(rect: Rect): Corners {
  return [
    { x: rect.x, y: rect.y },
    { x: right(rect), y: rect.y },
    { x: right(rect), y: bottom(rect) },
    { x: rect.x, y: bottom(rect) },
  ];
}

/**
 * The shape a path presents to the pointer: its published corners where the
 * renderer sent some, its rect's own otherwise.
 *
 * The rect is always there and always the box around the same shape, so the
 * fallback is a narrowing rather than a guess.
 */
export function shapeOf(
  path: string,
  bounds: Readonly<Record<string, Rect>>,
  outlines: Readonly<Record<string, Quad>>,
): Corners | undefined {
  const corners = outlines[path];
  if (corners) {
    return corners;
  }
  const rect = bounds[path];
  return rect && cornersOf(rect);
}

/**
 * Whether a point is inside a convex quad.
 *
 * Same-side-of-every-edge, which needs no winding assumption: a device turned
 * past 90° projects to a quad wound the other way, and a test that assumed one
 * direction would stop selecting exactly when the device turns away.
 *
 * A shape that produced no side at all is **degenerate**, and nothing is inside
 * it. That is not a defensive flourish: a `scale` of zero is out of range and
 * only warns, so the renderer publishes four identical corners for it — and a
 * collapsed quad is on every side of every point at once. Answering `true`
 * there would hand it the whole sheet, and with an area of zero it would then
 * win every click ahead of every real element.
 */
export function containsPoint(shape: Corners, at: Point): boolean {
  let negative = false;
  let positive = false;

  for (const [from, to] of edges(shape)) {
    const side = (to.x - from.x) * (at.y - from.y) - (to.y - from.y) * (at.x - from.x);

    negative ||= side < 0;
    positive ||= side > 0;
    if (negative && positive) {
      return false;
    }
  }

  // A point on an edge still counts as inside: that edge contributes nothing,
  // and the others agree on a sign.
  return negative || positive;
}

/** The four sides, in order. Spelled out so no index can be out of range. */
function edges(shape: Corners): [Point, Point][] {
  const [topLeft, topRight, bottomRight, bottomLeft] = shape;
  return [
    [topLeft, topRight],
    [topRight, bottomRight],
    [bottomRight, bottomLeft],
    [bottomLeft, topLeft],
  ];
}

/** The shoelace area — the shape's own, not that of the box around it. */
export function areaOf(shape: Corners): number {
  const total = edges(shape).reduce(
    (running, [from, to]) => running + from.x * to.y - to.x * from.y,
    0,
  );

  return Math.abs(total) / 2;
}

export function centroid(shape: Corners): Point {
  const sum = shape.reduce((total, corner) => ({ x: total.x + corner.x, y: total.y + corner.y }));
  return { x: sum.x / shape.length, y: sum.y / shape.length };
}

export type HandleKind = 'move' | 'scale-corner' | 'resize-edge' | 'rotate' | 'tilt-gizmo';

export type SnapTarget = 'frame-center' | 'thirds' | 'safe-area' | 'peer';

export interface SnapConfig {
  enabled: boolean;
  thresholdPx: number;
  targets: readonly SnapTarget[];
}

export interface Guide {
  from: Point;
  to: Point;
  kind: 'center' | 'edge' | 'thirds' | 'safe';
}

export const DEFAULT_SNAP: SnapConfig = {
  enabled: true,
  thresholdPx: 8,
  targets: ['frame-center', 'thirds', 'safe-area', 'peer'],
};

export function right(rect: Rect): number {
  return rect.x + rect.w;
}

export function bottom(rect: Rect): number {
  return rect.y + rect.h;
}

export function contains(rect: Rect, at: Point): boolean {
  return at.x >= rect.x && at.x <= right(rect) && at.y >= rect.y && at.y <= bottom(rect);
}

export function intersects(a: Rect, b: Rect): boolean {
  return !(right(a) < b.x || right(b) < a.x || bottom(a) < b.y || bottom(b) < a.y);
}

/**
 * The topmost element under a point.
 *
 * "Topmost" is the smallest rectangle containing it, not paint order — the
 * caption inside a device should win over the device, and the box behind a
 * caption should lose to the caption. Frames are excluded: a frame is what
 * everything else sits in, so it would swallow every click.
 */
export function hitTest(
  bounds: Readonly<Record<string, Rect>>,
  outlines: Readonly<Record<string, Quad>>,
  at: Point,
): string | null {
  let found: string | null = null;
  let smallest = Infinity;

  for (const [path, rect] of Object.entries(bounds)) {
    const shape = outlines[path] ?? cornersOf(rect);
    if (isFrame(path) || !containsPoint(shape, at)) {
      continue;
    }
    // The shape's own area, not that of the box around it: a device turned far
    // enough has a bounding box larger than the frame's, and area is what
    // decides which of two overlapping elements a click belongs to.
    const area = areaOf(shape);
    if (area < smallest) {
      smallest = area;
      found = path;
    }
  }

  return found;
}

/** Every element a rubber band touches. Frames excluded, for the same reason. */
export function hitTestRegion(bounds: Readonly<Record<string, Rect>>, band: Rect): string[] {
  return Object.entries(bounds)
    .filter(([path, rect]) => !isFrame(path) && intersects(rect, band))
    .map(([path]) => path)
    .sort();
}

/** Whether a bounds key is a frame rather than something inside one. */
export function isFrame(path: string): boolean {
  return /^\/frames\/(0|[1-9][0-9]*)$/.test(path);
}

/**
 * One candidate position, snapped.
 *
 * Each axis is decided on its own — a rectangle can be centred horizontally
 * while its top edge lines up with a peer's, and forcing one decision for both
 * would make the second alignment unreachable.
 */
export interface Snapped {
  at: Point;
  guides: Guide[];
}

export function snap(
  candidate: Rect,
  path: string,
  bounds: Readonly<Record<string, Rect>>,
  config: SnapConfig,
): Snapped {
  if (!config.enabled) {
    return { at: { x: candidate.x, y: candidate.y }, guides: [] };
  }

  const frame = frameRectFor(path, bounds);
  const vertical = linesFor('x', frame, path, bounds, config);
  const horizontal = linesFor('y', frame, path, bounds, config);

  const x = nearest(candidate.x, candidate.w, vertical, config.thresholdPx);
  const y = nearest(candidate.y, candidate.h, horizontal, config.thresholdPx);

  const guides: Guide[] = [];
  if (x) {
    guides.push({ from: { x: x.at, y: candidate.y - 40 }, to: { x: x.at, y: bottom(candidate) + 40 }, kind: x.kind });
  }
  if (y) {
    guides.push({ from: { x: candidate.x - 40, y: y.at }, to: { x: right(candidate) + 40, y: y.at }, kind: y.kind });
  }

  return { at: { x: x?.origin ?? candidate.x, y: y?.origin ?? candidate.y }, guides };
}

/** The frame a path belongs to, as a rectangle. */
export function frameRectFor(
  path: string,
  bounds: Readonly<Record<string, Rect>>,
): Rect | undefined {
  const frame = frameOf(path);
  return frame === undefined ? undefined : bounds[`/frames/${frame}`];
}

interface Line {
  at: number;
  kind: Guide['kind'];
}

/**
 * Every line a candidate could align to on one axis.
 *
 * Peer edges come from `bounds`, which is published for the whole sheet — so
 * lining up with an element in an adjacent frame costs nothing extra. That is
 * why §8.4's cross-frame snapping needed no second query.
 */
function linesFor(
  axis: 'x' | 'y',
  frame: Rect | undefined,
  path: string,
  bounds: Readonly<Record<string, Rect>>,
  config: SnapConfig,
): Line[] {
  const lines: Line[] = [];
  const start = axis === 'x' ? (rect: Rect) => rect.x : (rect: Rect) => rect.y;
  const size = axis === 'x' ? (rect: Rect) => rect.w : (rect: Rect) => rect.h;

  if (frame) {
    const from = start(frame);
    const span = size(frame);
    if (config.targets.includes('frame-center')) {
      lines.push({ at: from + span / 2, kind: 'center' });
    }
    if (config.targets.includes('thirds')) {
      lines.push({ at: from + span / 3, kind: 'thirds' }, { at: from + (span * 2) / 3, kind: 'thirds' });
    }
    if (config.targets.includes('safe-area')) {
      const inset = span * SAFE_AREA;
      lines.push({ at: from + inset, kind: 'safe' }, { at: from + span - inset, kind: 'safe' });
    }
  }

  if (config.targets.includes('peer')) {
    for (const [other, rect] of Object.entries(bounds)) {
      if (other === path || isFrame(other) || covers(other, path) || covers(path, other)) {
        continue;
      }
      lines.push(
        { at: start(rect), kind: 'edge' },
        { at: start(rect) + size(rect) / 2, kind: 'center' },
        { at: start(rect) + size(rect), kind: 'edge' },
      );
    }
  }

  return lines;
}

/** The §5.5 safe inset, as a fraction of the frame. */
const SAFE_AREA = 0.05;

/**
 * A handle's anchor: where it sits, and which way is away from the shape.
 *
 * The direction is what keeps a handle the same size and standoff on screen at
 * any zoom — the overlay offsets along it in client pixels. Returning a position
 * already offset in sheet space would make the gap grow with the zoom, and
 * returning client pixels would put the frame↔sheet transform inside a function
 * that is otherwise pure.
 */
export interface Anchor {
  readonly at: Point;
  readonly out: Point;
}

export interface HandleAnchors {
  readonly scale: Anchor;
  readonly rotate: Anchor;
  readonly tilt: Anchor;
}

/**
 * Where the three handles sit on a shape.
 *
 * Indices, not screen positions: corner 2 is the same physical corner of the
 * device at every angle, so the scale grip does not hop to a different corner
 * as it turns. Rotate rides the top edge and tilt the bottom, both the element's
 * own — which is the gesture a physical mockup would make.
 */
export function handleAnchors(shape: Corners): HandleAnchors {
  const [topLeft, topRight, bottomRight, bottomLeft] = shape;
  const middle = centroid(shape);

  return {
    scale: { at: bottomRight, out: away(middle, bottomRight) },
    rotate: anchorOn(topLeft, topRight, middle),
    tilt: anchorOn(bottomLeft, bottomRight, middle),
  };
}

/** The midpoint of one edge, pointing away from the shape's middle. */
function anchorOn(from: Point, to: Point, middle: Point): Anchor {
  const at = { x: (from.x + to.x) / 2, y: (from.y + to.y) / 2 };
  return { at, out: away(middle, at) };
}

/** A unit vector from the middle outwards. Zero-length collapses to straight up. */
function away(middle: Point, at: Point): Point {
  const dx = at.x - middle.x;
  const dy = at.y - middle.y;
  const length = Math.hypot(dx, dy);
  return length > 0 ? { x: dx / length, y: dy / length } : { x: 0, y: -1 };
}

function covers(ancestor: string, descendant: string): boolean {
  return descendant === ancestor || descendant.startsWith(`${ancestor}/`);
}

/**
 * The closest line to any of the candidate's own three positions — its leading
 * edge, its centre, its trailing edge — within the threshold.
 *
 * Returns where the *origin* has to move to, so the caller never has to work
 * out which of the three matched.
 */
function nearest(
  origin: number,
  span: number,
  lines: readonly Line[],
  threshold: number,
): { origin: number; at: number; kind: Guide['kind'] } | undefined {
  let best: { origin: number; at: number; kind: Guide['kind']; distance: number } | undefined;

  for (const line of lines) {
    for (const offset of [0, span / 2, span]) {
      const distance = Math.abs(origin + offset - line.at);
      if (distance <= threshold && (!best || distance < best.distance)) {
        best = { origin: line.at - offset, at: line.at, kind: line.kind, distance };
      }
    }
  }

  return best && { origin: best.origin, at: best.at, kind: best.kind };
}
