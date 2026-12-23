// Range checks for capture and decoder settings. Pure functions with no
// browser or WASM dependency; the Rust core checks the same ranges again
// (core/src/lib.rs, core/src/limits.rs), so neither side trusts the other.
//
// Each check returns a normalised copy of its input or throws a RangeError
// with a message fit to show to the person using the page.

import { RATES } from './fx2lafw.js';

export const LIMITS = {
  channels: 8,
  notConnected: 255,
  baud: [50, 20e6],
  dataBits: [5, 9],
  parity: [0, 2],
  stopBits: [1, 2],
  spiMode: [0, 3],
  spiBits: [1, 32],
  canBitrate: [10e3, 1e6],
  samplePoint: [0.5, 0.9],
  samples: [1, 128 * 1024 * 1024],
  vcdBytes: 64 * 1024 * 1024, // VCD file size, checked before the file is read
  linkChars: 2 * 1024 * 1024, // share link fragment, as text
  makeLinkChars: 1_500_000, // longest link webla itself will make
  linkInflated: 16 * 1024 * 1024, // inflated share payload, enforced while inflating
  metaBytes: 16 * 1024, // share link metadata JSON
  names: 8, // channel names in a link
  nameChars: 64,
  sourceChars: 60,
};

const CH = [0, LIMITS.channels - 1];

// `ranges` maps each numeric setting to [min, max], inclusive. Optional
// channels (SPI MOSI, MISO, CS) also accept LIMITS.notConnected.
export const DECODERS = {
  uart: {
    name: 'UART',
    defaults: { ch: 0, baud: 115200, dataBits: 8, parity: 0, stopBits: 1, invert: false },
    ranges: { ch: CH, baud: LIMITS.baud, dataBits: LIMITS.dataBits, parity: LIMITS.parity, stopBits: LIMITS.stopBits },
  },
  i2c: { name: 'I²C', defaults: { scl: 0, sda: 1 }, ranges: { scl: CH, sda: CH } },
  spi: {
    name: 'SPI',
    defaults: { clk: 0, mosi: 1, miso: 2, cs: 3, mode: 0, msbFirst: true, bits: 8 },
    ranges: { clk: CH, mosi: CH, miso: CH, cs: CH, mode: LIMITS.spiMode, bits: LIMITS.spiBits },
  },
  onewire: { name: '1-Wire', defaults: { ch: 0 }, ranges: { ch: CH } },
  ws2812: { name: 'WS2812', defaults: { ch: 0 }, ranges: { ch: CH } },
  can: {
    name: 'CAN',
    defaults: { ch: 0, bitrate: 500e3, samplePoint: 0.75, invert: false },
    ranges: { ch: CH, bitrate: LIMITS.canBitrate, samplePoint: LIMITS.samplePoint },
  },
};

function whole(label, v, [lo, hi]) {
  if (typeof v !== 'number' || !Number.isInteger(v) || v < lo || v > hi) {
    throw new RangeError(`${label} must be a whole number from ${lo.toLocaleString('en')} to ${hi.toLocaleString('en')}`);
  }
  return v;
}

function channel(label, v, optional = false) {
  if (optional && v === LIMITS.notConnected) return v;
  if (typeof v !== 'number' || !Number.isInteger(v) || v < 0 || v >= LIMITS.channels) {
    throw new RangeError(`${label} channel must be 0 to 7${optional ? ', or 255 for not connected' : ''}`);
  }
  return v;
}

const flag = (v) => Boolean(v);

