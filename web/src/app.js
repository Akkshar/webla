import { loadCore, checkCaptureSettings } from './core.js';
import { Scope, fmtRate, fmtTime } from './scope.js';
import { Fx2Lafw, RATES, parseFirmware } from './fx2lafw.js';
import { KINDS, MAIN, ROWS, UART_DATA, WS_LED, rgbOf } from './kinds.js';
import { Trigger } from './trigger.js';
import { WIRES } from './scope.js';

const $ = (s) => document.querySelector(s);
const DEMOS = {
  buses: {
    source: 'Demo: serial buses',
    load: (core) => core.demo(),
    names: ['UART TX', 'I²C SCL', 'I²C SDA', 'SPI SCK', 'SPI MOSI', 'SPI MISO', 'SPI CS#', 'PWM 1 kHz'],
    decoders: [
      ['uart', { ch: 0, baud: 115200 }],
      ['i2c', { scl: 1, sda: 2 }],
      ['spi', { clk: 3, mosi: 4, miso: 5, cs: 6 }],
    ],
  },
  sensors: {
    source: 'Demo: sensors and LEDs',
    load: (core) => core.demoSensors(),
    names: ['1-Wire DQ (DS18B20)', 'WS2812 DIN', 'CAN RX 500k', 'Button', '', '', '', ''],
    decoders: [
      ['onewire', { ch: 0 }],
      ['ws2812', { ch: 1 }],
      ['can', { ch: 2, bitrate: 500e3 }],
    ],
  },
};
const DEPTHS = [1e6, 2e6, 5e6, 10e6, 20e6, 50e6, 100e6];
const RESULT_LIMIT = 2000;
// WinUSB leaves gaps between reads; the FX2's 2 KB FIFO overflows above
// this rate (measured 2026-12-03 in Chrome and node-usb: 6 MHz clean,
// 8 MHz and up stop early). Other platforms queue reads without gaps.
const IS_WINDOWS = /Windows/.test(navigator.userAgent);
const WINDOWS_MAX_RATE = 6e6;
const PRE_TRIGGER = 0.1; // share of a triggered capture taken from before the edge

const state = {
  core: null,
  capture: null,
  channels: [],
  source: '',
  device: null,
  abort: null,
  stoppedByUser: false,
  unplugged: false,
  pendingHash: null,
  firmware: null,
  decoders: [],
  selected: null,
  nextId: 1,
};

const scope = new Scope({ ruler: $('#ruler'), lanes: $('#lanes'), readout: $('#readout') });

// ---- status line --------------------------------------------------------

function status(text, { error = false, action } = {}) {
  const el = $('#status');
  el.replaceChildren();
  const span = document.createElement('span');
  span.textContent = text;
  if (error) span.className = 'error';
  el.append(span);
  if (action) {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = action.label;
    b.addEventListener('click', action.run);
    el.append(b);
  }
}

function fmtSamples(n) {
  if (n >= 1e6) return `${(n / 1e6).toFixed(1).replace(/\.0$/, '')} M`;
  if (n >= 1e3) return `${(n / 1e3).toFixed(1).replace(/\.0$/, '')} k`;
  return n.toLocaleString();
}

function setCapturing(active) {
  $('#run').disabled = active;
  $('#stop').disabled = !active;
  $('#connect').disabled = active || !Fx2Lafw.supported();
  $('#demo').disabled = active;
  for (const b of document.querySelectorAll('[data-demo]')) b.disabled = active;
  $('#open').disabled = active;
  const openLabel = $('label[for="open"]');
  openLabel.classList.toggle('is-disabled', active);
  openLabel.setAttribute('aria-disabled', String(active));
  $('#share').disabled = active || !state.capture;
  $('#export').disabled = active || !state.capture;
  $('#rate').disabled = active;
  $('#depth').disabled = active;
  $('#trig').disabled = active;
  $('#edge').disabled = active || $('#trig').value === 'none';
  $('#add').disabled = active;
  for (const el of document.querySelectorAll(
    '#decoders .dec__remove, #decoders .dec__fields button, #decoders .dec__fields input, #decoders .dec__fields select',
  )) {
    el.disabled = active;
  }
}

function describe() {
  const c = state.capture;
  return `${state.source} · ${fmtRate(c.samplerate)} · ${c.length.toLocaleString()} samples · ${fmtTime(c.duration)}`;
}

// ---- captures -----------------------------------------------------------

function showCapture(capture, names, source) {
  if (state.capture && state.capture !== capture) state.capture.free();
  state.capture = capture;
  state.source = source;
  state.channels = names.map((name, index) => ({ index, name }));
  $('#empty').hidden = true;
  $('#export').disabled = Boolean(state.abort);
  $('#share').disabled = Boolean(state.abort);
  scope.setCapture(capture, state.channels);
  redecodeAll();
  status(describe());
}

