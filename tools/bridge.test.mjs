// Checked entry points of the bridge (Core#importVcdFile, readShareLink,
// makeShareLink). Needs web/core.wasm: build it first (see AGENTS.md).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { randomFillSync } from 'node:crypto';
import { Core, LIMITS, checkShareMeta } from '../web/src/core.js';

const wasm = await WebAssembly.instantiate(readFileSync(new URL('../web/core.wasm', import.meta.url)), {});
const core = new Core(wasm.instance.exports);

const b64url = (bytes) => Buffer.from(bytes).toString('base64url');
const metaParam = (meta) => b64url(new TextEncoder().encode(JSON.stringify(meta)));
const deflate = async (bytes) => new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(new CompressionStream('deflate-raw'))).arrayBuffer());
const names = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'];

async function validLink(extraMeta = {}) {
  const cap = core.demo();
  const c = b64url(await deflate(cap.shareBytes(8)));
  cap.free();
  return `#c=${c}&m=${metaParam({ n: names, s: 'demo', d: [], v: [0, 1], ...extraMeta })}`;
}

test('no c= means no link', async () => {
  assert.equal(await core.readShareLink(''), null);
  assert.equal(await core.readShareLink('#m=abc'), null);
});

test('a link that inflates past the cap is rejected while inflating', async () => {
  // 64 MiB of zeros deflates to about 64 KB.
  const packed = await deflate(new Uint8Array(4 * LIMITS.linkInflated));
  assert.ok(packed.length < LIMITS.linkChars);
  const real = globalThis.DecompressionStream;
  let produced = 0;
  globalThis.DecompressionStream = class extends real {
    constructor(f) {
      super(f);
      const r = this.readable;
      const counter = new TransformStream({ transform(chunk, ctl) { produced += chunk.length; ctl.enqueue(chunk); } });
      Object.defineProperty(this, 'readable', { value: r.pipeThrough(counter) });
    }
  };
  try {
    await assert.rejects(core.readShareLink(`#c=${b64url(packed)}`), (e) => e instanceof RangeError && /expands to more than/.test(e.message));
  } finally {
    globalThis.DecompressionStream = real;
  }
  assert.ok(produced < 3 * LIMITS.linkInflated, `inflated ${produced} bytes`);
});

test('a fragment over the text cap is rejected', async () => {
  await assert.rejects(core.readShareLink(`#c=${'A'.repeat(LIMITS.linkChars + 1)}`), RangeError);
});

test('a fragment over the text cap is rejected even when c= is small and valid', async () => {
  const link = await validLink();
  await assert.rejects(core.readShareLink(`${link}&x=${'A'.repeat(LIMITS.linkChars)}`), (e) => e instanceof RangeError && /of text/.test(e.message));
  await assert.rejects(core.readShareLink(`#c=bogus&x=${'A'.repeat(LIMITS.linkChars)}`), RangeError);
});

test('settings of exactly metaBytes + 1 are rejected', async () => {
  const c = new URLSearchParams((await validLink()).slice(1)).get('c');
  // 16385 spaces encode to fewer chars than the text cap, so only the byte check catches them.
  const raw = Buffer.alloc(LIMITS.metaBytes + 1, 0x20);
  await assert.rejects(core.readShareLink(`#c=${c}&m=${b64url(raw)}`), /too large/);
});

test('corrupt base64, truncated and garbage deflate', async () => {
  await assert.rejects(core.readShareLink('#c=!!!not base64!!!'), /damaged/);
  await assert.rejects(core.readShareLink('#c=A'), /damaged/);
  const link = await validLink();
  const c = new URLSearchParams(link.slice(1)).get('c');
  const bytes = Buffer.from(c, 'base64url');
  await assert.rejects(core.readShareLink(`#c=${b64url(bytes.subarray(0, bytes.length >> 1))}`), /damaged or cut short/);
  await assert.rejects(core.readShareLink(`#c=${b64url(new Uint8Array(64).fill(0xff))}`), /damaged or cut short/);
});

test('settings: oversize, not JSON, bad names and source', async () => {
  const c = new URLSearchParams((await validLink()).slice(1)).get('c');
  const big = { n: [], s: 'x'.repeat(LIMITS.metaBytes) };
  await assert.rejects(core.readShareLink(`#c=${c}&m=${metaParam(big)}`), /too large/);
  await assert.rejects(core.readShareLink(`#c=${c}&m=${b64url(Buffer.from('{nope'))}`), /settings are damaged/);
  await assert.rejects(core.readShareLink(`#c=${c}&m=${metaParam([1])}`), /not valid/);
  await assert.rejects(core.readShareLink(`#c=${c}&m=${metaParam({ n: 'abc' })}`), /channel names are not valid/);
  await assert.rejects(core.readShareLink(`#c=${c}&m=${metaParam({ n: Array(9).fill('x') })}`), RangeError);
  await assert.rejects(core.readShareLink(`#c=${c}&m=${metaParam({ n: ['x'.repeat(65)] })}`), RangeError);
  await assert.rejects(core.readShareLink(`#c=${c}&m=${metaParam({ n: [5] })}`), RangeError);
  await assert.rejects(core.readShareLink(`#c=${c}&m=${metaParam({ s: 'x'.repeat(61) })}`), RangeError);
});

