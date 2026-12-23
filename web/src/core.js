// Thin wrapper over the Rust core's C ABI (core/src/lib.rs).
//
// WASM memory can grow on any call that allocates, which detaches old
// views, so every access goes through a fresh `mem` view. usize results
// come back as signed i32 and are fixed with `>>> 0`.

import { LIMITS, checkDecoder, checkShareMeta } from './checks.js';

export { LIMITS, DECODERS, checkDecoder, checkCaptureSettings, checkShareMeta } from './checks.js';

export async function loadCore(url = new URL('../core.wasm', import.meta.url)) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`could not load ${url} (${res.status})`);
  const { instance } = await WebAssembly.instantiateStreaming(res, {});
  return new Core(instance.exports);
}

export class Core {
  constructor(exports) {
    this.x = exports;
    this.scratch = { ptr: 0, len: 0 };
  }

  get mem() {
    return new Uint8Array(this.x.memory.buffer);
  }

  text() {
    const p = this.x.wl_text_ptr() >>> 0;
    const n = this.x.wl_text_len() >>> 0;
    return new TextDecoder().decode(this.mem.slice(p, p + n));
  }

  /** A reusable WASM-side buffer of at least `len` bytes. */
  buffer(len) {
    if (this.scratch.len < len) {
      if (this.scratch.ptr) this.x.wl_free(this.scratch.ptr, this.scratch.len);
      const size = Math.max(len, 4096);
      this.scratch = { ptr: this.x.wl_alloc(size) >>> 0, len: size };
    }
    return this.scratch.ptr;
  }

  newCapture(samplerate, capacity = 0) {
    const ptr = this.x.wl_capture_new(samplerate, capacity) >>> 0;
    if (!ptr) throw new RangeError(this.text());
    return new Capture(this, ptr);
  }

  demo() {
    return new Capture(this, this.x.wl_demo() >>> 0);
  }

  demoSensors() {
    return new Capture(this, this.x.wl_demo_sensors() >>> 0);
  }

  /** Raw bytes of the text buffer (used for binary payloads). */
  bytes() {
    const p = this.x.wl_text_ptr() >>> 0;
    const n = this.x.wl_text_len() >>> 0;
    return this.mem.slice(p, p + n);
  }

  /** @param {Uint8Array} bytes payload from Capture.shareBytes() */
  shareDecode(bytes) {
    const p = this.x.wl_alloc(bytes.length) >>> 0;
    this.mem.set(bytes, p);
    const c = this.x.wl_share_decode(p, bytes.length) >>> 0;
    this.x.wl_free(p, bytes.length);
    if (!c) throw new Error(this.text());
    return new Capture(this, c);
  }

  /** @param {Uint8Array} bytes */
  importVcd(bytes) {
    const p = this.x.wl_alloc(bytes.length) >>> 0;
    this.mem.set(bytes, p);
    const c = this.x.wl_vcd_import(p, bytes.length) >>> 0;
    this.x.wl_free(p, bytes.length);
    const text = this.text();
    if (!c) throw new Error(text);
    return { capture: new Capture(this, c), names: text ? text.split('\n') : [] };
  }

  /**
   * The checked way to open a VCD file the user picked. The size is judged from
   * `file.size` before a byte is read; the core checks again while parsing.
   * @param {Blob | File} file
   */
  async importVcdFile(file) {
    if (file.size > LIMITS.vcdBytes) {
      throw new RangeError(`${file.name ?? 'The file'} is ${mb(file.size)}; webla opens VCD files up to ${mb(LIMITS.vcdBytes)}.`);
    }
    return this.importVcd(new Uint8Array(await file.arrayBuffer()));
  }

