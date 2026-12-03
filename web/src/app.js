import { loadCore } from './core.js';
import { Scope, fmtRate, fmtTime } from './scope.js';
import { Fx2Lafw, RATES } from './fx2lafw.js';
import { KINDS, ROWS, UART_DATA } from './kinds.js';
import { Trigger } from './trigger.js';

const $ = (s) => document.querySelector(s);
const DEMO_NAMES = ['UART TX', 'I²C SCL', 'I²C SDA', 'SPI SCK', 'SPI MOSI', 'SPI MISO', 'SPI CS#', 'PWM 1 kHz'];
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
  $('#export').disabled = false;
  scope.setCapture(capture, state.channels);
  redecodeAll();
  status(describe());
}

function loadDemo() {
  showCapture(state.core.demo(), DEMO_NAMES, 'Demo capture');
  if (state.decoders.length === 0) {
    addDecoder('uart', { ch: 0, baud: 115200 }, false);
    addDecoder('i2c', { scl: 1, sda: 2 }, false);
    addDecoder('spi', { clk: 3, mosi: 4, miso: 5, cs: 6 }, false);
    state.selected = state.decoders[0].id;
    redecodeAll();
  }
}

async function openFile(file) {
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const { capture, names } = state.core.importVcd(bytes);
    showCapture(capture, names.slice(0, 8), file.name);
  } catch (e) {
    status(`Could not open ${file.name}: ${e.message}`, { error: true });
  }
}

function saveVcd() {
  if (!state.capture) return;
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
};

const NAMES = { uart: 'UART', i2c: 'I²C', spi: 'SPI' };

function addDecoder(type, overrides = {}, decode = true) {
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
  return { title: `SPI D${c.clk}`, sub: `mode ${c.mode} · MOSI MISO CS` };
}

