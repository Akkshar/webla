// node --test tools/trigger.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { findEdge, Trigger } from '../web/src/trigger.js';

const bytes = (...v) => Uint8Array.from(v);

test('findEdge: rising, falling, either, and across a chunk boundary', () => {
  const c = bytes(0, 0, 1, 1, 0, 1);
  assert.equal(findEdge(c, null, 1, 'rising'), 2);
  assert.equal(findEdge(c, null, 1, 'falling'), 4);
  assert.equal(findEdge(c, null, 1, 'either'), 2);
  assert.equal(findEdge(bytes(1, 1), 0, 1, 'rising'), 0); // edge is the first sample of this chunk
  assert.equal(findEdge(bytes(1, 1), null, 1, 'rising'), -1); // no history: not an edge
  assert.equal(findEdge(bytes(0b10, 0b11), null, 0b10, 'either'), -1); // other channels ignored
});

test('keeps exactly the last `pre` samples across many chunks', () => {
  const t = new Trigger({ ch: 0, edge: 'rising', pre: 5 });
  assert.equal(t.feed(bytes(10, 12, 14)), null);
  assert.equal(t.feed(bytes(16, 18)), null);
  assert.equal(t.feed(bytes(20, 22, 24, 26)), null);
  const hit = t.feed(bytes(28, 30, 31, 32)); // 30 -> 31 sets bit 0
  assert.deepEqual([...hit.pre], [22, 24, 26, 28, 30]); // the last 5 samples before 31
  assert.deepEqual([...hit.rest], [31, 32]);
  assert.equal(t.waited, 11);
  assert.ok(t.fired);
});

test('short history before an early trigger', () => {
  const t = new Trigger({ ch: 1, edge: 'falling', pre: 100 });
  const hit = t.feed(bytes(2, 2, 0, 0));
  assert.deepEqual([...hit.pre], [2, 2]);
  assert.deepEqual([...hit.rest], [0, 0]);
});

test('no pre-trigger history when pre is 0', () => {
  const t = new Trigger({ ch: 0, edge: 'either', pre: 0 });
  assert.equal(t.feed(bytes(0, 0)), null);
  const hit = t.feed(bytes(0, 1));
  assert.equal(hit.pre.length, 0);
  assert.deepEqual([...hit.rest], [1]);
});
