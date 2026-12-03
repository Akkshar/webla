// Annotation kinds, mirroring core/src/ann.rs.

const hex = (v, w = 2) => v.toString(16).toUpperCase().padStart(w, '0');
const printable = (v) => (v >= 0x20 && v < 0x7f ? String.fromCharCode(v) : null);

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
};

export const UART_DATA = 1;

/** Rows each decoder type draws, by row index. */
export const ROWS = {
  uart: ['data', 'errors'],
  i2c: ['bus'],
  spi: ['MOSI', 'MISO', 'CS'],
};
