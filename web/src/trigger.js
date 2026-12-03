// Edge trigger for streaming captures. While armed it keeps only the most
// recent `pre` samples (the pre-trigger history); when the edge arrives it
// hands back that history plus the rest of the chunk, and the caller
// records from there.

/**
 * Index of the first `edge` on `bit` in `chunk`, or -1. `prev` is the last
 * sample of the previous chunk (null for the very first chunk, whose first
 * sample can't be an edge).
 * @param {Uint8Array} chunk
 * @param {number|null} prev
 * @param {number} bit
 * @param {'rising'|'falling'|'either'} edge
 */
export function findEdge(chunk, prev, bit, edge) {
  if (chunk.length === 0) return -1;
  let p = prev ?? chunk[0];
  for (let i = prev === null ? 1 : 0; i < chunk.length; i++) {
    const c = chunk[i];
    if ((p ^ c) & bit && (edge === 'either' || (edge === 'rising') === ((c & bit) !== 0))) return i;
    p = c;
  }
  return -1;
}

export class Trigger {
  /** @param {{ch:number, edge:'rising'|'falling'|'either', pre:number}} opts */
  constructor({ ch, edge, pre }) {
    this.bit = 1 << ch;
    this.edge = edge;
    this.pre = pre;
    this.chunks = [];
    this.held = 0;
    this.prev = null;
    this.fired = false;
    this.waited = 0; // samples seen before the trigger
  }

  /**
   * Feed one chunk while armed. Returns null while still waiting, or
   * `{ pre, rest }` once the edge is seen: `pre` is up to `this.pre` samples
   * of history and `rest` starts with the trigger sample.
   * @param {Uint8Array} chunk
   */
  feed(chunk) {
    const i = findEdge(chunk, this.prev, this.bit, this.edge);
    if (i < 0) {
      this.#keep(chunk);
      this.waited += chunk.length;
      if (chunk.length) this.prev = chunk[chunk.length - 1];
      return null;
    }
    this.#keep(chunk.subarray(0, i));
    this.waited += i;
    this.fired = true;
    return { pre: this.#tail(), rest: chunk.subarray(i) };
  }

  #keep(bytes) {
    if (!bytes.length || this.pre === 0) return;
    this.chunks.push(bytes);
    this.held += bytes.length;
    while (this.chunks.length > 1 && this.held - this.chunks[0].length >= this.pre) {
      this.held -= this.chunks.shift().length;
    }
  }

  #tail() {
    const out = new Uint8Array(Math.min(this.pre, this.held));
    let off = out.length;
    for (let k = this.chunks.length - 1; k >= 0 && off > 0; k--) {
      const c = this.chunks[k];
      const take = Math.min(c.length, off);
      out.set(c.subarray(c.length - take), off - take);
      off -= take;
    }
    this.chunks = [];
    return out;
  }
}