test('decoders: unknown and invalid ones are dropped and counted', async () => {
  const link = await validLink({
    d: [['uart', { ch: 0, baud: 9600 }], ['nope', {}], ['constructor', {}], ['uart', { baud: -1 }], ['i2c', { scl: 2, sda: 2 }], 'junk', ['spi', null]],
  });
  const r = await core.readShareLink(link);
  assert.deepEqual(r.decoders.map((d) => d.type), ['uart']);
  assert.equal(r.decoders[0].cfg.baud, 9600);
  assert.equal(r.dropped, 6);
  r.capture.free();
});

test('view: non-finite or non-positive values are left out', () => {
  const view = (v) => checkShareMeta({ v }).view;
  assert.deepEqual(view([10, 2]), { start: 10, spp: 2 });
  assert.equal(view([NaN, 1]), null);
  assert.equal(view([0, Infinity]), null);
  assert.equal(view([0, 0]), null);
  assert.equal(view([0, -1]), null);
  assert.equal(view(['1', 1]), null);
  assert.equal(view([1]), null);
  assert.equal(view(null), null);
  // JSON turns NaN into null, so a NaN in a link arrives as null.
  assert.equal(view(JSON.parse('[null, 1]')), null);
});

test('a link without settings still opens', async () => {
  const c = new URLSearchParams((await validLink()).slice(1)).get('c');
  const r = await core.readShareLink(`c=${c}`);
  assert.equal(r.capture.length > 0, true);
  assert.equal(r.names.length, 8);
  assert.equal(r.source, 'capture');
  assert.equal(r.view, null);
  r.capture.free();
});

test('a VCD Blob over the size limit is rejected without being read', async () => {
  let read = false;
  const file = { name: 'trace.vcd', size: LIMITS.vcdBytes + 1, arrayBuffer: () => { read = true; return new ArrayBuffer(0); } };
  await assert.rejects(core.importVcdFile(file), (e) => e instanceof RangeError && e.message === 'trace.vcd is 64.1 MB; webla opens VCD files up to 64 MB.');
  assert.equal(read, false);
  await assert.rejects(core.importVcdFile(new Blob([new Uint8Array(1)])), Error); // not VCD, but it is read
});

test('a VCD file imports through importVcdFile', async () => {
  const cap = core.demo();
  const text = cap.exportVcd(8);
  cap.free();
  const { capture, names: n } = await core.importVcdFile(new Blob([text]));
  assert.ok(capture.length > 0);
  assert.ok(Array.isArray(n));
  capture.free();
});

for (const [name, make] of [['demo', (c) => c.demo()], ['sensors', (c) => c.demoSensors()]]) {
  test(`round trip of the ${name} capture through makeShareLink and readShareLink`, async () => {
    const cap = make(core);
    const state = {
      names,
      source: `Demo ${name}`,
      decoders: [{ type: 'uart', cfg: { ch: 1, baud: 9600, dataBits: 8, parity: 0, stopBits: 1, invert: false } }, { type: 'i2c', cfg: { scl: 0, sda: 1 } }],
      view: { start: 12, spp: 0.5 },
    };
    const url = await core.makeShareLink(cap, state, 'https://example.test/webla/');
    assert.ok(url.startsWith('https://example.test/webla/#c='));
    const r = await core.readShareLink(url.slice(url.indexOf('#')));
    assert.equal(r.capture.length, cap.length);
    assert.equal(r.capture.samplerate, cap.samplerate);
    for (const i of [0, 1, cap.length >> 1, cap.length - 1]) assert.equal(r.capture.sample(i), cap.sample(i));
    assert.deepEqual(r.names, names);
    assert.equal(r.source, state.source);
    assert.deepEqual(r.decoders, state.decoders);
    assert.deepEqual(r.view, state.view);
    assert.equal(r.dropped, 0);
    r.capture.free();
    cap.free();
  });
}

test('makeShareLink throws a RangeError with the size when the link is too long', async () => {
  const cap = core.newCapture(1_000_000);
  cap.append(randomFillSync(new Uint8Array(6_000_000))); // random samples barely compress
  await assert.rejects(core.makeShareLink(cap, { names, source: 's', decoders: [], view: { start: 0, spp: 1 } }, 'https://x.test/'), (e) => e instanceof RangeError && /\d+ KB link/.test(e.message));
  cap.free();
});