function runDecoder(dec) {
  const cap = state.capture;
  if (!cap) {
    dec.anns = null;
    return;
  }
  const t0 = performance.now();
  if (dec.type === 'uart') dec.anns = cap.decodeUart(dec.cfg);
  else if (dec.type === 'i2c') dec.anns = cap.decodeI2c(dec.cfg);
  else dec.anns = cap.decodeSpi(dec.cfg);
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
      const n = countMain(dec);
      meta.textContent = `${n.toLocaleString()} ${dec.type === 'i2c' ? 'bytes' : dec.type === 'spi' ? 'words' : 'bytes'} · ${dec.ms.toFixed(1)} ms`;
    }
    const remove = document.createElement('button');
    remove.type = 'button';
    remove.className = 'dec__remove';
    remove.textContent = 'Remove';
    remove.setAttribute('aria-label', `Remove ${NAMES[dec.type]} decoder`);
    remove.addEventListener('click', () => {
      state.decoders = state.decoders.filter((d) => d !== dec);
      if (state.selected === dec.id) state.selected = state.decoders[0]?.id ?? null;
      refresh();
    });
    head.append(title, meta, remove);

    const fields = document.createElement('div');
    fields.className = 'dec__fields';
    const bind = (ctrl, key, parse = Number) => {
      ctrl.addEventListener('change', () => {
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
      guess.title = 'Estimate the baud rate from the shortest pulses';
      guess.addEventListener('click', () => {
        if (!state.capture) return;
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
  let n = 0;
  for (let i = 0; i < a.length; i++) {
    const k = a.kind[i];
    if (k === UART_DATA || k === 15 || k === 13 || k === 14 || k === 20) n++;
  }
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

// ---- hardware -----------------------------------------------------------

function usbHelp(e) {
  const msg = String(e?.message ?? e);
  if (/access denied|unable to claim|failed to open/i.test(msg)) {
    return 'The browser could not open the analyser. Close PulseView or sigrok-cli if either is running; on Windows, check the WinUSB driver is installed (Zadig).';
  }
  return msg;
}

async function firmwareFor(dev) {
  if (state.firmware) return state.firmware;
  const res = await fetch(`firmware/${dev.firmwareName}`).catch(() => null);
  if (res?.ok) return new Uint8Array(await res.arrayBuffer());
  return null;
}

function askForFirmware(dev) {
  status(`The analyser needs ${dev.firmwareName} from sigrok-firmware-fx2lafw.`, {
    action: {
      label: 'Choose firmware file',
      run: () => {
        const input = document.createElement('input');
        input.type = 'file';
        input.accept = '.fw';
        input.addEventListener('change', async () => {
          const f = input.files?.[0];
          if (!f) return;
          state.firmware = new Uint8Array(await f.arrayBuffer());
          const known = await Fx2Lafw.known();
          const again = known.find((d) => !d.hasFirmware) ?? known[0];
          if (again) prepare(again);
          else status('Press Connect analyser again.');
        });
        input.click();
      },
    },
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

async function captureNow() {
  const run = $('#run');
  if (state.abort) {
    state.abort.abort();
    return;
  }
  const dev = state.device;
  const sr = Number($('#rate').value);
  const n = Number($('#depth').value);
  let cap;
  try {
    cap = state.core.newCapture(sr, n);
  } catch {
    status('Not enough memory for that many samples. Pick a shorter capture.', { error: true });
    return;
  }
  const trigCh = $('#trig').value;
  const edge = $('#edge').value;
  const trigger =
    trigCh === 'none' ? null : new Trigger({ ch: Number(trigCh), edge, pre: Math.round(n * PRE_TRIGGER) });
  const waitText = trigger && `Waiting for ${edge === 'either' ? 'an edge' : `a ${edge} edge`} on D${trigCh} (CH${Number(trigCh) + 1})…`;
  state.abort = new AbortController();
  run.textContent = 'Stop';
  run.classList.remove('primary');
  status(trigger ? waitText : `Capturing at ${fmtRate(sr)}…`);
  let shown = false;
  let kept = 0;
  let triggerAt = -1;
  const t0 = performance.now();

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
      status(`Stopped. No ${edge === 'either' ? 'edge' : `${edge} edge`} on D${trigCh} in ${fmtTime(trigger.waited / sr, 3)} of signal.`);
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
    if (e.received && shown) {
      showCapture(cap, Array(8).fill(''), 'Partial capture');
      const advice =
        IS_WINDOWS && sr > WINDOWS_MAX_RATE
          ? `On Windows this analyser streams reliably only up to ${fmtRate(WINDOWS_MAX_RATE)}; pick that or lower.`
          : 'Try a lower sample rate, a USB port on the computer itself rather than a hub, or another cable.';
      status(`${e.message} Showing what arrived. ${advice}`, { error: true });
    } else {
      if (!shown) cap.free();
      status(usbHelp(e), { error: true });
    }
  } finally {
    state.abort = null;
    run.textContent = 'Capture';
    run.classList.add('primary');
  }
}

// ---- wiring -------------------------------------------------------------

function wire() {
  $('#demo').addEventListener('click', loadDemo);
  $('#demo2').addEventListener('click', loadDemo);
  $('#open').addEventListener('change', (e) => {
    const f = e.target.files?.[0];
    if (f) openFile(f);
    e.target.value = '';
  });
  $('#export').addEventListener('click', saveVcd);
  for (const b of document.querySelectorAll('[data-add]')) {
    b.addEventListener('click', () => addDecoder(b.dataset.add));
  }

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
    $('#edge').disabled = trig.value === 'none';
  });
  rate.addEventListener('change', updateSpan);
  depth.addEventListener('change', updateSpan);
  updateSpan();
  $('#run').addEventListener('click', captureNow);

  const connectBtn = $('#connect');
  if (Fx2Lafw.supported()) {
    connectBtn.addEventListener('click', connect);
    navigator.usb.addEventListener('disconnect', (e) => {
      if (state.device?.dev === e.device) {
        state.device = null;
        $('#acquire').hidden = true;
        connectBtn.textContent = 'Connect analyser';
        status('Analyser unplugged.');
      }
    });
  } else {
    connectBtn.disabled = true;
    connectBtn.title = 'This browser has no WebUSB. Use Chrome or Edge.';
    $('#notes').insertAdjacentHTML('afterbegin', '<li><b>This browser can’t reach USB devices.</b> The demo and VCD files still work.</li>');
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
    navigator.serviceWorker.register('sw.js').catch(() => {});
  }
  try {
    state.core = await loadCore();
  } catch (e) {
    status(`Could not start: ${e.message}`, { error: true });
    return;
  }
  status('No capture yet.');
  if (new URLSearchParams(location.search).has('demo')) loadDemo();
}

main();
