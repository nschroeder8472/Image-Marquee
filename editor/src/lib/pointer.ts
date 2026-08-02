/**
 * JSON Pointers (RFC 6901), and document edits addressed by them.
 *
 * Lives above `scene/` rather than inside it because the layers above need the
 * same functions: the store applies pointer-addressed writes, and every editing
 * surface names what it is changing by pointer. Putting it in whichever module
 * used it first is how "this layer imports only X from that one" quietly stops
 * being true.
 *
 * **Navigation, not derivation.** Nothing here knows what a scene means. It
 * locates a slot and replaces what is in it — the TS/Rust boundary rule is
 * about resolution, and there is none of that here.
 *
 * Every write returns a new document rather than mutating the one it was given.
 * Subscribers hold the document they were handed, and a previous render
 * comparing itself against an object that changed underneath it cannot tell
 * what moved.
 */

/** RFC 6901 forbids leading zeros, so `01` is a key and never an index. */
const ARRAY_INDEX = /^(0|[1-9][0-9]*)$/;

/**
 * A pointer that addresses something inside one frame, and which frame.
 *
 * The trailing group is captured rather than skipped so `remapFrame` can put
 * the rest of the pointer back after rewriting the index.
 */
const FRAME_INDEX = /^\/frames\/(0|[1-9][0-9]*)(\/|$)/;

/** The tokens of a pointer, unescaped. The empty pointer is the root: no tokens. */
export function parsePointer(pointer: string): string[] {
  if (pointer === '') {
    return [];
  }
  if (!pointer.startsWith('/')) {
    throw new SyntaxError(`'${pointer}' is not a JSON Pointer: it must be empty or start with '/'`);
  }

  return pointer.slice(1).split('/').map(decoded);
}

export function formatPointer(tokens: readonly string[]): string {
  return tokens.map((token) => `/${encoded(token)}`).join('');
}

/** What the document holds at `pointer`, or `undefined` where it holds nothing. */
export function valueAt(document: unknown, pointer: string): unknown {
  let node = document;

  for (const token of parsePointer(pointer)) {
    if (Array.isArray(node)) {
      node = ARRAY_INDEX.test(token) ? node[Number(token)] : undefined;
      continue;
    }
    if (!isObject(node) || !owns(node, token)) {
      return undefined;
    }
    node = node[token];
  }

  return node;
}

/**
 * The document with `pointer` set to `value`.
 *
 * Absent intermediates are created — a control writes
 * `/frames/2/caption/color` on a frame that has no caption yet, and refusing
 * that would make half the inventory unreachable on a minimal document. Writing
 * *into* a primitive is caller misuse and throws: a pointer that expects an
 * object where the document holds a preset string means the caller meant to
 * replace the string, which is a write one token shorter.
 */
export function withValueAt(document: unknown, pointer: string, value: unknown): unknown {
  const tokens = parsePointer(pointer);
  if (tokens.length === 0) {
    throw new RangeError('the document root cannot be written through a pointer');
  }

  const write = (node: unknown, at: number): unknown => {
    const token = tokens[at];
    if (token === undefined) {
      return value;
    }

    if (Array.isArray(node)) {
      const index = indexIn(token, node.length, pointer);
      const copy = [...node];
      copy[index] = write(copy[index], at + 1);
      return copy;
    }

    if (node !== undefined && node !== null && !isObject(node)) {
      throw new RangeError(`'${pointer}' writes into a ${typeof node}, which holds no members`);
    }

    const copy: Record<string, unknown> = isObject(node) ? { ...node } : {};
    const child = isObject(node) && owns(node, token) ? node[token] : undefined;
    define(copy, token, write(child, at + 1));
    return copy;
  };

  return write(document, 0);
}

/**
 * The document with `pointer` removed — the key deleted, or the array element
 * spliced out.
 *
 * A pointer the document does not have returns the **same object**, so a caller
 * can tell a deletion from a no-op by identity rather than by re-reading. That
 * matters where a delete announces an edit: reverting a property nobody ever
 * set should not mark the document dirty or cost a repaint.
 */