function loadDemo(which = 'buses') {
  if (state.abort) return;
  const d = DEMOS[which] ?? DEMOS.buses;
  state.decoders = [];
  showCapture(d.load(state.core), d.names, d.source);
  for (const [type, cfg] of d.decoders) addDecoder(type, cfg, false);
  state.selected = state.decoders[0].id;
  redecodeAll();
}

async function openFile(file) {
  if (state.abort) return;
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (state.abort) return;
    const { capture, names } = state.core.importVcd(bytes);
    showCapture(capture, names.slice(0, 8), file.name);
  } catch (e) {
    status(`Could not open ${file.name}: ${e.message}`, { error: true });
  }
}

function saveVcd() {
  if (state.abort || !state.capture) return;
  const text = state.capture.exportVcd(Math.max(1, state.channels.length));
  const stamp = new Date().toISOString().slice(0, 19).replace(/[-:]/g, '').replace('T', '-');
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([text], { type: 'text/plain' }));
  a.download = `webla-${stamp}.vcd`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

// ---- decoders -----------------------------------------------------------

const DEFAULTS = {
  uart: { ch: 0, baud: 115200, dataBits: 8, parity: 0, stopBits: 1, invert: false },
  i2c: { scl: 0, sda: 1 },
  spi: { clk: 0, mosi: 1, miso: 2, cs: 3, mode: 0, msbFirst: true, bits: 8 },
  onewire: { ch: 0 },
  ws2812: { ch: 0 },
  can: { ch: 0, bitrate: 500e3, samplePoint: 0.75, invert: false },
};

const NAMES = { uart: 'UART', i2c: 'I²C', spi: 'SPI', onewire: '1-Wire', ws2812: 'WS2812', can: 'CAN' };

function addDecoder(type, overrides = {}, decode = true) {
  if (state.abort) return null;
  const dec = { id: state.nextId++, type, cfg: { ...DEFAULTS[type], ...overrides }, anns: null, ms: 0 };
  state.decoders.push(dec);
  state.selected = dec.id;
  if (decode) {
    runDecoder(dec);
    refresh();
  }
  return dec;
}

function label(dec) {
  const c = dec.cfg;
  if (dec.type === 'uart') return { title: `UART D${c.ch}`, sub: `${c.baud} baud` };
  if (dec.type === 'i2c') return { title: `I²C D${c.scl}/D${c.sda}`, sub: 'SCL / SDA' };
  if (dec.type === 'onewire') return { title: `1-Wire D${c.ch}`, sub: 'standard speed' };
  if (dec.type === 'ws2812') return { title: `WS2812 D${c.ch}`, sub: 'LED colours' };
  if (dec.type === 'can') return { title: `CAN D${c.ch}`, sub: `${c.bitrate / 1000} kbit/s` };
  return { title: `SPI D${c.clk}`, sub: `mode ${c.mode} · MOSI MISO CS` };
}

function runDecoder(dec) {
  const cap = state.capture;
  if (!cap) {
    dec.anns = null;
    return;
  }
  const t0 = performance.now();
  const run = {
    uart: () => cap.decodeUart(dec.cfg),
    i2c: () => cap.decodeI2c(dec.cfg),
    spi: () => cap.decodeSpi(dec.cfg),
    onewire: () => cap.decodeOnewire(dec.cfg),
    ws2812: () => cap.decodeWs2812(dec.cfg),
    can: () => cap.decodeCan(dec.cfg),
  };
  dec.anns = run[dec.type]();
  dec.ms = performance.now() - t0;
}

function redecodeAll() {
  for (const d of state.decoders) runDecoder(d);
  refresh();
}

function refresh() {
  scope.setDecoders(
    state.decoders.filter((d) => d.anns).map((d) => ({ ...label(d), rows: ROWS[d.type], anns: d.anns })),
  );
  renderDecoderCards();
  renderResults();
}

function channelSelect(value, { optional = false } = {}) {
  const s = document.createElement('select');
  const n = Math.max(state.channels.length, 8);
  if (optional) s.append(new Option('none', '255'));
  for (let i = 0; i < n; i++) {
    const name = state.channels[i]?.name;
    s.append(new Option(name ? `D${i} ${name}` : `D${i}`, String(i)));
  }
  s.value = String(value);
  return s;
}

function field(text, control, wide = false) {
  const l = document.createElement('label');
  if (wide) l.className = 'wide';
  l.append(text, control);
  return l;
}

function optionSelect(options, value) {
  const s = document.createElement('select');
  for (const [v, t] of options) s.append(new Option(t, String(v)));
  s.value = String(value);
  return s;
}

