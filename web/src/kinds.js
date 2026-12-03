// Annotation kinds, mirroring core/src/ann.rs.

const hex = (v, w = 2) => v.toString(16).toUpperCase().padStart(w, '0');
const printable = (v) => (v >= 0x20 && v < 0x7f ? String.fromCharCode(v) : null);
const rgbHex = (v) => `#${hex(v & 0xffffff, 6)}`;
const celsius = (v) => {
  const raw = v & 0x8000 ? (v & 0xffff) - 0x10000 : v & 0xffff;
  return `${(raw / 16).toFixed(2)} °C`;
};

const ROM_CMDS = { 0x33: 'Read ROM', 0x55: 'Match ROM', 0xcc: 'Skip ROM', 0xf0: 'Search ROM', 0xec: 'Alarm search' };
// DS18B20 function commands.
const FN_CMDS = {
  0x44: 'Convert T',
  0xbe: 'Read scratchpad',
  0x4e: 'Write scratchpad',
  0x48: 'Copy scratchpad',
  0xb8: 'Recall E²',
  0xb4: 'Read power supply',
};

/** Display info per kind: short box label, long list label, tone. */
export const KINDS = {
  1: { tone: 'data', box: (v) => printable(v) ?? hex(v), list: (v) => `${hex(v)}${printable(v) ? `  '${printable(v)}'` : ''}` },
  2: { tone: 'error', box: () => 'frame', list: (v) => `framing error (read ${hex(v)})` },
  3: { tone: 'error', box: () => 'parity', list: (v) => `parity error (byte ${hex(v)})` },
  4: { tone: 'error', box: () => 'break', list: () => 'break' },

  10: { tone: 'mark', box: () => 'S', list: () => 'start' },
  11: { tone: 'mark', box: () => 'Sr', list: () => 'repeated start' },
  12: { tone: 'mark', box: () => 'P', list: () => 'stop' },
  13: { tone: 'addr', box: (v) => `W ${hex(v)}`, list: (v) => `write to 0x${hex(v)}` },
  14: { tone: 'addr', box: (v) => `R ${hex(v)}`, list: (v) => `read from 0x${hex(v)}` },
  15: { tone: 'data', box: (v) => hex(v), list: (v) => `data ${hex(v)}` },
  16: { tone: 'ack', box: () => 'A', list: () => 'ack' },
  17: { tone: 'nak', box: () => 'N', list: () => 'nak' },

  20: { tone: 'data', box: (v) => hex(v), list: (v) => `MOSI ${hex(v)}` },
  21: { tone: 'data', box: (v) => hex(v), list: (v) => `MISO ${hex(v)}` },
  22: { tone: 'span', box: () => 'CS', list: () => 'transfer' },

  30: { tone: 'mark', box: () => 'reset', list: () => 'reset' },
  31: { tone: 'ack', box: () => 'presence', list: () => 'device present' },
  32: { tone: 'nak', box: () => 'no device', list: () => 'no presence pulse: no device answered' },
  33: { tone: 'addr', box: (v) => ROM_CMDS[v] ?? hex(v), list: (v) => `ROM command ${hex(v)} ${ROM_CMDS[v] ?? ''}`.trim() },
  34: { tone: 'data', box: (v) => hex(v), list: (v) => `ROM code byte ${hex(v)}` },
  35: { tone: 'addr', box: (v) => FN_CMDS[v] ?? hex(v), list: (v) => `function ${hex(v)} ${FN_CMDS[v] ?? ''}`.trim() },
  36: { tone: 'data', box: (v) => hex(v), list: (v) => `data ${hex(v)}` },
  37: { tone: 'span', box: (v) => celsius(v), list: (v) => `temperature ${celsius(v)}` },
  38: { tone: 'ack', box: () => 'CRC ✓', list: () => 'scratchpad CRC ok' },
  39: { tone: 'error', box: () => 'CRC ✗', list: (v) => `scratchpad CRC wrong (should be ${hex(v)})` },

  40: { tone: 'color', box: (v) => String(v >>> 24), list: (v) => `LED ${v >>> 24}  ${rgbHex(v)}` },
  41: { tone: 'span', box: (v) => `${v} LEDs`, list: (v) => `frame latched (${v} LEDs)` },
  42: { tone: 'error', box: (v) => `${v} bits`, list: (v) => `${v} stray bits before the latch (incomplete LED)` },

  50: { tone: 'addr', box: (v) => `ID ${hex(v, 3)}`, list: (v) => `ID 0x${hex(v, 3)}` },
  51: { tone: 'addr', box: (v) => `ID ${hex(v, 8)}`, list: (v) => `ID 0x${hex(v, 8)} (extended)` },
  52: { tone: 'mark', box: () => 'RTR', list: () => 'remote request' },
  53: { tone: 'span', box: (v) => `DLC ${v}`, list: (v) => `${v} data bytes` },
  54: { tone: 'data', box: (v) => hex(v), list: (v) => `data ${hex(v)}` },
  55: { tone: 'ack', box: () => 'CRC ✓', list: (v) => `CRC 0x${hex(v, 4)} ok` },
  56: { tone: 'error', box: () => 'CRC ✗', list: (v) => `CRC wrong (should be 0x${hex(v, 4)})` },
  57: { tone: 'ack', box: () => 'ACK', list: () => 'acknowledged' },
  58: { tone: 'nak', box: () => 'no ACK', list: () => 'no node acknowledged' },
  59: { tone: 'error', box: () => 'stuff', list: () => 'stuff error: six equal bits' },
  60: { tone: 'error', box: () => 'form', list: () => 'form error: a fixed-form bit was dominant' },
};

export const UART_DATA = 1;
export const WS_LED = 40;
export const rgbOf = (v) => rgbHex(v);

/** Rows each decoder type draws, by row index. */
export const ROWS = {
  uart: ['data', 'errors'],
  i2c: ['bus'],
  spi: ['MOSI', 'MISO', 'CS'],
  onewire: ['bus', 'decoded'],
  ws2812: ['LEDs', 'frames'],
  can: ['frame', 'data', 'errors'],
};

/** Kinds counted as the decoder's main items, and what to call them. */
export const MAIN = {
  uart: { kinds: [1], unit: 'bytes' },
  i2c: { kinds: [13, 14, 15], unit: 'bytes' },
  spi: { kinds: [20], unit: 'words' },
  onewire: { kinds: [33, 34, 35, 36], unit: 'bytes' },
  ws2812: { kinds: [40], unit: 'LEDs' },
  can: { kinds: [50, 51], unit: 'frames' },
};
