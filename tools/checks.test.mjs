import { test } from 'node:test';
import assert from 'node:assert/strict';
import { RATES } from '../web/src/fx2lafw.js';
import { Core, Capture, LIMITS, DECODERS, checkDecoder, checkCaptureSettings } from '../web/src/core.js';

const ok = (type, cfg) => assert.doesNotThrow(() => checkDecoder(type, cfg), JSON.stringify(cfg));
const bad = (type, cfg) => assert.throws(() => checkDecoder(type, cfg), RangeError, JSON.stringify(cfg));

test('every decoder accepts its own defaults', () => {
  for (const [type, d] of Object.entries(DECODERS)) {
    assert.ok(d.name);
    assert.deepEqual(checkDecoder(type, {}), checkDecoder(type, d.defaults));
  }
});

test('DECODERS.ranges match what checkDecoder enforces', () => {
  for (const [type, d] of Object.entries(DECODERS)) {
    assert.ok(Object.keys(d.ranges).length > 0, type);
    for (const [key, [lo, hi]] of Object.entries(d.ranges)) {
      assert.ok(key in d.defaults, `${type}.${key} has a default`);
      const base = type === 'i2c' ? { scl: 3, sda: 4 } : {}; // SCL and SDA must differ
      const step = key === 'samplePoint' ? 0.01 : 1;
      ok(type, { ...base, [key]: lo });
      ok(type, { ...base, [key]: hi });
      bad(type, { ...base, [key]: lo - step });
      bad(type, { ...base, [key]: hi + step });
    }
  }
});

test('unknown decoders and missing settings', () => {
  bad('nope', {});
  bad('constructor', {});
  bad('uart', null);
  bad('uart', undefined);
});

test('uart ranges, both edges', () => {
  ok('uart', { baud: 50 });
  ok('uart', { baud: 20e6 });
  ok('uart', { ch: 7, dataBits: 5, parity: 2, stopBits: 2 });
  for (const baud of [49, 20e6 + 1, 0, -9600, 9600.5, NaN, Infinity, -Infinity, '9600', null]) bad('uart', { baud });
  for (const dataBits of [4, 10, 8.5]) bad('uart', { dataBits });
  for (const parity of [-1, 3]) bad('uart', { parity });
  for (const stopBits of [0, 3]) bad('uart', { stopBits });
  for (const ch of [-1, 8, 255, 1.5, NaN]) bad('uart', { ch });
});

test('i2c ranges', () => {
  ok('i2c', { scl: 0, sda: 7 });
  ok('i2c', { scl: 7, sda: 0 });
  bad('i2c', { scl: 2, sda: 2 });
  bad('i2c', { scl: 8, sda: 0 });
  bad('i2c', { scl: 0, sda: 255 });
  bad('i2c', { scl: -1, sda: 0 });
});

test('spi ranges', () => {
  ok('spi', { mode: 0, bits: 1 });
  ok('spi', { mode: 3, bits: 32, mosi: 255, miso: 255, cs: 255 });
  for (const mode of [-1, 4, 1.5]) bad('spi', { mode });
  for (const bits of [0, 33, 8.5]) bad('spi', { bits });
  bad('spi', { clk: 8 });
  bad('spi', { clk: 255 });
  for (const key of ['mosi', 'miso', 'cs']) {
    ok('spi', { [key]: 7 });
    bad('spi', { [key]: 8 });
    bad('spi', { [key]: -1 });
  }
});

test('onewire and ws2812 channels', () => {
  for (const type of ['onewire', 'ws2812']) {
    ok(type, { ch: 0 });
    ok(type, { ch: 7 });
    bad(type, { ch: 8 });
    bad(type, { ch: 255 });
    bad(type, { ch: -1 });
  }
});

test('can ranges, both edges', () => {
  ok('can', { bitrate: 10e3, samplePoint: 0.5 });
  ok('can', { bitrate: 1e6, samplePoint: 0.9 });
  for (const bitrate of [9999, 1e6 + 1, 0, 500e3 + 0.5, NaN, Infinity]) bad('can', { bitrate });
  for (const samplePoint of [0.49, 0.91, NaN, Infinity, '0.75']) bad('can', { samplePoint });
  bad('can', { ch: 8 });
});

