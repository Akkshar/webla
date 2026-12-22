// WebUSB driver for Cypress FX2 logic analysers running sigrok's fx2lafw
// firmware (the common "24 MHz 8 channel" Saleae Logic clones).
//
// Written from the protocol, not ported: the FX2 boots with no firmware,
// so we load fx2lafw into its RAM through the chip's built-in 0xA0 vendor
// request, wait for it to re-enumerate, then start sampling with one
// vendor request and stream bytes from bulk endpoint 2. One byte per
// sample, bit n = channel n.
//
// Works with any WebUSB implementation that has the browser's API shape,
// including node-usb's `WebUSB` class (tools/hw-test.mjs).

export const FILTERS = [
  { vendorId: 0x0925, productId: 0x3881 }, // Saleae Logic and its clones
  { vendorId: 0x1d50, productId: 0x608c }, // generic fx2lafw
];

export const FIRMWARE = {
  '0925:3881': 'fx2lafw-saleae-logic.fw',
  '1d50:608c': 'fx2lafw-sigrok-fx2-8ch.fw',
};

// Rates the firmware can produce from its 48 MHz or 30 MHz clock.
export const RATES = [
  20e3, 25e3, 50e3, 100e3, 200e3, 250e3, 500e3,
  1e6, 2e6, 3e6, 4e6, 6e6, 8e6, 12e6, 16e6, 24e6,
];

const MAX_FILE = 64 * 1024; // largest firmware file we read at all
const MAX_IMAGE = 16 * 1024; // the FX2's code RAM
const NOT_FIRMWARE = "That file isn't fx2lafw firmware (expected a .fw or .ihx file up to 16 KB).";

/**
 * Check a firmware file and return its image. `.fw` is a raw image; `.ihx` is
 * Intel HEX with data (00) and end-of-file (01) records only, every checksum
 * verified and every byte inside the 16 KiB image. Nothing is fetched or sent
 * anywhere: the caller reads the file locally and hands us the bytes.
 * @param {string} name file name, for its extension
 * @param {Uint8Array} bytes file contents
 * @returns {Uint8Array}
 */
export function parseFirmware(name, bytes) {
  const ext = /\.(fw|ihx)$/i.exec(String(name))?.[1].toLowerCase();
  if (!ext || bytes.length > MAX_FILE) throw new Error(NOT_FIRMWARE);
  if (ext === 'fw') {
    if (bytes.length === 0 || bytes.length > MAX_IMAGE) throw new Error(NOT_FIRMWARE);
    return Uint8Array.from(bytes);
  }

  const image = new Uint8Array(MAX_IMAGE);
  let end = 0;
  let sawEof = false;
  const bad = (n, why) => new Error(`${NOT_FIRMWARE} (Intel HEX line ${n}: ${why}.)`);
  const lines = new TextDecoder('ascii').decode(bytes).split(/\r\n|\n|\r/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line) continue;
    const n = i + 1;
    if (sawEof) throw bad(n, 'data after the end record');
    if (!/^:([0-9a-fA-F]{2})+$/.test(line)) throw bad(n, 'not a HEX record');
    const rec = Uint8Array.from(line.slice(1).match(/../g), (h) => parseInt(h, 16));
    const [len, hi, lo, type] = rec;
    if (rec.length !== len + 5) throw bad(n, 'wrong length');
    if (rec.reduce((a, b) => a + b, 0) & 0xff) throw bad(n, 'bad checksum');
    if (type === 1) {
      if (len !== 0) throw bad(n, 'end record has data');
      sawEof = true;
    } else if (type === 0) {
      const addr = (hi << 8) | lo;
      if (addr + len > MAX_IMAGE) throw bad(n, 'address outside the 16 KB image');
      image.set(rec.subarray(4, 4 + len), addr);
      end = Math.max(end, addr + len);
    } else {
      throw bad(n, `unsupported record type ${type}`);
    }
  }
  if (!sawEof || end === 0) throw bad(lines.length, 'missing data or end record');
  return image.slice(0, end);
}

