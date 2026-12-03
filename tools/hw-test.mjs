// Capture from a real FX2 analyser with the page's own driver and core,
// through node-usb's WebUSB implementation (no browser, no chooser).
//
//   cd tools && npm install usb      (once)
//   node tools/hw-test.mjs --rate 4e6 --samples 8e6 [--out capture.vcd]
//
// Prints firmware version, throughput (real time vs wall time) and, per
// channel, the edge count and mean period, so a known signal on any pin
// (a PWM, a timer tick) can be checked against what it should be.
import { readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { Fx2Lafw } from '../web/src/fx2lafw.js';
import { Core } from '../web/src/core.js';

const require = createRequire(new URL('./package.json', import.meta.url));
const { WebUSB } = require('usb');

const arg = (name, dflt) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const rate = Number(arg('rate', 4e6));
const samples = Number(arg('samples', 8e6));
const out = arg('out', null);
const transferSize = arg('size', null) ? Number(arg('size')) : undefined;
const inflight = arg('inflight', null) ? Number(arg('inflight')) : undefined;

const usb = new WebUSB({ allowAllDevices: true });
let [dev] = await Fx2Lafw.known(usb);
if (!dev) {
  console.error('No FX2 analyser found (is it plugged in, and is sigrok-cli or PulseView holding it?)');
  process.exit(1);
}
console.log(`found ${dev.id}, firmware loaded: ${dev.hasFirmware}`);
if (!dev.hasFirmware) {
  const fw = new Uint8Array(await readFile(new URL(`../web/firmware/${dev.firmwareName}`, import.meta.url)));
  await dev.loadFirmware(fw);
  dev = await dev.waitForFirmware();
  if (!dev) {
    console.error('analyser did not come back after the firmware upload');
    process.exit(1);
  }
  console.log('firmware uploaded, device re-enumerated');
}
console.log('fx2lafw', await dev.info());

const wasm = await readFile(new URL('../web/core.wasm', import.meta.url));
const { instance } = await WebAssembly.instantiate(wasm, {});
const core = new Core(instance.exports);
const cap = core.newCapture(rate, samples);

const t0 = performance.now();
const { received, seconds } = await dev.capture({ samplerate: rate, samples, transferSize, inflight, onData: (c) => cap.append(c) });
const wall = (performance.now() - t0) / 1000;
console.log(
  `captured ${received.toLocaleString()} samples at ${rate / 1e6} MHz: ${(received / rate).toFixed(3)} s of signal in ${seconds.toFixed(3)} s (${wall.toFixed(3)} s incl. setup)`,
);

for (let ch = 0; ch < 8; ch++) {
  const mask = 1 << ch;
  let pos = 0;
  let edges = 0;
  let first = -1;
  let last = -1;
  while (true) {
    const next = cap.find(mask, cap.sample(pos) & mask, pos, true);
    if (next < 0) break;
    edges++;
    if (first < 0) first = next;
    last = next;
    pos = next;
  }
  const level = cap.sample(0) & mask ? 'high' : 'low';
  const period = edges > 2 ? ((last - first) / ((edges - 1) / 2)) / rate : null;
  console.log(
    `D${ch} (CH${ch + 1}): ${edges} edges${period ? `, mean period ${(period * 1e6).toFixed(2)} us (${(1 / period).toFixed(2)} Hz)` : `, steady ${level}`}`,
  );
}
if (out) {
  await writeFile(out, cap.exportVcd(8));
  console.log(`wrote ${out}`);
}
process.exit(0);
