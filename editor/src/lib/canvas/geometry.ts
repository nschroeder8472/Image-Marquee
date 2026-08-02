/**
 * Hit-testing, snapping and the frame↔sheet transform.
 *
 * Plain functions over rectangles the renderer published. Nothing here lays
 * anything out — `bounds` arrives from `layout`, in sheet space, and this only
 * asks which of those rectangles a point is inside and what it should line up
 * with. Working a frame's origin out here instead would be laying the sheet out
 * a second time, which is exactly the drift constraint #4 forbids.
 */

import type { Rect } from '../scene/generated';
import { frameOf } from '../pointer';

export interface Point {
  x: number;
  y: number;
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
export function hitTest(bounds: Readonly<Record<string, Rect>>, at: Point): string | null {
  let found: string | null = null;
  let smallest = Infinity;

  for (const [path, rect] of Object.entries(bounds)) {
    if (isFrame(path) || !contains(rect, at)) {
      continue;
    }
    const area = rect.w * rect.h;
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
