/**
 * Direct manipulation: what a handle drags, and what it writes.
 *
 * Every gesture here opens a `DragSession` on the Edit Model, so a drag on the
 * canvas and a drag on the rail are the same command through the same funnel.
 * That is what makes §8.4's "the same edit by gizmo and by numeric field
 * produces identical JSON" structural rather than something to test for.
 *
 * The tilt gizmo is the reason handles write *objects* rather than leaves: it
 * moves `rotateY` and `rotateX` together, and dragging the `pose` slot itself
 * makes that one command instead of two — and gets §8.2's expansion for free,
 * because `pose` is where the preset lives.
 */

import type { DragSession, EditModel } from '../edit';
import { isRejected } from '../edit';
import type { Quad, Rect } from '../scene/generated';
import {
  DEFAULT_SNAP,
  centroid,
  cornersOf,
  hitTest,
  hitTestRegion,
  shapeOf,
  snap,
  type Guide,
  type HandleKind,
  type Point,
  type SnapConfig,
} from './geometry';

/** What a handle writes, and how a pointer delta turns into a value. */
interface Binding {
  /** The slot the gesture opens on. */
  path: string;
  /**
   * `centre` is the shape's own middle, not the middle of the box around it —
   * a turned device's bounding box has a different centre, and a rotation about
   * it would swing the device instead of spinning it.
   */
  apply(from: Rect, centre: Point, delta: Point, start: Point, at: Point, opening: unknown): unknown;
}

export interface CanvasInteraction {
  setBounds(bounds: Readonly<Record<string, Rect>>): void;
  readonly bounds: Readonly<Record<string, Rect>>;

  /** The corners of whatever is turned. Sparse; everything else uses its rect. */
  setOutlines(outlines: Readonly<Record<string, Quad>>): void;
  readonly outlines: Readonly<Record<string, Quad>>;

  hitTest(at: Point): string | null;
  hitTestRegion(band: Rect): string[];

  /** Opens a gesture. `false` where the handle has nothing to write here. */
  beginHandleDrag(handle: HandleKind, path: string, at: Point): boolean;
  dragTo(at: Point): void;
  endDrag(): void;
  cancelDrag(): void;

  /** Arrow-key movement. One command each — discrete, so not a gesture. */
  nudge(paths: readonly string[], dx: number, dy: number): void;

  setSnapConfig(config: SnapConfig): void;
  readonly guides: readonly Guide[];
}

export function createCanvasInteraction(edit: EditModel): CanvasInteraction {
  return new BoundsCanvasInteraction(edit);
}

class BoundsCanvasInteraction implements CanvasInteraction {
  #bounds: Readonly<Record<string, Rect>> = {};
  #outlines: Readonly<Record<string, Quad>> = {};
  #snap: SnapConfig = DEFAULT_SNAP;
  #guides: Guide[] = [];
  #live:
    | {
        session: DragSession;
        binding: Binding;
        from: Rect;
        centre: Point;
        start: Point;
        opening: unknown;
        moved: boolean;
      }
    | undefined;

  constructor(private readonly edit: EditModel) {}

  get bounds(): Readonly<Record<string, Rect>> {
    return this.#bounds;
  }

  get outlines(): Readonly<Record<string, Quad>> {
    return this.#outlines;
  }

  get guides(): readonly Guide[] {
    return this.#guides;
  }

  setBounds(bounds: Readonly<Record<string, Rect>>): void {
    this.#bounds = bounds;
  }

  setOutlines(outlines: Readonly<Record<string, Quad>>): void {
    this.#outlines = outlines;
  }

  setSnapConfig(config: SnapConfig): void {
    this.#snap = config;
  }

