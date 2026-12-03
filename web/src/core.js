// Thin wrapper over the Rust core's C ABI (core/src/lib.rs).
//
// WASM memory can grow on any call that allocates, which detaches old
// views, so every access goes through a fresh `mem` view. usize results
// come back as signed i32 and are fixed with `>>> 0`.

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
    return new Capture(this, this.x.wl_capture_new(samplerate, capacity) >>> 0);
  }

  demo() {
    return new Capture(this, this.x.wl_demo() >>> 0);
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

  get length() {
    return this.core.x.wl_capture_len(this.ptr);
  }

  get samplerate() {
    return this.core.x.wl_capture_samplerate(this.ptr);
  }

  get duration() {
    return this.length / this.samplerate;
  }

  /** @param {Uint8Array} bytes */
  append(bytes) {
    const x = this.core.x;
    const p = x.wl_capture_reserve(this.ptr, bytes.length) >>> 0;
    this.core.mem.set(bytes, p);
    x.wl_capture_commit(this.ptr, bytes.length);
  }

  /** (or, and) pairs for `ncols` columns; see Capture::columns in Rust. */
  columns(start, spp, ncols) {
    const p = this.core.buffer(2 * ncols);
    this.core.x.wl_capture_columns(this.ptr, start, spp, ncols, p);
    return this.core.mem.subarray(p, p + 2 * ncols);
  }

  sample(i) {
    const p = this.core.x.wl_capture_data(this.ptr) >>> 0;
    return this.core.mem[p + i];
  }

  /** Next (forward) or previous sample whose masked value differs; -1 if none. */
  find(mask, value, from, forward = true) {
    return this.core.x.wl_capture_find(this.ptr, mask, value, from, forward ? 1 : 0);
  }

  decodeUart({ ch, baud, dataBits = 8, parity = 0, stopBits = 1, invert = false }) {
    const v = this.core.x.wl_decode_uart(this.ptr, ch, baud, dataBits, parity, stopBits, invert ? 1 : 0) >>> 0;
    return new Anns(this.core, v);
  }

  guessBaud(ch) {
    return this.core.x.wl_uart_guess_baud(this.ptr, ch);
  }

  decodeI2c({ scl, sda }) {
    return new Anns(this.core, this.core.x.wl_decode_i2c(this.ptr, scl, sda) >>> 0);
  }

  decodeSpi({ clk, mosi = 255, miso = 255, cs = 255, mode = 0, msbFirst = true, bits = 8, csActiveHigh = false }) {
    const v = this.core.x.wl_decode_spi(this.ptr, clk, mosi, miso, cs, mode, msbFirst ? 1 : 0, bits, csActiveHigh ? 1 : 0) >>> 0;
    return new Anns(this.core, v);
  }

  exportVcd(nch = 8) {
    this.core.x.wl_vcd_export(this.ptr, nch);
    return this.core.text();
  }

  free() {
    if (this.ptr) this.core.x.wl_capture_free(this.ptr);
    this.ptr = 0;
  }
}