export function withoutValueAt(document: unknown, pointer: string): unknown {
  const tokens = parsePointer(pointer);
  if (tokens.length === 0) {
    throw new RangeError('the document root cannot be deleted through a pointer');
  }

  const erase = (node: unknown, at: number): unknown => {
    const token = tokens[at];
    if (token === undefined) {
      return node;
    }
    const last = at === tokens.length - 1;

    if (Array.isArray(node)) {
      if (!ARRAY_INDEX.test(token) || Number(token) >= node.length) {
        return node;
      }
      const index = Number(token);
      if (last) {
        return [...node.slice(0, index), ...node.slice(index + 1)];
      }

      const child = erase(node[index], at + 1);
      if (child === node[index]) {
        return node;
      }
      const copy = [...node];
      copy[index] = child;
      return copy;
    }

    if (!isObject(node) || !owns(node, token)) {
      return node;
    }

    if (last) {
      const copy = { ...node };
      delete copy[token];
      return copy;
    }

    const child = erase(node[token], at + 1);
    if (child === node[token]) {
      return node;
    }
    return { ...node, [token]: child };
  };

  return erase(document, 0);
}

/**
 * Which frame a pointer addresses, where it addresses one.
 *
 * `undefined` for `/theme`, `/sheet` and `/defaults` — all three reach every
 * frame, so a caller repainting by frame has to repaint all of them.
 */
export function frameOf(pointer: string): number | undefined {
  const match = FRAME_INDEX.exec(pointer);
  return match ? Number(match[1]) : undefined;
}

/**
 * The same pointer against a renumbered frame list, or `undefined` where the
 * frame it addresses is gone.
 *
 * Document metadata — locks and semantic origins — is keyed by JSON Pointer,
 * and a pointer into `/frames/2` is a positional reference with no integrity
 * constraint behind it. Reordering, duplicating or deleting a frame renumbers
 * everything after it, and a pointer left alone then addresses a *different*
 * property: a lock silently moves to something the author never pinned, and a
 * revert arrow reverts the wrong frame.
 *
 * Pruning does not cover it. `Scene::prune_metadata` drops paths that no longer
 * resolve, and a shifted path resolves perfectly well — to the wrong thing.
 */
export function remapFrame(
  pointer: string,
  moved: (from: number) => number | undefined,
): string | undefined {
  const frame = frameOf(pointer);
  if (frame === undefined) {
    return pointer;
  }

  const to = moved(frame);
  return to === undefined ? undefined : pointer.replace(FRAME_INDEX, `/frames/${to}$2`);
}

/**
 * Whether `ancestor` is `descendant` or contains it.
 *
 * Segment-aware, so `/frames/1` does not cover `/frames/10`, and the empty
 * pointer covers everything. This mirrors `JsonPointer::covers` in the domain
 * crate exactly, because locks are enforced in two places — here for GUI edits,
 * `apply_patch` for patches — off one data source. Two containment rules that
 * disagreed would be one lock meaning two things.
 */
export function covers(ancestor: string, descendant: string): boolean {
  if (ancestor === '') {
    return true;
  }
  if (!descendant.startsWith(ancestor)) {
    return false;
  }

  const rest = descendant.slice(ancestor.length);
  return rest === '' || rest.startsWith('/');
}

function decoded(token: string): string {
  // `~1` before `~0`, or the `~01` that encodes a literal `~1` decodes to `/`.
  return token.replaceAll('~1', '/').replaceAll('~0', '~');
}

function encoded(token: string): string {
  return token.replaceAll('~', '~0').replaceAll('/', '~1');
}

/**
 * An index outside the array, or a token that is not one at all, is the caller
 * addressing a document it has not read — the same distinction the WASM
 * boundary draws between a `HostError` and a diagnostic.
 */
function indexIn(token: string, length: number, pointer: string): number {
  if (!ARRAY_INDEX.test(token)) {
    throw new RangeError(`'${pointer}' indexes an array with '${token}'`);
  }

  const index = Number(token);
  if (index >= length) {
    throw new RangeError(`'${pointer}' indexes ${index} in an array of ${length}`);
  }
  return index;
}

function isObject(node: unknown): node is Record<string, unknown> {
  return typeof node === 'object' && node !== null && !Array.isArray(node);
}

/**
 * Own properties only, never the prototype chain.
 *
 * A document is data, and `toString` is not in it. `in` says otherwise for
 * every object, which would make a delete of a path the document never had
 * return a fresh object — and the store reads that identity to decide whether
 * anything happened.
 */
function owns(node: Record<string, unknown>, token: string): boolean {
  return Object.prototype.hasOwnProperty.call(node, token);
}

/**
 * Assignment would run the `__proto__` setter and reparent the object instead
 * of storing a key. `defineProperty` stores a key, whatever it is called — and
 * a document arriving from a model or a hand edit chooses its own key names.
 */
function define(target: Record<string, unknown>, token: string, value: unknown): void {
  Object.defineProperty(target, token, {
    value,
    writable: true,
    enumerable: true,
    configurable: true,
  });
}
