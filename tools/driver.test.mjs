// node --test tools/   (no hardware needed)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { timing, RATES, Fx2Lafw, FILTERS, parseFirmware } from '../web/src/fx2lafw.js';

/** Intel HEX record with a correct checksum. */
function hex(addr, type, data = []) {
  const body = [data.length, addr >> 8, addr & 0xff, type, ...data];
  const sum = (256 - (body.reduce((a, b) => a + b, 0) & 0xff)) & 0xff;
  return ':' + [...body, sum].map((b) => b.toString(16).padStart(2, '0')).join('').toUpperCase();
}
const text = (s) => new TextEncoder().encode(s);
const EOF = hex(0, 1);

test('.ihx parses to the same bytes as the matching .fw', () => {
  const fw = Uint8Array.from({ length: 300 }, (_, i) => (i * 7) & 0xff);
  const lines = [];
  for (let off = 0; off < fw.length; off += 16) lines.push(hex(off, 0, [...fw.subarray(off, off + 16)]));
  const ihx = parseFirmware('x.ihx', text([...lines, EOF, ''].join('\r\n')));
  assert.deepEqual(ihx, fw);
  assert.deepEqual(parseFirmware('x.FW', fw), fw);
});

test('firmware files with a bad checksum, record type, address, size or extension are refused', () => {
  const bad = hex(0, 0, [1, 2, 3]).slice(0, -2) + '00';
  assert.throws(() => parseFirmware('x.ihx', text(`${bad}\n${EOF}`)), /checksum/);
  assert.throws(() => parseFirmware('x.ihx', text(`${hex(0, 4, [0, 0])}\n${EOF}`)), /record type 4/);
  assert.throws(() => parseFirmware('x.ihx', text(`${hex(0x3fff, 0, [1, 2])}\n${EOF}`)), /outside/);
  assert.throws(() => parseFirmware('x.ihx', text(hex(0, 0, [1]))), /missing/);
  assert.throws(() => parseFirmware('x.fw', new Uint8Array(16 * 1024 + 1)), /fx2lafw firmware/);
  assert.throws(() => parseFirmware('x.fw', new Uint8Array(64 * 1024 + 1)), /fx2lafw firmware/);
  assert.throws(() => parseFirmware('x.bin', new Uint8Array(100)), /\.fw or \.ihx/);
});

test('loadFirmware refuses an image over 16 KiB before touching the device', async () => {
  const dev = fakeDevice({ firmware: false });
  await assert.rejects(new Fx2Lafw(dev, {}).loadFirmware(new Uint8Array(16 * 1024 + 1)), /fx2lafw firmware/);
  assert.equal(dev.log.length, 0);
});

test('USB filters are exactly the two known analysers, and request() passes them unchanged', async () => {
  assert.deepEqual(FILTERS, [
    { vendorId: 0x0925, productId: 0x3881 },
    { vendorId: 0x1d50, productId: 0x608c },
  ]);
  let asked;
  const usb = { requestDevice: async (o) => ((asked = o), fakeDevice()) };
  await Fx2Lafw.request(usb);
  assert.deepEqual(asked, { filters: FILTERS });
});

test('every advertised rate maps to a valid clock and divider', () => {
  for (const r of RATES) {
    const { flags, delay } = timing(r);
    const clock = flags ? 48e6 : 30e6;
    assert.equal(clock / (delay + 1), r, `${r} Hz`);
    assert.ok(delay >= 1 && delay <= 1536);
  }
});

test('24 MHz uses the 48 MHz clock with divider 2; 20 kHz needs the 30 MHz clock', () => {
  assert.deepEqual(timing(24e6), { flags: 64, delay: 1 });
  assert.deepEqual(timing(20e3), { flags: 0, delay: 1499 });
});

test('rates the FX2 cannot make are refused', () => {
  assert.throws(() => timing(48e6));
  assert.throws(() => timing(7e6));
  assert.throws(() => timing(10e3));
});

/** A fake USB device that records control transfers and serves bulk data. */
function fakeDevice({ firmware = true, chunks = 3, chunkSize = 16384 } = {}) {
  const log = [];
  let sent = 0;
  return {
    log,
    vendorId: 0x0925,
    productId: 0x3881,
    manufacturerName: firmware ? 'sigrok' : null,
    productName: firmware ? 'fx2lafw' : null,
    opened: false,
    configuration: null,
    async open() {
      this.opened = true;
    },
    async close() {
      this.opened = false;
    },
    async selectConfiguration() {
      this.configuration = {};
    },
    async claimInterface() {},
    async controlTransferOut(setup, data) {
      log.push(['out', setup.request, setup.value, [...data]]);
      return { status: 'ok' };
    },
    async controlTransferIn(setup, len) {
      log.push(['in', setup.request, len]);
      const bytes = setup.request === 0xb0 ? [1, 4] : [2];
      return { status: 'ok', data: new DataView(new Uint8Array(bytes).buffer) };
    },
    async transferIn(ep, len) {
      assert.equal(ep, 2);
      if (sent >= chunks) return new Promise(() => {}); // device goes quiet
      sent++;
      const buf = new Uint8Array(Math.min(len, chunkSize)).fill(sent);
      return { status: 'ok', data: new DataView(buf.buffer) };
    },
  };
}

test('firmware upload holds the CPU in reset, writes 4 KiB blocks, then releases it', async () => {
  const dev = fakeDevice({ firmware: false });
  const fw = new Uint8Array(8120).map((_, i) => i & 0xff);
  await new Fx2Lafw(dev, {}).loadFirmware(fw);
  const outs = dev.log.filter((l) => l[0] === 'out');
  assert.deepEqual(outs[0], ['out', 0xa0, 0xe600, [1]]);
  assert.deepEqual(outs.slice(1, -1).map((l) => [l[2], l[3].length]), [[0, 4096], [4096, 4024]]);
  assert.deepEqual(outs.at(-1), ['out', 0xa0, 0xe600, [0]]);
});

test('capture sends START with flags and big-endian divider, and stops at the sample count', async () => {
  const dev = fakeDevice({ chunks: 10 });
  const got = [];
  const res = await new Fx2Lafw(dev, {}).capture({ samplerate: 1e6, samples: 40000, onData: (c) => got.push(c.length) });
  const start = dev.log.find((l) => l[0] === 'out' && l[1] === 0xb1);
  assert.deepEqual(start[3], [64, 0, 47]); // 48 MHz / (47 + 1) = 1 MHz
  assert.equal(res.received, 40000);
  assert.equal(got.reduce((a, b) => a + b, 0), 40000);
});

test('a device that stops sending is reported with the sample count', async () => {
  const dev = fakeDevice({ chunks: 2 });
  await assert.rejects(
    new Fx2Lafw(dev, {}).capture({ samplerate: 1e6, samples: 1e6, onData: () => {} }),
    (e) => e.received === 32768 && /stopped sending after 32,768 samples/.test(e.message),
  );
});