const CHECKS = {
  uart: (c) => ({
    ch: channel('UART', c.ch),
    baud: whole('Baud rate', c.baud, LIMITS.baud),
    dataBits: whole('Data bits', c.dataBits, LIMITS.dataBits),
    parity: whole('Parity', c.parity, LIMITS.parity),
    stopBits: whole('Stop bits', c.stopBits, LIMITS.stopBits),
    invert: flag(c.invert),
  }),
  i2c: (c) => {
    const scl = channel('SCL', c.scl);
    const sda = channel('SDA', c.sda);
    if (scl === sda) throw new RangeError('SCL and SDA must be different channels');
    return { scl, sda };
  },
  spi: (c) => ({
    clk: channel('Clock', c.clk),
    mosi: channel('MOSI', c.mosi, true),
    miso: channel('MISO', c.miso, true),
    cs: channel('CS', c.cs, true),
    mode: whole('SPI mode', c.mode, LIMITS.spiMode),
    msbFirst: flag(c.msbFirst),
    bits: whole('Word bits', c.bits, LIMITS.spiBits),
    csActiveHigh: flag(c.csActiveHigh),
  }),
  onewire: (c) => ({ ch: channel('1-Wire', c.ch) }),
  ws2812: (c) => ({ ch: channel('WS2812', c.ch) }),
  can: (c) => {
    const [lo, hi] = LIMITS.samplePoint;
    if (typeof c.samplePoint !== 'number' || !(c.samplePoint >= lo && c.samplePoint <= hi)) {
      throw new RangeError(`Sample point must be from ${lo} to ${hi}`);
    }
    return {
      ch: channel('CAN', c.ch),
      bitrate: whole('Bit rate', c.bitrate, LIMITS.canBitrate),
      samplePoint: c.samplePoint,
      invert: flag(c.invert),
    };
  },
};

/** @returns a normalised copy of `cfg`; throws RangeError when a setting is out of range. */
export function checkDecoder(type, cfg) {
  const check = Object.hasOwn(CHECKS, type) ? CHECKS[type] : null;
  if (!check) throw new RangeError(`unknown decoder "${String(type).slice(0, 32)}"`);
  if (cfg === null || typeof cfg !== 'object') throw new RangeError('decoder settings are missing');
  return check({ ...DECODERS[type].defaults, ...cfg });
}

/**
 * Validates the metadata of a share link (already parsed from JSON). Names and
 * source that break the limits throw; decoders that are unknown or out of range
 * are dropped and counted; a bad view is left out.
 * @returns {{names: string[], source: string, decoders: {type: string, cfg: object}[], view: {start: number, spp: number} | null, dropped: number}}
 */
export function checkShareMeta(meta) {
  if (meta === null || typeof meta !== 'object' || Array.isArray(meta)) throw new Error('the link\'s settings are not valid');

  const n = meta.n ?? [];
  if (!Array.isArray(n)) throw new Error('the link\'s channel names are not valid');
  if (n.length > LIMITS.names) throw new RangeError(`the link has more than ${LIMITS.names} channel names`);
  const names = n.map((s) => {
    if (typeof s !== 'string' || s.length > LIMITS.nameChars) throw new RangeError(`channel names must be text of at most ${LIMITS.nameChars} characters`);
    return s;
  });
  while (names.length < LIMITS.names) names.push('');

  const source = meta.s ?? 'capture';
  if (typeof source !== 'string' || source.length > LIMITS.sourceChars) throw new RangeError(`the capture's source must be text of at most ${LIMITS.sourceChars} characters`);

  let dropped = 0;
  const decoders = [];
  const d = meta.d ?? [];
  if (!Array.isArray(d)) throw new Error('the link\'s decoder list is not valid');
  for (const entry of d) {
    const [type, cfg] = Array.isArray(entry) ? entry : [];
    try {
      if (typeof type !== 'string' || !Object.hasOwn(DECODERS, type)) throw new RangeError('unknown decoder');
      decoders.push({ type, cfg: checkDecoder(type, cfg) });
    } catch {
      dropped++;
    }
  }

  let view = null;
  if (Array.isArray(meta.v) && meta.v.length === 2) {
    const [start, spp] = meta.v;
    if (Number.isFinite(start) && Number.isFinite(spp) && spp > 0) view = { start, spp };
  }
  return { names, source, decoders, view, dropped };
}

/** @param {{samplerate: number, samples: number, pre: number}} s */
export function checkCaptureSettings(s) {
  if (s === null || typeof s !== 'object') throw new RangeError('capture settings are missing');
  if (!RATES.includes(s.samplerate)) throw new RangeError('Sample rate is not one the analyser can produce');
  const samples = whole('Capture length', s.samples, LIMITS.samples);
  const pre = whole('Pre-trigger length', s.pre, [0, samples]);
  return { samplerate: s.samplerate, samples, pre };
}