function renderDecoderCards() {
  const root = $('#decoders');
  root.replaceChildren();
  for (const dec of state.decoders) {
    const card = document.createElement('article');
    card.className = `dec${dec.id === state.selected ? ' is-selected' : ''}`;

    const head = document.createElement('div');
    head.className = 'dec__head';
    const title = document.createElement('button');
    title.type = 'button';
    title.className = 'dec__title';
    title.textContent = NAMES[dec.type];
    title.setAttribute('aria-pressed', String(dec.id === state.selected));
    title.title = 'Show this decoder’s results';
    title.addEventListener('click', () => {
      state.selected = dec.id;
      renderDecoderCards();
      renderResults();
    });
    const meta = document.createElement('span');
    meta.className = 'dec__meta';
    if (dec.anns) {
      meta.textContent = `${countMain(dec).toLocaleString()} ${MAIN[dec.type].unit} · ${dec.ms.toFixed(1)} ms`;
    }
    const locked = Boolean(state.abort);
    const remove = document.createElement('button');
    remove.type = 'button';
    remove.className = 'dec__remove';
    remove.textContent = 'Remove';
    remove.disabled = locked;
    remove.setAttribute('aria-label', `Remove ${NAMES[dec.type]} decoder`);
    remove.addEventListener('click', () => {
      if (state.abort) return;
      state.decoders = state.decoders.filter((d) => d !== dec);
      if (state.selected === dec.id) state.selected = state.decoders[0]?.id ?? null;
      refresh();
    });
    head.append(title, meta, remove);

    const fields = document.createElement('div');
    fields.className = 'dec__fields';
    const bind = (ctrl, key, parse = Number) => {
      ctrl.disabled = locked;
      ctrl.addEventListener('change', () => {
        if (state.abort) return;
        dec.cfg[key] = parse(ctrl.type === 'checkbox' ? ctrl.checked : ctrl.value);
        runDecoder(dec);
        refresh();
      });
      return ctrl;
    };
    const c = dec.cfg;
    if (dec.type === 'uart') {
      fields.append(field('Channel', bind(channelSelect(c.ch), 'ch')));
      const wrap = document.createElement('span');
      wrap.className = 'baud';
      const baud = document.createElement('input');
      baud.type = 'number';
      baud.min = '50';
      baud.value = String(c.baud);
      bind(baud, 'baud');
      const guess = document.createElement('button');
      guess.type = 'button';
      guess.textContent = 'Guess';
      guess.disabled = locked;
      guess.title = 'Estimate the baud rate from the shortest pulses';
      guess.addEventListener('click', () => {
        if (state.abort || !state.capture) return;
        const b = state.capture.guessBaud(c.ch);
        if (!b) {
          status(`Not enough edges on D${c.ch} to guess a baud rate.`, { error: true });
          return;
        }
        c.baud = b;
        runDecoder(dec);
        refresh();
      });
      wrap.append(baud, guess);
      fields.append(field('Baud', wrap, true));
      fields.append(field('Data bits', bind(optionSelect([[5, '5'], [6, '6'], [7, '7'], [8, '8'], [9, '9']], c.dataBits), 'dataBits')));
      fields.append(field('Parity', bind(optionSelect([[0, 'none'], [1, 'odd'], [2, 'even']], c.parity), 'parity')));
      fields.append(field('Stop bits', bind(optionSelect([[1, '1'], [2, '2']], c.stopBits), 'stopBits')));
      fields.append(field('Idle', bind(optionSelect([[0, 'high'], [1, 'low (inverted)']], c.invert ? 1 : 0), 'invert', (v) => v === '1')));
    } else if (dec.type === 'i2c') {
      fields.append(field('SCL', bind(channelSelect(c.scl), 'scl')));
      fields.append(field('SDA', bind(channelSelect(c.sda), 'sda')));
    } else if (dec.type === 'onewire' || dec.type === 'ws2812') {
      fields.append(field(dec.type === 'onewire' ? 'Data line (DQ)' : 'Data in (DIN)', bind(channelSelect(c.ch), 'ch'), true));
    } else if (dec.type === 'can') {
      fields.append(field('Channel', bind(channelSelect(c.ch), 'ch')));
      fields.append(
        field('Bit rate', bind(optionSelect([[125e3, '125 kbit/s'], [250e3, '250 kbit/s'], [500e3, '500 kbit/s'], [1e6, '1 Mbit/s']], c.bitrate), 'bitrate')),
      );
      fields.append(
        field('Sample point', bind(optionSelect([[0.6, '60 %'], [0.7, '70 %'], [0.75, '75 %'], [0.8, '80 %'], [0.875, '87.5 %']], c.samplePoint), 'samplePoint')),
      );
      fields.append(field('Idle', bind(optionSelect([[0, 'high (RX pin)'], [1, 'low (inverted)']], c.invert ? 1 : 0), 'invert', (v) => v === '1')));
    } else {
      fields.append(field('Clock', bind(channelSelect(c.clk), 'clk')));
      fields.append(field('MOSI', bind(channelSelect(c.mosi, { optional: true }), 'mosi')));
      fields.append(field('MISO', bind(channelSelect(c.miso, { optional: true }), 'miso')));
      fields.append(field('CS#', bind(channelSelect(c.cs, { optional: true }), 'cs')));
      fields.append(field('Mode', bind(optionSelect([[0, '0'], [1, '1'], [2, '2'], [3, '3']], c.mode), 'mode')));
      fields.append(field('Bit order', bind(optionSelect([[1, 'MSB first'], [0, 'LSB first']], c.msbFirst ? 1 : 0), 'msbFirst', (v) => v === '1')));
      fields.append(field('Word bits', bind(optionSelect([[8, '8'], [16, '16'], [32, '32']], c.bits), 'bits')));
    }
    card.append(head, fields);
    root.append(card);
  }
}