  /**
   * The checked way to open a share link. Returns null when `hash` has no `c=`.
   * @param {string} hash location.hash, with or without the leading #
   */
  async readShareLink(hash) {
    const frag = hash.startsWith('#') ? hash.slice(1) : hash;
    if (frag.length > LIMITS.linkChars) throw new RangeError(`This link is ${mb(frag.length)} of text; webla opens links up to ${mb(LIMITS.linkChars)}.`);
    const p = new URLSearchParams(frag);
    const c = p.get('c');
    if (!c) return null;
    const m = p.get('m');

    // Settings first: they are cheap, and a bad one must not leave a capture to free.
    let meta = {};
    if (m) {
      if (m.length > Math.ceil((LIMITS.metaBytes * 4) / 3) + 4) throw new RangeError('The link\'s settings are too large.');
      const bytes = unb64url(m);
      if (bytes.length > LIMITS.metaBytes) throw new RangeError('The link\'s settings are too large.');
      try {
        meta = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes));
      } catch {
        throw new Error('The link\'s settings are damaged.');
      }
    }
    const { names, source, decoders, view, dropped } = checkShareMeta(meta);

    let raw;
    try {
      raw = await inflate(unb64url(c), LIMITS.linkInflated);
    } catch (e) {
      if (e instanceof RangeError) throw e;
      throw new Error('This link is damaged or cut short.');
    }
    return { capture: this.shareDecode(raw), names, source, decoders, view, dropped };
  }

  /**
   * Encodes a capture and the page state as a share link.
   * @param {Capture} capture
   * @param {{names: string[], source: string, decoders: {type: string, cfg: object}[], view: {start: number, spp: number}}} state
   * @param {string} base the page's URL without a fragment
   * @throws {RangeError} when the link would be too long
   */
  async makeShareLink(capture, { names, source, decoders, view }, base) {
    const packed = await pipe(capture.shareBytes(Math.max(1, names.length)), new CompressionStream('deflate-raw'));
    const meta = { n: names, s: source, d: decoders.map((d) => [d.type, d.cfg]), v: [Math.round(view.start), view.spp] };
    const m = b64url(new TextEncoder().encode(JSON.stringify(meta)));
    const url = `${base}#c=${b64url(packed)}&m=${m}`;
    if (url.length > LIMITS.makeLinkChars) {
      throw new RangeError(`This capture needs a ${Math.round(url.length / 1024)} KB link, too long to share. Use Save VCD instead, or share a shorter capture.`);
    }
    return url;
  }
}

// Sizes for messages. Rounded up to 0.1 MB so a size just over a limit never reads as equal to it.
const mb = (n) => (n < 1024 * 1024 ? `${Math.max(1, Math.ceil(n / 1024))} KB` : `${+(Math.ceil((n / 1024 / 1024) * 10) / 10).toFixed(1)} MB`);

async function pipe(bytes, stream) {
  return new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());
}

/** Inflates raw deflate in chunks and stops reading once the output passes `max`. */
async function inflate(bytes, max) {
  const reader = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('deflate-raw')).getReader();
  const chunks = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.length;
    if (total > max) {
      await reader.cancel();
      throw new RangeError(`This link expands to more than ${mb(max)}, which is more than webla opens.`);
    }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let o = 0;
  for (const ch of chunks) {
    out.set(ch, o);
    o += ch.length;
  }
  return out;
}