const REQ_FIRMWARE = 0xa0; // FX2 boot ROM: read/write internal RAM
const CPUCS = 0xe600; // FX2 CPU control register: 1 = hold in reset
const CMD_GET_FW_VERSION = 0xb0;
const CMD_START = 0xb1;
const CMD_GET_REVID = 0xb2;
const FLAG_CLK_48MHZ = 1 << 6;
const MAX_DELAY = 6 * 256;
const DATA_ENDPOINT = 2;

/** Clock source and divider for a sample rate, as fx2lafw expects them. */
export function timing(samplerate) {
  for (const [clock, flags] of [[48e6, FLAG_CLK_48MHZ], [30e6, 0]]) {
    if (clock % samplerate === 0) {
      const delay = clock / samplerate - 1;
      if (delay > 0 && delay <= MAX_DELAY) return { flags, delay };
    }
  }
  throw new Error(`${samplerate} Hz is not a rate this analyser can sample at`);
}

const key = (d) => `${d.vendorId.toString(16).padStart(4, '0')}:${d.productId.toString(16).padStart(4, '0')}`;
const matches = (d) => FILTERS.some((f) => f.vendorId === d.vendorId && f.productId === d.productId);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export class Fx2Lafw {
  /** @param {USBDevice} device */
  constructor(device, usb = globalThis.navigator?.usb) {
    this.dev = device;
    this.usb = usb;
  }

  static supported(usb = globalThis.navigator?.usb) {
    return !!usb;
  }

  /** Ask the user to pick an analyser (needs a click in browsers). */
  static async request(usb = navigator.usb) {
    return new Fx2Lafw(await usb.requestDevice({ filters: FILTERS }), usb);
  }

  /** Analysers this page already has permission for. */
  static async known(usb = navigator.usb) {
    return (await usb.getDevices()).filter(matches).map((d) => new Fx2Lafw(d, usb));
  }

  get id() {
    return key(this.dev);
  }

  get firmwareName() {
    return FIRMWARE[this.id];
  }

  /** fx2lafw reports manufacturer "sigrok", product "fx2lafw". */
  get hasFirmware() {
    return this.dev.manufacturerName === 'sigrok' && this.dev.productName === 'fx2lafw';
  }

  async open() {
    if (!this.dev.opened) await this.dev.open();
    if (this.dev.configuration === null) await this.dev.selectConfiguration(1);
    await this.dev.claimInterface(0);
  }

  async close() {
    try {
      if (this.dev.opened) await this.dev.close();
    } catch {
      /* already gone */
    }
  }

  async #out(request, value, data) {
    const r = await this.dev.controlTransferOut(
      { requestType: 'vendor', recipient: 'device', request, value, index: 0 },
      data,
    );
    if (r.status !== 'ok') throw new Error(`control request 0x${request.toString(16)} failed: ${r.status}`);
  }

  async #in(request, length) {
    const r = await this.dev.controlTransferIn(
      { requestType: 'vendor', recipient: 'device', request, value: 0, index: 0 },
      length,
    );
    if (r.status !== 'ok') throw new Error(`control request 0x${request.toString(16)} failed: ${r.status}`);
    return new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength);
  }

  /**
   * Load firmware into the FX2's RAM and let it boot. The device then
   * disconnects and comes back as a new USB device; use `waitForFirmware`.
   * @param {Uint8Array} image raw .fw image from sigrok-firmware-fx2lafw
   */
  async loadFirmware(image) {
    if (image.length > MAX_IMAGE) throw new Error(NOT_FIRMWARE);
    await this.open();
    await this.#out(REQ_FIRMWARE, CPUCS, new Uint8Array([1]));
    for (let off = 0; off < image.length; off += 4096) {
      await this.#out(REQ_FIRMWARE, off, image.subarray(off, off + 4096));
    }
    try {
      await this.#out(REQ_FIRMWARE, CPUCS, new Uint8Array([0]));
    } catch {
      /* some hosts see the reset release fail as the chip drops off the bus */
    }
    await this.close();
  }

  /**
   * After `loadFirmware`, wait for the re-enumerated analyser. Returns null
   * if the browser did not carry the permission over (then ask again).
   */
  async waitForFirmware(timeoutMs = 6000) {
    const until = Date.now() + timeoutMs;
    while (Date.now() < until) {
      await sleep(300);
      for (const d of await Fx2Lafw.known(this.usb)) {
        if (d.hasFirmware) return d;
      }
    }
    return null;
  }

  async info() {
    await this.open();
    const [major, minor] = await this.#in(CMD_GET_FW_VERSION, 2);
    const [revid] = await this.#in(CMD_GET_REVID, 1);
    return { major, minor, revid };
  }

  /**
   * Stream `samples` samples at `samplerate`.
   * @param {{samplerate:number, samples:number, onData:(chunk:Uint8Array)=>void,
   *          signal?:AbortSignal, onProgress?:(n:number)=>void}} opts
   * @returns {Promise<{received:number, seconds:number}>}
   */
  async capture({ samplerate, samples, onData, signal, onProgress, transferSize, inflight: queued }) {
    const { flags, delay } = timing(samplerate);
    await this.open();
    const { major } = await this.info();
    if (major !== 1) throw new Error(`fx2lafw firmware ${major}.x is not supported (need 1.x)`);

    // About 10 ms of data per transfer, a multiple of 512, with up to
    // ~300 ms queued so short browser stalls don't overflow the FX2's FIFO.
    // transferSize / inflight override this (experiments, platform quirks).
    const size = transferSize
      ? Math.ceil(transferSize / 512) * 512
      : Math.max(16384, Math.ceil((samplerate * 0.01) / 512) * 512);
    const inflight = queued ?? Math.min(32, Math.max(4, Math.ceil((samplerate * 0.3) / size)));
    const readTimeout = Math.max(1500, (size / samplerate) * 1000 + 1000);

    let t0 = performance.now();
    let received = 0;
    let failure = null;
    let stopped = false;
    let finish;
    const done = new Promise((resolve) => {
      finish = resolve;
    });

    const pump = async () => {
      await pumpLoop();
      finish();
    };
    const pumpLoop = async () => {
      while (!stopped && received < samples) {
        let r;
        try {
          r = await withTimeout(this.dev.transferIn(DATA_ENDPOINT, size), readTimeout);
        } catch (e) {
          if (!stopped) failure = e;
          stopped = true;
          return;
        }
        if (stopped) return;
        if (r.status !== 'ok') {
          failure = new Error(`USB transfer ended with status ${r.status}`);
          stopped = true;
          return;
        }
        const bytes = new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength);
        const take = Math.min(bytes.length, samples - received);
        if (take > 0) {
          received += take;
          onData(bytes.subarray(0, take));
          onProgress?.(received);
        }
        if (signal?.aborted) stopped = true;
      }
      stopped = true;
    };

    // Queue every read before sampling starts, as libsigrok does: at 24 MHz
    // the FX2's FIFO overflows in under 0.1 ms, and an overflow ends the
    // stream for good. Finish as soon as one pump has the last sample or
    // hits an error; reads still in flight are cancelled by closing.
    Array.from({ length: inflight }, pump);
    await this.#out(CMD_START, 0, new Uint8Array([flags, (delay >> 8) & 0xff, delay & 0xff]));
    t0 = performance.now();
    await done;
    stopped = true;
    const seconds = (performance.now() - t0) / 1000;
    // Stop the stream: transfers still queued in the browser are cancelled
    // when the device is closed; the firmware restarts on the next START.
    await this.close();
    if (failure && received < samples && !signal?.aborted) {
      const err = new Error(
        failure.message === 'timeout'
          ? `The analyser stopped sending after ${received.toLocaleString()} samples.`
          : String(failure.message ?? failure),
      );
      err.received = received;
      throw err;
    }
    return { received, seconds };
  }
}

function withTimeout(promise, ms) {
  let t;
  return Promise.race([
    promise.finally(() => clearTimeout(t)),
    new Promise((_, reject) => {
      t = setTimeout(() => reject(new Error('timeout')), ms);
    }),
  ]);
}
