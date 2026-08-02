import { describe, expect, it } from 'vitest';

import { MANIFEST } from './manifest.gen';
import { resolveManifest } from './resolve';
import type { ManifestEntry } from './types';

function entry(path: string, over: Partial<ManifestEntry> = {}): ManifestEntry {
  return { path, kind: 'numeric', label: path, group: 'device', order: 0, ...over };
}

const pathsOf = (entries: readonly ManifestEntry[]) => entries.map((found) => found.path);

describe('projecting the manifest over a selection', () => {
  const manifest = [
    entry('/frames/*/device/scale'),
    entry('/frames/*/device/pose'),
    entry('/frames/*/caption/text', { group: 'text' }),
    entry('/theme/palette/*', { group: 'theme' }),
  ];

  it('binds a wildcard to the element the selection names', () => {
    const found = resolveManifest(new Set(['/frames/2/device']), manifest);

    expect(pathsOf(found)).toEqual(['/frames/2/device/pose', '/frames/2/device/scale']);
  });

  it('leaves out what the selection does not contain', () => {
    const found = resolveManifest(new Set(['/frames/2/device']), manifest);

    expect(pathsOf(found)).not.toContain('/frames/2/caption/text');
  });

  it('takes a whole frame when the frame is what is selected', () => {
    const found = resolveManifest(new Set(['/frames/0']), manifest);

    expect(pathsOf(found)).toEqual([
      '/frames/0/device/pose',
      '/frames/0/device/scale',
      '/frames/0/caption/text',
    ]);
  });

  it('resolves each selected element, so a multi-selection covers both', () => {
    const found = resolveManifest(new Set(['/frames/0/device', '/frames/3/device']), manifest);

    expect(pathsOf(found)).toContain('/frames/0/device/scale');
    expect(pathsOf(found)).toContain('/frames/3/device/scale');
  });

  it('finds nothing for a selection the manifest has no entries under', () => {
    expect(resolveManifest(new Set(['/output']), manifest)).toEqual([]);
  });

  /** An entry is inside the selection; it never *is* the selection. */
  it('does not return the selected path itself as one of its own controls', () => {
    const found = resolveManifest(new Set(['/frames/0/device/scale']), manifest);

    expect(found).toEqual([]);
  });

  it('groups the rail before ordering within a panel', () => {
    const mixed = [
      entry('/frames/*/caption/size', { group: 'text', order: 30 }),
      entry('/frames/*/device/scale', { group: 'device', order: 40 }),
      entry('/frames/*/device/pose', { group: 'device', order: 30 }),
    ];

    const found = resolveManifest(new Set(['/frames/0']), mixed);

    expect(pathsOf(found)).toEqual([
      '/frames/0/device/pose',
      '/frames/0/device/scale',
      '/frames/0/caption/size',
    ]);
  });

  /**
   * A selection stopping above a list cannot say how many rows it has. The
   * control that owns the list does; the manifest only says it is editable.
   */
  it('keeps a wildcard the selection did not reach down to', () => {
    const lists = [entry('/frames/*/background/stops/*/color', { group: 'background' })];

    const found = resolveManifest(new Set(['/frames/1/background']), lists);

    expect(pathsOf(found)).toEqual(['/frames/1/background/stops/*/color']);
  });

  it('binds a map key as readily as an array index', () => {
    const found = resolveManifest(new Set(['/theme/palette/accent']), manifest);

    expect(found).toEqual([]);
    expect(pathsOf(resolveManifest(new Set(['/theme/palette']), manifest))).toEqual([
      '/theme/palette/*',
    ]);
  });
});

/**
 * The generated half. These assert the contract the rail is built on rather
 * than the exact inventory, which changes whenever the schema does.
 */
describe('the generated manifest', () => {
  it('covers the inventory §8.3 names for a device', () => {
    const device = pathsOf(resolveManifest(new Set(['/frames/0/device']), MANIFEST));

    for (const control of [
      '/frames/0/device/source',
      '/frames/0/device/pose',
      '/frames/0/device/pose/rotateY',
      '/frames/0/device/pose/rotateX',
      '/frames/0/device/pose/rotateZ',
      '/frames/0/device/pose/focal',
      '/frames/0/device/scale',
      '/frames/0/device/thickness',
      '/frames/0/device/sourceInset',
      '/frames/0/device/cornerRadius',
    ]) {
      expect(device).toContain(control);
    }
  });

  /** §8.2: the semantic form stays selectable after expansion overwrote it. */
  it('marks the slots that carry a semantic form', () => {
    const semantic = (path: string) => MANIFEST.find((found) => found.path === path)?.semantic;

    expect(semantic('/frames/*/device/pose')).toBe('preset');
    expect(semantic('/frames/*/layout')).toBe('preset');
    expect(semantic('/frames/*/caption/color')).toBe('token');
    expect(semantic('/frames/*/caption/size')).toBe('auto');
    expect(semantic('/frames/*/device/position')).toBe('named-region');
  });

  /**
   * Flow S. Pasting a style over eight frames must not give all eight the same
   * screenshot or the same caption.
   */
  it('excludes identity from the style subtree, and nothing else in the frame', () => {
    const styled = (path: string) => MANIFEST.find((found) => found.path === path)?.style;

    expect(styled('/frames/*/device/scale')).toBe(true);
    expect(styled('/frames/*/caption/color')).toBe(true);
    expect(styled('/frames/*/device/source')).toBeUndefined();
    expect(styled('/frames/*/caption/text')).toBeUndefined();
    expect(styled('/frames/*/caption/key')).toBeUndefined();
  });

  it('does not mark anything outside a frame as style', () => {
    const outside = MANIFEST.filter((found) => !found.path.startsWith('/frames/'));

    expect(outside.every((found) => found.style === undefined)).toBe(true);
  });

  /** Both are editable, and `defaults` cascades into every frame. */
  it('offers the same inventory on the defaults as on a frame', () => {
    const shaped = (prefix: string) =>
      MANIFEST.filter((found) => found.path.startsWith(prefix))
        .map((found) => found.path.slice(prefix.length))
        .sort();

    expect(shaped('/defaults/')).toEqual(shaped('/frames/*/'));
  });

  /**
   * §8.2 makes a position one affordance — a named region that expands to a
   * free point on drag. Emitting X/Y beside it would be two controls writing
   * one value, which is exactly what §8.4's "the same edit by gizmo and by
   * numeric field produces identical JSON" assumes cannot happen.
   */
  it('never renders a control for a slot another control already owns', () => {
    const owners = MANIFEST.filter((found) =>
      ['position', 'inset4', 'gradient-stops', 'mesh-blobs', 'overlay-stack'].includes(found.kind),
    );

    const overlapping = owners.filter((owner) =>
      MANIFEST.some((found) => found.path.startsWith(`${owner.path}/`)),
    );

    expect(overlapping.map((found) => found.path)).toEqual([]);
  });

  it('gives every entry a label and a group', () => {
    expect(MANIFEST.every((found) => found.label.length > 0 && found.group.length > 0)).toBe(true);
  });
});