function b64url(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

function unb64url(str) {
  if (!/^[A-Za-z0-9_-]*$/.test(str) || str.length % 4 === 1) {
    throw new Error('This link is damaged: it is not valid base64.');
  }
  const b = atob(str.replace(/-/g, '+').replace(/_/g, '/'));
  return Uint8Array.from(b, (ch) => ch.charCodeAt(0));
}

/** Struct-of-arrays view of a decoder result, copied out of WASM memory. */
export class Anns {
  constructor(core, vptr) {
    const x = core.x;
    const p = x.wl_anns_ptr(vptr) >>> 0;
    const n = x.wl_anns_len(vptr) >>> 0;
    const dv = new DataView(x.memory.buffer, p, n * 16);
    this.length = n;
    this.start = new Uint32Array(n);
    this.end = new Uint32Array(n);
    this.value = new Uint32Array(n);
    this.kind = new Uint16Array(n);
    this.row = new Uint16Array(n);
    for (let i = 0; i < n; i++) {
      const o = i * 16;
      this.start[i] = dv.getUint32(o, true);
      this.end[i] = dv.getUint32(o + 4, true);
      this.value[i] = dv.getUint32(o + 8, true);
      this.kind[i] = dv.getUint16(o + 12, true);
      this.row[i] = dv.getUint16(o + 14, true);
    }
    x.wl_anns_free(vptr);
    // Per-row index lists sorted by start, for drawing and hit-testing.
    this.byRow = [];
    for (let i = 0; i < n; i++) (this.byRow[this.row[i]] ??= []).push(i);
    for (const list of this.byRow) list?.sort((a, b) => this.start[a] - this.start[b]);
  }
}

export class Capture {
  constructor(core, ptr) {
    this.core = core;
    this.ptr = ptr;
  }

  /** The live pointer; throws once the capture has been freed. */
  get live() {
    if (!this.ptr) throw new Error('this capture has been freed');
    return this.ptr;
  }

  get length() {
    return this.core.x.wl_capture_len(this.live);
  }

  get samplerate() {
    return this.core.x.wl_capture_samplerate(this.live);
  }

  get duration() {
    return this.length / this.samplerate;
  }

  /** @param {Uint8Array} bytes */
  append(bytes) {
    const x = this.core.x;
    const ptr = this.live;
    const p = x.wl_capture_reserve(ptr, bytes.length) >>> 0;
    this.core.mem.set(bytes, p);
    if (!x.wl_capture_commit(ptr, bytes.length)) throw new Error(this.core.text());
  }

  /** (or, and) pairs for `ncols` columns; see Capture::columns in Rust. */
  columns(start, spp, ncols) {
    const ptr = this.live;
    const p = this.core.buffer(2 * ncols);
    this.core.x.wl_capture_columns(ptr, start, spp, ncols, p);
    return this.core.mem.subarray(p, p + 2 * ncols);
  }

  sample(i) {
    const p = this.core.x.wl_capture_data(this.live) >>> 0;
    return this.core.mem[p + i];
  }

  /** Next (forward) or previous sample whose masked value differs; -1 if none. */
  find(mask, value, from, forward = true) {
    return this.core.x.wl_capture_find(this.live, mask, value, from, forward ? 1 : 0);
  }

  /** Wrap a decoder result, or throw the core's message when it refused. */
  anns(v) {
    if (!(v >>> 0)) throw new RangeError(this.core.text());
    return new Anns(this.core, v >>> 0);
  }

  decodeUart(cfg) {
    const { ch, baud, dataBits, parity, stopBits, invert } = checkDecoder('uart', cfg);
    return this.anns(this.core.x.wl_decode_uart(this.live, ch, baud, dataBits, parity, stopBits, invert ? 1 : 0));
  }

  guessBaud(ch) {
    return this.core.x.wl_uart_guess_baud(this.live, ch);
  }

  decodeI2c(cfg) {
    const { scl, sda } = checkDecoder('i2c', cfg);
    return this.anns(this.core.x.wl_decode_i2c(this.live, scl, sda));
  }

  decodeSpi(cfg) {
    const { clk, mosi, miso, cs, mode, msbFirst, bits, csActiveHigh } = checkDecoder('spi', cfg);
    return this.anns(this.core.x.wl_decode_spi(this.live, clk, mosi, miso, cs, mode, msbFirst ? 1 : 0, bits, csActiveHigh ? 1 : 0));
  }

  decodeOnewire(cfg) {
    return this.anns(this.core.x.wl_decode_onewire(this.live, checkDecoder('onewire', cfg).ch));
  }

  decodeWs2812(cfg) {
    return this.anns(this.core.x.wl_decode_ws2812(this.live, checkDecoder('ws2812', cfg).ch));
  }

  decodeCan(cfg) {
    const { ch, bitrate, samplePoint, invert } = checkDecoder('can', cfg);
    return this.anns(this.core.x.wl_decode_can(this.live, ch, bitrate, samplePoint, invert ? 1 : 0));
  }

  /** Timing of one channel over [start, end) samples. */
  measure(ch, start, end) {
    const ptr = this.live;
    const p = this.core.buffer(11 * 8);
    this.core.x.wl_measure(ptr, ch, start, end, p);
    // DataView: the scratch buffer is a byte allocation, not 8-aligned.
    const dv = new DataView(this.core.x.memory.buffer, p, 88);
    const f = (i) => dv.getFloat64(i * 8, true);
    return {
      edges: f(0),
      rising: f(1),
      freq: f(2),
      periodMin: f(3),
      periodMax: f(4),
      duty: f(5),
      highMin: f(6),
      highMax: f(7),
      lowMin: f(8),
      lowMax: f(9),
      startLevel: f(10),
    };
  }

  /** Nearest edge on `ch` within `radius` samples of `at`, or -1. */
  nearestEdge(ch, at, radius) {
    return this.core.x.wl_nearest_edge(this.live, ch, at, radius);
  }

  /** Compact change-list encoding used by share links (not compressed). */
  shareBytes(nch = 8) {
    this.core.x.wl_share_encode(this.live, nch);
    return this.core.bytes();
  }

  exportVcd(nch = 8) {
    this.core.x.wl_vcd_export(this.live, nch);
    return this.core.text();
  }

  free() {
    if (this.ptr) this.core.x.wl_capture_free(this.ptr);
    this.ptr = 0;
  }
}
