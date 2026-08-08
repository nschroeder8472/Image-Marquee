import { describe, expect, it } from 'vitest';

import {
  DEFAULT_SNAP,
  areaOf,
  centroid,
  containsPoint,
  cornersOf,
  handleAnchors,
  hitTest,
  hitTestRegion,
  isFrame,
  shapeOf,
  snap,
  type Corners,
} from './geometry';
import type { Quad, Rect } from '../scene/generated';

const rect = (x: number, y: number, w: number, h: number): Rect => ({ x, y, w, h });

/** The common document: everything upright, so nothing publishes corners. */
const NOTHING_TURNED: Record<string, Quad> = {};

/** One frame, a device inside it, and a caption inside the device's area. */
const BOUNDS: Record<string, Rect> = {
  '/frames/0': rect(0, 0, 400, 800),
  '/frames/0/device': rect(100, 200, 200, 400),
  '/frames/0/caption': rect(120, 220, 60, 40),
  '/frames/1': rect(400, 0, 400, 800),
  '/frames/1/device': rect(500, 200, 200, 400),
};

describe('hit-testing', () => {
  it('finds the element under the point', () => {
    expect(hitTest(BOUNDS, NOTHING_TURNED, { x: 250, y: 500 })).toBe('/frames/0/device');
  });

  /**
   * Smallest wins, not paint order: a caption inside a device has to be
   * clickable, and the device would otherwise swallow every point in it.
   */
  it('prefers the innermost element where they overlap', () => {
    expect(hitTest(BOUNDS, NOTHING_TURNED, { x: 140, y: 240 })).toBe('/frames/0/caption');
  });

  /** A frame contains everything, so it would swallow every click. */
  it('never returns a frame', () => {
    expect(hitTest(BOUNDS, NOTHING_TURNED, { x: 10, y: 10 })).toBeNull();
  });

  it('finds nothing outside every element', () => {
    expect(hitTest(BOUNDS, NOTHING_TURNED, { x: 5000, y: 5000 })).toBeNull();
  });

  it('counts the boundary as inside', () => {
    expect(hitTest(BOUNDS, NOTHING_TURNED, { x: 100, y: 200 })).toBe('/frames/0/device');
  });
});

/**
 * A device turned about 30°, inside `/frames/0`'s area but not axis-aligned.
 * Its bounding box covers the caption's corner; the shape itself does not.
 */
const TURNED: Corners = [
  { x: 150, y: 200 },
  { x: 300, y: 250 },
  { x: 250, y: 600 },
  { x: 100, y: 550 },
];

describe('shapes', () => {
  it('gives a rectangle its own four corners, clockwise from the top left', () => {
    expect(cornersOf(rect(10, 20, 100, 200))).toEqual([
      { x: 10, y: 20 },
      { x: 110, y: 20 },
      { x: 110, y: 220 },
      { x: 10, y: 220 },
    ]);
  });

  it('prefers the published corners where an element is turned', () => {
    expect(shapeOf('/frames/0/device', BOUNDS, { '/frames/0/device': TURNED })).toEqual(TURNED);
  });

  it('falls back to the rect where nothing was published', () => {
    expect(shapeOf('/frames/0/device', BOUNDS, NOTHING_TURNED)).toEqual(
      cornersOf(rect(100, 200, 200, 400)),
    );
  });

  it('has no shape for a path nothing published at all', () => {
    expect(shapeOf('/frames/9/device', BOUNDS, NOTHING_TURNED)).toBeUndefined();
  });

  it('measures the shape rather than the box around it', () => {
    // The box around TURNED is 200×400 = 80,000; the shape is smaller by the
    // four triangles the turn cuts off. Area is what orders overlapping hits.
    expect(areaOf(TURNED)).toBeLessThan(80_000);
    expect(areaOf(cornersOf(rect(0, 0, 10, 20)))).toBe(200);
  });

  it('finds the middle of a turned shape, not of its bounding box', () => {
    expect(centroid(TURNED)).toEqual({ x: 200, y: 400 });
  });
});