test('checked copies are normalised and independent', () => {
  const input = { ch: 1, baud: 9600, extra: 'x', invert: 1 };
  const out = checkDecoder('uart', input);
  assert.deepEqual(out, { ch: 1, baud: 9600, dataBits: 8, parity: 0, stopBits: 1, invert: true });
  assert.notEqual(out, input);
  assert.equal(input.extra, 'x');
});

test('capture settings', () => {
  const max = LIMITS.samples[1];
  assert.equal(max, 128 * 1024 * 1024);
  for (const samplerate of RATES) {
    assert.deepEqual(checkCaptureSettings({ samplerate, samples: 1, pre: 0 }), { samplerate, samples: 1, pre: 0 });
  }
  assert.deepEqual(checkCaptureSettings({ samplerate: 1e6, samples: max, pre: max }), { samplerate: 1e6, samples: max, pre: max });
  const base = { samplerate: 1e6, samples: 1000, pre: 100 };
  for (const samplerate of [0, -1e6, 1.5e6, NaN, Infinity, '1000000', 48e6]) {
    assert.throws(() => checkCaptureSettings({ ...base, samplerate }), RangeError, String(samplerate));
  }
  for (const samples of [0, -1, max + 1, 1.5, NaN, Infinity, '10']) {
    assert.throws(() => checkCaptureSettings({ ...base, samples }), RangeError, String(samples));
  }
  for (const pre of [-1, 1001, 0.5, NaN, Infinity]) {
    assert.throws(() => checkCaptureSettings({ ...base, pre }), RangeError, String(pre));
  }
  assert.throws(() => checkCaptureSettings(null), RangeError);
});

// A core whose exports record every call and refuse nothing.
function stubCore() {
  const calls = [];
  const x = new Proxy({}, {
    get: (_, name) => (...args) => {
      calls.push(name);
      return 0;
    },
  });
  return { core: { x, text: () => 'refused', mem: new Uint8Array(8), buffer: () => 0 }, calls };
}

test('a freed capture never calls into WASM', () => {
  const { core, calls } = stubCore();
  const cap = new Capture(core, 1234);
  cap.free();
  assert.equal(cap.ptr, 0);
  calls.length = 0;
  const uses = [
    () => cap.length,
    () => cap.samplerate,
    () => cap.duration,
    () => cap.append(new Uint8Array(4)),
    () => cap.columns(0, 1, 4),
    () => cap.sample(0),
    () => cap.find(1, 1, 0),
    () => cap.decodeUart({ ch: 0, baud: 9600 }),
    () => cap.guessBaud(0),
    () => cap.decodeI2c({ scl: 0, sda: 1 }),
    () => cap.decodeSpi({ clk: 0 }),
    () => cap.decodeOnewire({ ch: 0 }),
    () => cap.decodeWs2812({ ch: 0 }),
    () => cap.decodeCan({ ch: 0 }),
    () => cap.measure(0, 0, 10),
    () => cap.nearestEdge(0, 5, 2),
    () => cap.shareBytes(),
    () => cap.exportVcd(),
  ];
  for (const use of uses) assert.throws(use, /freed/, use.toString());
  assert.deepEqual(calls, []);
});

test('decode throws the core message when the core refuses', () => {
  const { core } = stubCore();
  const cap = new Capture(core, 1234);
  assert.throws(() => cap.decodeUart({ ch: 0, baud: 9600 }), { name: 'RangeError', message: 'refused' });
});

test('append throws when the core refuses the commit', () => {
  const { core } = stubCore();
  const cap = new Capture(core, 1234);
  assert.throws(() => cap.append(new Uint8Array(4)), { message: 'refused' });
});

test('newCapture throws the core message when the rate is refused', () => {
  const { core } = stubCore();
  assert.throws(() => Core.prototype.newCapture.call(core, 0, 16), { name: 'RangeError', message: 'refused' });
});

test('decode checks settings before calling the core', () => {
  const { core, calls } = stubCore();
  const cap = new Capture(core, 1234);
  assert.throws(() => cap.decodeUart({ ch: 0, baud: 0 }), RangeError);
  assert.throws(() => cap.decodeI2c({ scl: 1, sda: 1 }), RangeError);
  assert.deepEqual(calls, []);
});