function countMain(dec) {
  const a = dec.anns;
  const kinds = MAIN[dec.type].kinds;
  let n = 0;
  for (let i = 0; i < a.length; i++) if (kinds.includes(a.kind[i])) n++;
  return n;
}

function renderResults() {
  const list = $('#results');
  const term = $('#terminal');
  const note = $('#results-note');
  list.replaceChildren();
  term.hidden = true;
  note.textContent = '';
  const dec = state.decoders.find((d) => d.id === state.selected);
  if (!dec?.anns || !state.capture) return;
  const a = dec.anns;
  const sr = state.capture.samplerate;
  note.textContent = `${NAMES[dec.type]} · ${a.length.toLocaleString()} items`;

  if (dec.type === 'uart') {
    let text = '';
    for (let i = 0; i < a.length && text.length < 20000; i++) {
      if (a.kind[i] !== UART_DATA) continue;
      const v = a.value[i];
      text += v === 10 ? '\n' : v === 13 ? '' : v >= 0x20 && v < 0x7f ? String.fromCharCode(v) : '·';
    }
    term.textContent = text;
    term.hidden = text.length === 0;
  }

  const frag = document.createDocumentFragment();
  const order = Array.from({ length: a.length }, (_, i) => i).sort((x, y) => a.start[x] - a.start[y] || a.row[x] - a.row[y]);
  for (const i of order.slice(0, RESULT_LIMIT)) {
    const li = document.createElement('li');
    const b = document.createElement('button');
    b.type = 'button';
    const info = KINDS[a.kind[i]];
    const t = document.createElement('span');
    t.className = 't';
    t.textContent = fmtTime(a.start[i] / sr, 5);
    const v = document.createElement('span');
    v.textContent = info.list(a.value[i]);
    if (info.tone === 'error' || info.tone === 'nak') v.className = 'error';
    if (a.kind[i] === WS_LED) {
      const sw = document.createElement('i');
      sw.className = 'swatch';
      sw.style.background = rgbOf(a.value[i]);
      v.prepend(sw);
    }
    b.append(t, v);
    b.addEventListener('click', () => scope.goTo((a.start[i] + a.end[i]) / 2, a.end[i] - a.start[i]));
    li.append(b);
    frag.append(li);
  }
  if (a.length > RESULT_LIMIT) {
    const more = document.createElement('li');
    more.className = 'results__more';
    more.textContent = `First ${RESULT_LIMIT.toLocaleString()} of ${a.length.toLocaleString()} shown.`;
    frag.append(more);
  }
  list.append(frag);
}

// ---- measurements -------------------------------------------------------

let measureTimer = 0;

function span(min, max) {
  if (!(max > 0)) return '–';
  return Math.abs(max - min) / max < 0.005 ? fmtTime(max, 3) : `${fmtTime(min, 3)} – ${fmtTime(max, 3)}`;
}