  hitTest(at: Point): string | null {
    return hitTest(this.#bounds, this.#outlines, at);
  }

  hitTestRegion(band: Rect): string[] {
    return hitTestRegion(this.#bounds, band);
  }

  beginHandleDrag(handle: HandleKind, path: string, at: Point): boolean {
    this.cancelDrag();

    const binding = bindingFor(handle, path);
    const from = this.#bounds[path];
    if (!binding || !from) {
      return false;
    }

    const started = this.edit.beginDrag(binding.path);
    if (isRejected(started)) {
      return false;
    }

    this.#live = {
      session: started,
      binding,
      from,
      centre: centroid(shapeOf(path, this.#bounds, this.#outlines) ?? cornersOf(from)),
      start: at,
      moved: false,
      /**
       * The document first, the preview's computed value second. A concrete
       * value has no `computed` entry *because* it is concrete, so reading only
       * the cache would start every scale from 1 and every rotation from 0 —
       * throwing away whatever the element was already at.
       */
      opening: this.edit.valueAt(binding.path) ?? this.edit.displayAt(binding.path),
    };
    return true;
  }

  dragTo(at: Point): void {
    const live = this.#live;
    if (!live) {
      return;
    }

    const raw = { x: at.x - live.start.x, y: at.y - live.start.y };
    if (Math.hypot(raw.x, raw.y) > SLOP) {
      live.moved = true;
    }
    let delta = raw;

    // Only a move slides a rectangle around, so only a move has anything to
    // line up with. Snapping a scale or a rotation would be snapping a number
    // to a coordinate.
    if (live.binding.path.endsWith('/position')) {
      const candidate = { ...live.from, x: live.from.x + raw.x, y: live.from.y + raw.y };
      const snapped = snap(candidate, live.binding.path, this.#bounds, this.#snap);
      this.#guides = snapped.guides;
      delta = { x: snapped.at.x - live.from.x, y: snapped.at.y - live.from.y };
    }

    live.session.update(
      live.binding.apply(live.from, live.centre, delta, live.start, at, live.opening),
    );
  }

  /**
   * Ends a gesture, committing only if the pointer actually went somewhere.
   *
   * Selecting is a pointer-down on an element, and a pointer-down opens a move
   * so that dragging is one gesture rather than two. A click that never moved
   * must not therefore *write* — it would pin the element's computed position
   * into the document, turning a value the layout was deciding into one the
   * author appears to have chosen, and autosave would put it on disk. Clicking
   * to look at something is not an edit.
   */
  endDrag(): void {
    const live = this.#live;
    this.#live = undefined;
    this.#guides = [];

    if (!live) {
      return;
    }
    if (live.moved) {
      live.session.commit();
      return;
    }
    live.session.abort();
  }

  cancelDrag(): void {
    this.#live?.session.abort();
    this.#live = undefined;
    this.#guides = [];
  }

  /**
   * Each nudge is its own command, unlike a drag.
   *
   * A drag is one continuous gesture with an obvious end; twenty arrow presses
   * are twenty decisions, and collapsing them would make the twentieth undo
   * discard all of them.
   */
  nudge(paths: readonly string[], dx: number, dy: number): void {
    for (const path of paths) {
      const at = `${path}/position`;
      if (this.edit.isLocked(at)) {
        continue;
      }

      /**
       * The document first: a position already written there is the thing being
       * nudged, and it has no `computed` entry precisely *because* it is
       * concrete. Reading only the cache would start every nudge from zero and
       * throw the existing position away.
       */
      const current = pointOf(this.edit.valueAt(at)) ??
        pointOf(this.edit.displayAt(at)) ?? { x: 0, y: 0 };
      this.edit.apply({ t: 'set', path: at, value: { x: current.x + dx, y: current.y + dy } });
    }
  }
}

/**
 * Which slot each handle writes, and how.
 *
 * `undefined` where a handle has nothing to write for this element — an edge
 * handle on a text box, for instance: §8.3 asks for one, and the schema gives a
 * box `fit` rather than a width, so there is no slot to drag. Saying so beats
 * moving a handle that changes nothing.
 */
function bindingFor(handle: HandleKind, path: string): Binding | undefined {
  const device = path.endsWith('/device');

  switch (handle) {
    case 'move':
      return {
        path: `${path}/position`,
        apply: (from, _centre, delta) => ({ x: from.x + delta.x, y: from.y + delta.y }),
      };

    case 'scale-corner':
      return device
        ? {
            path: `${path}/scale`,
            apply: (_from, centre, _delta, start, at, opening) => {
              const ratio = distance(centre, at) / Math.max(distance(centre, start), 1);
              return round((typeof opening === 'number' ? opening : 1) * ratio, 3);
            },
          }
        : undefined;

    case 'rotate':
      return device
        ? {
            path: `${path}/pose`,
            apply: (_from, centre, _delta, start, at, opening) => {
              const turned = degrees(centre, at) - degrees(centre, start);
              const angles = anglesOf(opening);
              return { ...angles, rotateZ: round(angles.rotateZ + turned, 2) };
            },
          }
        : {
            path: `${path}/rotation`,
            apply: (_from, centre, _delta, start, at, opening) => {
              const turned = degrees(centre, at) - degrees(centre, start);
              return round((typeof opening === 'number' ? opening : 0) + turned, 2);
            },
          };

    /**
     * One slot, two angles, one command. Horizontal pointer movement is yaw and
     * vertical is pitch — the gesture a physical mockup would make.
     */
    case 'tilt-gizmo':
      return device
        ? {
            path: `${path}/pose`,
            apply: (_from, _centre, delta, _start, _at, opening) => {
              const angles = anglesOf(opening);
              return {
                ...angles,
                rotateY: round(angles.rotateY + delta.x * TILT_PER_PIXEL, 2),
                rotateX: round(angles.rotateX - delta.y * TILT_PER_PIXEL, 2),
              };
            },
          }
        : undefined;

    // §8.3 asks for edge handles on a box, and `BoxSpec` has `fit` rather than
    // a width — there is no slot for one to drag.
    case 'resize-edge':
      return undefined;
  }
}

/**
 * How far a pointer must travel, in sheet pixels, before a gesture counts as a
 * drag rather than a click. The preview runs at 0.25, so this is a couple of
 * screen pixels — enough to absorb the jitter of pressing a mouse button.
 */
const SLOP = 6;

/** Degrees of tilt per pixel dragged. A full sweep in roughly a screen width. */
const TILT_PER_PIXEL = 0.15;

interface Angles {
  rotateY: number;
  rotateX: number;
  rotateZ: number;
  focal: number;
}

/**
 * The pose a gizmo starts from.
 *
 * The gesture opened on `pose`, so the Edit Model has already expanded any
 * preset — `displayAt` hands back the concrete angles. The fallback is the
 * schema's own default rather than zeroes with a different focal length.
 */
function anglesOf(opening: unknown): Angles {
  const found = opening as Partial<Angles> | undefined;
  return {
    rotateY: found?.rotateY ?? 0,
    rotateX: found?.rotateX ?? 0,
    rotateZ: found?.rotateZ ?? 0,
    focal: found?.focal ?? 2000,
  };
}

function pointOf(value: unknown): Point | undefined {
  const found = value as Partial<Point> | undefined;
  return typeof found?.x === 'number' && typeof found?.y === 'number'
    ? { x: found.x, y: found.y }
    : undefined;
}

function distance(from: Point, to: Point): number {
  return Math.hypot(to.x - from.x, to.y - from.y);
}

function degrees(from: Point, to: Point): number {
  return (Math.atan2(to.y - from.y, to.x - from.x) * 180) / Math.PI;
}

/** Kept short so a drag does not write fifteen decimal places into the document. */
function round(value: number, places: number): number {
  const factor = 10 ** places;
  return Math.round(value * factor) / factor;
}
