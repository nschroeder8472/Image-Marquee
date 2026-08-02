import { describe, expect, it } from 'vitest';

import { DEFAULT_SNAP, hitTest, hitTestRegion, isFrame, snap } from './geometry';
import type { Rect } from '../scene/generated';

const rect = (x: number, y: number, w: number, h: number): Rect => ({ x, y, w, h });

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
    expect(hitTest(BOUNDS, { x: 250, y: 500 })).toBe('/frames/0/device');
  });

  /**
   * Smallest wins, not paint order: a caption inside a device has to be
   * clickable, and the device would otherwise swallow every point in it.
   */
  it('prefers the innermost element where they overlap', () => {
    expect(hitTest(BOUNDS, { x: 140, y: 240 })).toBe('/frames/0/caption');
  });

  /** A frame contains everything, so it would swallow every click. */
  it('never returns a frame', () => {
    expect(hitTest(BOUNDS, { x: 10, y: 10 })).toBeNull();
  });

  it('finds nothing outside every element', () => {
    expect(hitTest(BOUNDS, { x: 5000, y: 5000 })).toBeNull();
  });

  it('counts the boundary as inside', () => {
    expect(hitTest(BOUNDS, { x: 100, y: 200 })).toBe('/frames/0/device');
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