describe('point containment', () => {
  it('accepts a point inside the shape', () => {
    expect(containsPoint(TURNED, { x: 200, y: 400 })).toBe(true);
  });

  /** The whole point of the feature: the empty corner of the box is not the device. */
  it('rejects a point in the bounding box but outside the shape', () => {
    const corner = { x: 105, y: 205 };

    expect(containsPoint(cornersOf(rect(100, 200, 200, 400)), corner)).toBe(true);
    expect(containsPoint(TURNED, corner)).toBe(false);
  });

  /**
   * A device turned past 90° projects to a quad wound the other way. Testing
   * one winding direction would stop selecting exactly when it turns away.
   */
  it('works whichever way the corners wind', () => {
    const reversed = [...TURNED].reverse() as unknown as Corners;

    expect(containsPoint(reversed, { x: 200, y: 400 })).toBe(true);
    expect(containsPoint(reversed, { x: 105, y: 205 })).toBe(false);
  });

  /**
   * A `scale` of zero is out of range and only warns, so the renderer publishes
   * four identical corners for it — confirmed against the pipeline, with no
   * diagnostic raised. A collapsed quad is on every side of every point at
   * once, so a containment test that answers "inside" hands it the whole sheet;
   * its area is zero, so smallest-area-wins then puts it ahead of every real
   * element and the editor stops selecting anything else.
   */
  it('finds nothing inside a collapsed shape', () => {
    const collapsed: Corners = [
      { x: 500, y: 500 },
      { x: 500, y: 500 },
      { x: 500, y: 500 },
      { x: 500, y: 500 },
    ];

    expect(containsPoint(collapsed, { x: 500, y: 500 })).toBe(false);
    expect(containsPoint(collapsed, { x: 3500, y: 2000 })).toBe(false);
  });

  it('finds nothing inside a shape flattened to a line', () => {
    const flattened: Corners = [
      { x: 100, y: 100 },
      { x: 400, y: 100 },
      { x: 400, y: 100 },
      { x: 100, y: 100 },
    ];

    expect(containsPoint(flattened, { x: 250, y: 100 })).toBe(false);
  });

  it('counts an edge as inside', () => {
    expect(containsPoint(cornersOf(rect(0, 0, 10, 10)), { x: 0, y: 5 })).toBe(true);
  });
});

describe('hit-testing turned elements', () => {
  const OUTLINES: Record<string, Quad> = { '/frames/0/device': TURNED };

  it('selects a turned device by the shape it is drawn as', () => {
    expect(hitTest(BOUNDS, OUTLINES, { x: 200, y: 400 })).toBe('/frames/0/device');
  });

  it('does not select it from the empty corner of its bounding box', () => {
    expect(hitTest(BOUNDS, OUTLINES, { x: 105, y: 205 })).toBeNull();
  });

  it('still prefers the caption inside it', () => {
    expect(hitTest(BOUNDS, OUTLINES, { x: 140, y: 240 })).toBe('/frames/0/caption');
  });
});

describe('hit-testing a collapsed element', () => {
  const COLLAPSED: Record<string, Quad> = {
    '/frames/0/device': [
      { x: 200, y: 400 },
      { x: 200, y: 400 },
      { x: 200, y: 400 },
      { x: 200, y: 400 },
    ],
  };

  /**
   * The whole failure, at the level it would be felt: an invisible element
   * winning every click everywhere, with nothing on screen to explain it.
   */
  it('never selects it, however close the pointer is', () => {
    expect(hitTest(BOUNDS, COLLAPSED, { x: 200, y: 400 })).toBeNull();
    expect(hitTest(BOUNDS, COLLAPSED, { x: 5000, y: 5000 })).toBeNull();
  });

  it('leaves the elements around it selectable', () => {
    // Zero area would otherwise beat every real shape at smallest-area-wins.
    expect(hitTest(BOUNDS, COLLAPSED, { x: 140, y: 240 })).toBe('/frames/0/caption');
  });
});

describe('handle anchors', () => {
  it('puts the scale grip on the corner of the shape, not of the box', () => {
    expect(handleAnchors(TURNED).scale.at).toEqual(TURNED[2]);
  });

  it('rides the rotate grip on the top edge and the tilt grip on the bottom', () => {
    const anchors = handleAnchors(TURNED);

    expect(anchors.rotate.at).toEqual({ x: 225, y: 225 });
    expect(anchors.tilt.at).toEqual({ x: 175, y: 575 });
  });

  /** The standoff is applied in client pixels, so the direction must be unit length. */
  it('points each handle away from the middle, unit length', () => {
    const anchors = handleAnchors(TURNED);

    for (const anchor of [anchors.scale, anchors.rotate, anchors.tilt]) {
      expect(Math.hypot(anchor.out.x, anchor.out.y)).toBeCloseTo(1);
    }
    expect(anchors.rotate.out.y).toBeLessThan(0);
    expect(anchors.tilt.out.y).toBeGreaterThan(0);
  });

  it('keeps a handle on the same corner as the shape turns', () => {
    // Index 2 is bottom-right in the element's own space at every angle, so the
    // grip does not hop to a different corner mid-drag.
    const upright = cornersOf(rect(0, 0, 100, 100));

    expect(handleAnchors(upright).scale.at).toEqual({ x: 100, y: 100 });
    expect(handleAnchors(TURNED).scale.at).toEqual({ x: 250, y: 600 });
  });
});