function renderMeasure() {
  const table = $('#measure');
  const note = $('#measure-note');
  table.replaceChildren();
  if (!state.capture) {
    note.textContent = '';
    return;
  }
  const cap = state.capture;
  const { start, end, cursors } = scope.range;
  note.textContent = `${cursors ? 'between cursors A and B' : 'visible range'} · ${fmtTime((end - start) / cap.samplerate, 3)}`;
  const head = document.createElement('tr');
  for (const label of ['Ch', 'Frequency', 'Duty', 'Edges']) {
    const th = document.createElement('th');
    th.textContent = label;
    head.append(th);
  }
  table.append(head);
  for (const ch of state.channels) {
    const m = cap.measure(ch.index, start, end);
    const tr = document.createElement('tr');
    tr.className = 'measure__main';
    const name = document.createElement('td');
    const dot = document.createElement('i');
    dot.className = 'dot';
    dot.style.background = WIRES[ch.index];
    name.append(dot, `D${ch.index}`);
    name.title = ch.name || `CH${ch.index + 1}`;
    const cells = [
      m.freq > 0 ? fmtRate(m.freq) : '–',
      Number.isNaN(m.duty) ? '–' : `${(m.duty * 100).toFixed(1)} %`,
      m.edges === 0 ? `steady ${m.startLevel ? 'high' : 'low'}` : m.edges.toLocaleString(),
    ].map((t) => {
      const td = document.createElement('td');
      td.textContent = t;
      return td;
    });
    tr.append(name, ...cells);
    table.append(tr);
    if (m.edges > 1) {
      const d = document.createElement('tr');
      d.className = 'measure__detail';
      const td = document.createElement('td');
      td.colSpan = 4;
      const parts = [];
      if (m.freq > 0) parts.push(`period ${span(m.periodMin, m.periodMax)}`);
      if (m.highMax > 0) parts.push(`high ${span(m.highMin, m.highMax)}`);
      if (m.lowMax > 0) parts.push(`low ${span(m.lowMin, m.lowMax)}`);
      td.textContent = parts.join(' · ');
      d.append(td);
      table.append(d);
    }
  }
}

scope.onChange = () => {
  clearTimeout(measureTimer);
  measureTimer = setTimeout(renderMeasure, 120);
};

// ---- share links --------------------------------------------------------
// The capture travels in the URL fragment (after #), which browsers never
// send to a server: change list -> deflate -> base64url.

const MAX_LINK = 1_500_000;

async function pipe(bytes, stream) {
  return new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());
}

function b64url(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

function unb64url(str) {
  const b = atob(str.replace(/-/g, '+').replace(/_/g, '/'));
  return Uint8Array.from(b, (c) => c.charCodeAt(0));
}

async function copyLink() {
  if (state.abort || !state.capture) return;
  const raw = state.capture.shareBytes(Math.max(1, state.channels.length));
  const packed = await pipe(raw, new CompressionStream('deflate-raw'));
  const meta = {
    n: state.channels.map((c) => c.name),
    s: state.source,
    d: state.decoders.map((d) => [d.type, d.cfg]),
    v: [Math.round(scope.start), scope.spp],
  };
  const c = b64url(packed);
  const m = b64url(new TextEncoder().encode(JSON.stringify(meta)));
  const url = `${location.origin}${location.pathname}#c=${c}&m=${m}`;
  if (url.length > MAX_LINK) {
    status(`This capture needs a ${Math.round(url.length / 1024)} KB link, too long to share. Use Save VCD instead, or share a shorter capture.`, { error: true });
    return;
  }
  try {
    await navigator.clipboard.writeText(url);
    status(`Link copied (${(url.length / 1024).toFixed(1)} KB). It holds the whole capture, the decoders and the view; nothing is uploaded.`);
  } catch {
    history.replaceState(null, '', url);
    status('The link is now in the address bar; copy it from there.');
  }
}

async function openLink() {
  if (state.abort) {
    state.pendingHash = location.hash;
    return false;
  }
  const p = new URLSearchParams(location.hash.slice(1));
  const c = p.get('c');
  if (!c) return false;
  try {
    const raw = await pipe(unb64url(c), new DecompressionStream('deflate-raw'));
    if (state.abort) {
      state.pendingHash = location.hash;
      return false;
    }
    const cap = state.core.shareDecode(raw);
    const meta = p.get('m') ? JSON.parse(new TextDecoder().decode(unb64url(p.get('m')))) : {};
    const names = Array.isArray(meta.n) ? meta.n.slice(0, 8).map(String) : Array(8).fill('');
    state.decoders = [];
    for (const [type, cfg] of Array.isArray(meta.d) ? meta.d : []) {
      if (DEFAULTS[type] && cfg && typeof cfg === 'object') addDecoder(type, cfg, false);
    }
    state.selected = state.decoders[0]?.id ?? null;
    showCapture(cap, names, `from a link: ${String(meta.s ?? 'capture').slice(0, 60)}`);
    if (Array.isArray(meta.v) && meta.v.length === 2 && meta.v.every(Number.isFinite)) {
      scope.spp = Math.max(1 / 80, meta.v[1]);
      scope.start = meta.v[0];
      scope.draw();
    }
    return true;
  } catch (e) {
    status(`Could not open the shared capture: ${e.message ?? e}`, { error: true });
    return false;
  }
}

function onHashChange() {
  if (state.abort) {
    state.pendingHash = location.hash;
    return;
  }
  openLink();
}

// ---- hardware -----------------------------------------------------------

function usbHelp(e) {
  const msg = String(e?.message ?? e);
  if (/access denied|unable to claim|failed to open/i.test(msg)) {
    const linux = /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent);
    return linux
      ? 'The browser could not open the analyser. Close PulseView or sigrok-cli if either is running. Linux lets only root open USB devices until a udev rule allows it: run tools/linux-setup.sh from the webla repository, then replug the analyser.'
      : 'The browser could not open the analyser. Close PulseView or sigrok-cli if either is running; on Windows, check the WinUSB driver is installed (Zadig).';
  }
  return msg;
}

async function firmwareFor(dev) {
  if (state.firmware) return state.firmware;
  const res = await fetch(`firmware/${dev.firmwareName}`).catch(() => null);
  if (res?.ok) return new Uint8Array(await res.arrayBuffer());
  return null;
}

function pickFirmware() {
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = '.fw,.ihx';
  input.addEventListener('change', async () => {
    const f = input.files?.[0];
    if (!f) return;
    try {
      state.firmware = parseFirmware(f.name, new Uint8Array(await f.arrayBuffer()));
    } catch (e) {
      status(e.message, { error: true, action: { label: 'Choose firmware file', run: pickFirmware } });
      return;
    }
    const known = await Fx2Lafw.known();
    const again = known.find((d) => !d.hasFirmware) ?? known[0];
    if (again) prepare(again);
    else status('Press Connect analyser again.');
  });
  input.click();
}

function askForFirmware(dev) {
  status(`The analyser needs ${dev.firmwareName} from sigrok-firmware-fx2lafw.`, {
    action: { label: 'Choose firmware file', run: pickFirmware },
  });
}

async function prepare(dev) {
  try {
    if (!dev.hasFirmware) {
      const fw = await firmwareFor(dev);
      if (!fw) return askForFirmware(dev);
      status('Loading firmware into the analyser…');
      await dev.loadFirmware(fw);
      const ready = await dev.waitForFirmware();
      if (!ready) {
        status('Firmware loaded. The analyser restarted as a new USB device: press Connect analyser and pick it again.');
        return;
      }
      dev = ready;
    }
    const info = await dev.info();
    state.device = dev;
    $('#acquire').hidden = false;
    $('#connect').textContent = 'Analyser connected';
    status(`Analyser ready · fx2lafw ${info.major}.${info.minor} · press Capture`);
  } catch (e) {
    status(usbHelp(e), { error: true });
  }
}

async function connect() {
  if (state.abort) return;
  try {
    const known = (await Fx2Lafw.known()).find((d) => d.hasFirmware);
    await prepare(known ?? (await Fx2Lafw.request()));
  } catch (e) {
    if (e?.name === 'NotFoundError') return; // chooser closed
    status(usbHelp(e), { error: true });
  }
}

function updateSpan() {
  const sr = Number($('#rate').value);
  const n = Number($('#depth').value);
  $('#span').textContent = fmtTime(n / sr, 3);
}

function stopCapture() {
  if (!state.abort) return;
  state.stoppedByUser = true;
  $('#stop').disabled = true;
  state.abort.abort();
}