describe('rubber-band selection', () => {
  it('collects everything the band touches', () => {
    expect(hitTestRegion(BOUNDS, rect(90, 190, 120, 120))).toEqual([
      '/frames/0/caption',
      '/frames/0/device',
    ]);
  });

  /** Bounds are published for the whole sheet, so a band can cross frames. */
  it('reaches into an adjacent frame', () => {
    const found = hitTestRegion(BOUNDS, rect(0, 100, 800, 100));

    expect(found).toContain('/frames/0/device');
    expect(found).toContain('/frames/1/device');
  });

  it('collects no frames', () => {
    expect(hitTestRegion(BOUNDS, rect(0, 0, 800, 800)).some(isFrame)).toBe(false);
  });

  it('finds nothing where the band touches nothing', () => {
    expect(hitTestRegion(BOUNDS, rect(2000, 2000, 10, 10))).toEqual([]);
  });
});

describe('snapping', () => {
  const config = { ...DEFAULT_SNAP, thresholdPx: 10 };

  it('pulls a near-centred element onto the frame centre', () => {
    // Frame 0 spans 0…400, so its centre is x=200; a 100-wide box centred is x=150.
    const snapped = snap(rect(154, 700, 100, 50), '/frames/0/device', BOUNDS, config);

    expect(snapped.at.x).toBe(150);
  });

  it('reports a guide for what it lined up with', () => {
    const snapped = snap(rect(154, 700, 100, 50), '/frames/0/device', BOUNDS, config);

    expect(snapped.guides.map((guide) => guide.kind)).toContain('center');
  });

  it('leaves a candidate outside the threshold alone', () => {
    // x=20 puts its edges at 20, 70 and 120 — every one of them more than 10
    // from the frame's centre (200), thirds (133.3, 266.7) and safe lines.
    const snapped = snap(rect(20, 700, 100, 50), '/frames/0/device', BOUNDS, {
      ...config,
      targets: ['frame-center', 'thirds'],
    });

    expect(snapped.at.x).toBe(20);
    expect(snapped.guides).toEqual([]);
  });

  /** `alt` bypasses snapping entirely (§8.4), which reaches here as disabled. */
  it('does nothing at all when it is switched off', () => {
    const snapped = snap(rect(154, 700, 100, 50), '/frames/0/device', BOUNDS, {
      ...config,
      enabled: false,
    });

    expect(snapped.at).toEqual({ x: 154, y: 700 });
    expect(snapped.guides).toEqual([]);
  });

  /**
   * The two axes decide separately — a box can be centred horizontally while
   * its top edge lines up with a peer's, and one decision for both would make
   * the second alignment unreachable.
   */
  it('decides each axis on its own', () => {
    const snapped = snap(rect(154, 396, 100, 50), '/frames/0/device', BOUNDS, {
      ...config,
      targets: ['frame-center'],
    });

    // Centred horizontally on x=200, and its top edge pulled to the frame's
    // vertical centre at y=400 — two different lines, one gesture.
    expect(snapped.at.x).toBe(150);
    expect(snapped.at.y).toBe(400);
  });

  /** Bounds cover the sheet, so a peer in the next frame is a snap target. */
  it('lines up with an element in an adjacent frame', () => {
    // Only the neighbouring frame's device is in the fixture, so the pull to
    // y=200 can only have come from across the frame boundary.
    const across = {
      '/frames/0': rect(0, 0, 400, 800),
      '/frames/1/device': rect(500, 200, 200, 400),
    };

    const snapped = snap(rect(300, 196, 100, 50), '/frames/0/device', across, {
      ...config,
      targets: ['peer'],
    });

    expect(snapped.at.y).toBe(200);
  });

  /**
   * An element dragged one pixel would otherwise snap straight back to where
   * it started, because its own edges are lines it matches exactly.
   */
  it('does not try to line an element up with itself', () => {
    const alone = { '/frames/0/device': rect(100, 200, 200, 400) };

    const snapped = snap(rect(103, 700, 200, 400), '/frames/0/device', alone, {
      ...config,
      targets: ['peer'],
    });

    expect(snapped.at.x).toBe(103);
  });

  /** A box belongs to the caption drawn in it; they are not peers. */
  it('does not line an element up with its own child', () => {
    const nested = {
      '/frames/0/caption': rect(120, 220, 60, 40),
      '/frames/0/caption/box': rect(118, 218, 64, 44),
    };

    const snapped = snap(rect(120, 700, 60, 40), '/frames/0/caption', nested, {
      ...config,
      targets: ['peer'],
    });

    expect(snapped.at.x).toBe(120);
  });

  it('honours a narrowed target list', () => {
    const snapped = snap(rect(154, 700, 100, 50), '/frames/0/device', BOUNDS, {
      ...config,
      targets: ['thirds'],
    });

    // 400/3 ≈ 133.3 is more than 10 away from 154 and from 254.
    expect(snapped.at.x).toBe(154);
  });
});