async function captureNow() {
  if (state.abort) return;
  const dev = state.device;
  if (!dev || !state.core) return;
  const trigCh = $('#trig').value;
  const edge = $('#edge').value;
  const rawPre = trigCh === 'none' ? 0 : Math.round(Number($('#depth').value) * PRE_TRIGGER);
  let settings;
  try {
    settings = checkCaptureSettings({
      samplerate: Number($('#rate').value),
      samples: Number($('#depth').value),
      pre: rawPre,
    });
  } catch (e) {
    status(e.message, { error: true });
    return;
  }
  const { samplerate: sr, samples: n, pre } = settings;
  let cap;
  try {
    cap = state.core.newCapture(sr, n);
  } catch {
    status('Not enough memory for that many samples. Pick a shorter capture.', { error: true });
    return;
  }
  const trigger = trigCh === 'none' ? null : new Trigger({ ch: Number(trigCh), edge, pre });
  const edgePhrase = edge === 'either' ? 'an edge' : `a ${edge} edge`;
  const t0 = performance.now();
  const waitText = () =>
    `Waiting for ${edgePhrase} on D${trigCh} (CH${Number(trigCh) + 1})… ${((performance.now() - t0) / 1000).toFixed(1)} s`;

  state.abort = new AbortController();
  state.stoppedByUser = false;
  state.unplugged = false;
  setCapturing(true);
  status(trigger ? waitText() : `Capturing at ${fmtRate(sr)}…`);

  let waitTimer = 0;
  if (trigger) {
    waitTimer = setInterval(() => {
      if (!state.abort || trigger.fired) {
        clearInterval(waitTimer);
        waitTimer = 0;
        return;
      }
      status(waitText());
    }, 200);
  }

  let shown = false;
  let kept = 0;
  let triggerAt = -1;

  // Append up to the requested length; stop the stream once it is full.
  const keep = (bytes) => {
    const take = Math.min(bytes.length, n - kept);
    if (take <= 0) return;
    cap.append(bytes.subarray(0, take));
    kept += take;
    if (!shown) {
      shown = true;
      if (state.capture) state.capture.free();
      state.capture = cap;
      state.channels = Array.from({ length: 8 }, (_, index) => ({ index, name: '' }));
      $('#empty').hidden = true;
      scope.setCapture(cap, state.channels);
      scope.spp = n / scope.width;
    }
    scope.draw();
    if (trigger && kept >= n) state.abort.abort();
  };

  try {
    const { received, seconds } = await dev.capture({
      samplerate: sr,
      // A triggered capture streams until the trigger fires and the buffer fills.
      samples: trigger ? Number.MAX_SAFE_INTEGER : n,
      signal: state.abort.signal,
      onData: (chunk) => {
        if (trigger && !trigger.fired) {
          const hit = trigger.feed(chunk);
          if (!hit) return;
          if (waitTimer) {
            clearInterval(waitTimer);
            waitTimer = 0;
          }
          triggerAt = hit.pre.length;
          status(`Triggered after ${((performance.now() - t0) / 1000).toFixed(1)} s; capturing…`);
          keep(hit.pre);
          keep(hit.rest);
        } else {
          keep(chunk);
        }
      },
      onProgress: () => {
        if (!trigger) status(`Capturing at ${fmtRate(sr)}… ${((100 * kept) / n).toFixed(0)} %`);
      },
    });
    if (trigger && !trigger.fired) {
      cap.free();
      const elapsed = ((performance.now() - t0) / 1000).toFixed(1);
      const what = edge === 'either' ? 'edge' : `${edge} edge`;
      const inSignal = trigger.waited > 0 ? ` in ${fmtTime(trigger.waited / sr, 3)} of signal` : ' before any samples arrived';
      status(`Stopped after ${elapsed} s. No ${what} on D${trigCh}${inSignal}.`);
      return;
    }
    if (state.stoppedByUser && kept < n) {
      if (!shown) {
        cap.free();
        status(`Stopped after ${seconds.toFixed(1)} s (0 of ${fmtSamples(n)} samples).`);
        return;
      }
      showCapture(cap, Array(8).fill(''), 'Partial capture');
      status(`Stopped after ${seconds.toFixed(1)} s (${fmtSamples(kept)} of ${fmtSamples(n)} samples).`);
      return;
    }
    if (!shown) {
      cap.free();
      status('The analyser stopped before sending any samples.', { error: true });
      return;
    }
    state.source = trigger ? 'Triggered capture' : 'Capture';
    showCapture(cap, Array(8).fill(''), state.source);
    if (trigger) {
      scope.cursors.a = triggerAt;
      scope.draw();
      status(`${describe()} · trigger at cursor A, ${fmtTime(triggerAt / sr, 3)} in`);
    }
    const realtime = n / sr;
    if (!trigger && received === n && seconds > realtime * 1.05 + 0.25) {
      status(`${describe()} · took ${seconds.toFixed(2)} s for ${fmtTime(realtime)} of signal, so the analyser likely paused and some samples are missing. Try a lower rate or another USB port.`, { error: true });
    } else if (kept < n) {
      status(`${describe()} · stopped early`);
    }
  } catch (e) {
    const wasUnplugged = state.unplugged || /disconnect|unplug|no such device/i.test(String(e?.message ?? e));
    if (e.received && shown) {
      showCapture(cap, Array(8).fill(''), 'Partial capture');
      if (wasUnplugged) {
        status(`The analyser was unplugged after ${fmtSamples(kept || e.received)} samples. Showing what arrived.`, { error: true });
      } else {
        const advice =
          IS_WINDOWS && sr > WINDOWS_MAX_RATE
            ? `On Windows this analyser streams reliably only up to ${fmtRate(WINDOWS_MAX_RATE)}; pick that or lower.`
            : 'Try a lower sample rate, a USB port on the computer itself rather than a hub, or another cable.';
        status(`${e.message} Showing what arrived. ${advice}`, { error: true });
      }
    } else {
      if (!shown) cap.free();
      if (wasUnplugged) {
        status('The analyser was unplugged before any samples arrived.', { error: true });
      } else {
        status(usbHelp(e), { error: true });
      }
    }
  } finally {
    if (waitTimer) clearInterval(waitTimer);
    state.abort = null;
    state.stoppedByUser = false;
    state.unplugged = false;
    setCapturing(false);
    if (!state.device) $('#acquire').hidden = true;
    if (state.pendingHash !== null) {
      const pending = state.pendingHash;
      state.pendingHash = null;
      if (location.hash === pending && new URLSearchParams(location.hash.slice(1)).get('c')) {
        openLink();
      }
    }
  }
}

// ---- wiring -------------------------------------------------------------

function wire() {
  const demo = $('#demo');
  demo.addEventListener('change', () => {
    if (!state.abort && demo.value) loadDemo(demo.value);
    demo.value = '';
  });
  for (const b of document.querySelectorAll('[data-demo]')) {
    b.addEventListener('click', () => {
      if (!state.abort) loadDemo(b.dataset.demo);
    });
  }
  $('#share').addEventListener('click', copyLink);
  window.addEventListener('hashchange', onHashChange);
  $('#open').addEventListener('change', (e) => {
    const f = e.target.files?.[0];
    if (!state.abort && f) openFile(f);
    e.target.value = '';
  });
  $('#export').addEventListener('click', saveVcd);
  const add = $('#add');
  add.addEventListener('change', () => {
    if (!state.abort && add.value) addDecoder(add.value);
    add.value = '';
  });

  const rate = $('#rate');
  for (const r of RATES) {
    const note = IS_WINDOWS && r > WINDOWS_MAX_RATE ? ' · stops early on Windows' : '';
    rate.append(new Option(fmtRate(r) + note, String(r)));
  }
  // 6 MHz streamed cleanly on Windows in testing; 8 MHz and up stopped early.
  rate.value = String(4e6);
  const depth = $('#depth');
  for (const d of DEPTHS) depth.append(new Option(`${d / 1e6} M`, String(d)));
  depth.value = String(10e6);
  const trig = $('#trig');
  trig.append(new Option('none', 'none'));
  for (let i = 0; i < 8; i++) trig.append(new Option(`D${i} · CH${i + 1}`, String(i)));
  trig.addEventListener('change', () => {
    $('#edge').disabled = Boolean(state.abort) || trig.value === 'none';
  });
  rate.addEventListener('change', updateSpan);
  depth.addEventListener('change', updateSpan);
  updateSpan();
  $('#run').addEventListener('click', captureNow);
  $('#stop').addEventListener('click', stopCapture);

  const connectBtn = $('#connect');
  if (Fx2Lafw.supported()) {
    connectBtn.addEventListener('click', connect);
    navigator.usb.addEventListener('disconnect', (e) => {
      if (state.device?.dev === e.device) {
        state.device = null;
        connectBtn.textContent = 'Connect analyser';
        if (state.abort) {
          state.unplugged = true;
        } else {
          $('#acquire').hidden = true;
          status('Analyser unplugged.');
        }
      }
    });
  } else {
    connectBtn.disabled = true;
    connectBtn.title = 'This browser has no WebUSB. Use Chrome or Edge.';
    const note = document.createElement('li');
    const strong = document.createElement('b');
    strong.textContent = 'This browser can’t reach USB devices.';
    note.append(strong, ' The demo and VCD files still work.');
    $('#notes').prepend(note);
  }

  const sc = $('#scope');
  sc.addEventListener('keydown', (e) => {
    if (!state.capture) return;
    const w = scope.width;
    const keys = {
      ArrowLeft: () => scope.pan(-(e.shiftKey ? w : w / 8)),
      ArrowRight: () => scope.pan(e.shiftKey ? w : w / 8),
      '+': () => scope.zoom(0.5),
      '=': () => scope.zoom(0.5),
      '-': () => scope.zoom(2),
      0: () => scope.fit(),
      Escape: () => scope.clearCursors(),
    };
    const fn = keys[e.key];
    if (fn) {
      e.preventDefault();
      fn();
    }
  });
}

async function main() {
  wire();
  // Offline support on the live site; locally only with ?sw, so edits
  // during development are never served from a stale cache.
  const local = ['localhost', '127.0.0.1'].includes(location.hostname);
  if ('serviceWorker' in navigator && (!local || new URLSearchParams(location.search).has('sw'))) {
    // When a newer service worker replaces an older one, reload once so
    // the page and its scripts all come from the same deploy.
    const updating = !!navigator.serviceWorker.controller;
    let reloaded = false;
    navigator.serviceWorker.addEventListener('controllerchange', () => {
      if (updating && !reloaded) {
        reloaded = true;
        location.reload();
      }
    });
    const swUrl = window.trustedTypes
      ? window.trustedTypes.createPolicy('webla', { createScriptURL: () => 'sw.js' }).createScriptURL('sw.js')
      : 'sw.js';
    navigator.serviceWorker.register(swUrl).catch(() => {});
  }
  try {
    state.core = await loadCore();
  } catch (e) {
    status(`Could not start: ${e.message}`, { error: true });
    return;
  }
  status('No capture yet.');
  if (await openLink()) return;
  const q = new URLSearchParams(location.search);
  if (q.has('demo')) loadDemo(q.get('demo') || 'buses');
}

main();
