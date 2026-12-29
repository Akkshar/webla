// Waveform view: one canvas per lane so labels (DOM) and traces line up
// exactly. All sample math happens in the Rust core; this file only maps
// samples to pixels.

import { KINDS } from './kinds.js';

// Resistor colour code, the same order as the clip wires on FX2 clones.
export const WIRES = ['#1b1b1b', '#8a5a2e', '#d33a2c', '#e07a1f', '#c9a400', '#2f9a55', '#2d6bd8', '#8b55d6'];
export const WIRE_NAMES = ['black', 'brown', 'red', 'orange', 'yellow', 'green', 'blue', 'violet'];

const LANE_H = 36;
const ROW_H = 22;
const PAD = 8;

const TONES = {
  data: { fill: 'rgba(22,26,27,0.06)', stroke: 'rgba(22,26,27,0.55)', text: '#161a1b' },
  addr: { fill: 'rgba(45,107,216,0.12)', stroke: '#2d6bd8', text: '#173b7a' },
  mark: { fill: '#161a1b', stroke: '#161a1b', text: '#f5f7f6' },
  ack: { fill: 'rgba(47,154,85,0.12)', stroke: 'rgba(47,154,85,0.8)', text: '#1d5e34' },
  nak: { fill: 'rgba(199,121,31,0.16)', stroke: '#b86a12', text: '#6b3c05' },
  error: { fill: 'rgba(199,54,47,0.14)', stroke: '#c7362f', text: '#8a1f19' },
  span: { fill: 'rgba(22,26,27,0.03)', stroke: 'rgba(22,26,27,0.35)', text: '#4a5356' },
};

/** A WS2812 LED box drawn in the LED's own colour, with readable text. */
function colorTone(v) {
  const r = (v >> 16) & 0xff;
  const g = (v >> 8) & 0xff;
  const b = v & 0xff;
  const fill = `rgb(${r},${g},${b})`;
  const light = 0.2126 * r + 0.7152 * g + 0.0722 * b > 140;
  return { fill, stroke: 'rgba(22,26,27,0.45)', text: light ? '#161a1b' : '#ffffff' };
}

const UNITS = [
  [1, 's'],
  [1e-3, 'ms'],
  [1e-6, 'µs'],
  [1e-9, 'ns'],
];

export function fmtTime(t, digits = 4) {
  const a = Math.abs(t);
  for (const [scale, unit] of UNITS) {
    if (a >= scale || scale === 1e-9) {
      return `${+(t / scale).toPrecision(digits)} ${unit}`;
    }
  }
  return `${t} s`;
}

export function fmtRate(hz) {
  if (hz >= 1e6) return `${+(hz / 1e6).toPrecision(4)} MHz`;
  if (hz >= 1e3) return `${+(hz / 1e3).toPrecision(4)} kHz`;
  return `${+hz.toPrecision(4)} Hz`;
}

function niceStep(raw) {
  const p = 10 ** Math.floor(Math.log10(raw));
  for (const m of [1, 2, 5, 10]) if (m * p >= raw) return m * p;
  return 10 * p;
}

export class Scope {
  /**
   * @param {{ruler:HTMLCanvasElement, lanes:HTMLElement, readout:HTMLElement}} els
   */
  constructor({ ruler, lanes, readout }) {
    this.ruler = ruler;
    this.lanesEl = lanes;
    this.readout = readout;
    this.capture = null;
    this.channels = [];
    this.decoders = [];
    this.start = 0;
    this.spp = 1;
    this.cursors = { a: null, b: null };
    this.hover = null;
    this.lanes = [];
    this.patterns = new Map();
    this.pending = false;
    this.dpr = window.devicePixelRatio || 1;

    new ResizeObserver(() => this.#resize()).observe(lanes);
    this.#bindPointer();
  }

  /** @param {{index:number,name:string}[]} channels */
  setCapture(capture, channels) {
    this.capture = capture;
    this.channels = channels;
    this.cursors = { a: null, b: null };
    this.#rebuild();
    this.fit();
  }

  setDecoders(decoders) {
    this.decoders = decoders;
    this.#rebuild();
    this.draw();
  }

  get width() {
    return this.lanes[0]?.canvas.clientWidth || this.ruler.clientWidth || 1;
  }

  get viewSamples() {
    return this.width * this.spp;
  }

  fit() {
    if (!this.capture) return;
    this.spp = Math.max(this.capture.length / this.width, 1 / 64);
    this.start = 0;
    this.draw();
  }

  zoom(factor, atX = this.width / 2) {
    if (!this.capture) return;
    const at = this.start + atX * this.spp;
    const max = Math.max(1, (this.capture.length / this.width) * 1.5);
    this.spp = Math.min(max, Math.max(1 / 80, this.spp * factor));
    this.start = at - atX * this.spp;
    this.#clamp();
    this.draw();
  }

  pan(px) {
    this.start += px * this.spp;
    this.#clamp();
    this.draw();
  }

  /** Centre on a sample; optionally zoom so `span` samples fill a fifth of the view. */
  goTo(sample, span) {
    if (span) this.spp = Math.max(1 / 80, (span * 5) / this.width);
    this.start = sample - this.viewSamples / 2;
    this.#clamp();
    this.draw();
  }

  #clamp() {
    const len = this.capture?.length ?? 0;
    const v = this.viewSamples;
    this.start = Math.min(Math.max(this.start, -v * 0.25), Math.max(len - v * 0.75, 0));
  }

  #rebuild() {
    this.lanesEl.replaceChildren();
    this.lanes = [];
    if (!this.capture) return;
    for (const ch of this.channels) {
      const lane = document.createElement('div');
      lane.className = 'lane lane--wire';
      lane.style.setProperty('--wire', WIRES[ch.index]);
      const label = document.createElement('div');
      label.className = 'lane__label';
      label.title = `${WIRE_NAMES[ch.index]} wire`;
      const id = document.createElement('span');
      id.className = 'lane__id';
      id.textContent = `D${ch.index}`;
      const pin = document.createElement('span');
      pin.className = 'lane__pin';
      pin.textContent = `CH${ch.index + 1}`;
      const name = document.createElement('span');
      name.className = 'lane__name';
      name.textContent = ch.name ?? '';
      label.append(id, pin, name);
      lane.append(label);
      const canvas = document.createElement('canvas');
      lane.append(canvas);
      this.lanesEl.append(lane);
      this.lanes.push({ kind: 'channel', ch: ch.index, canvas, height: LANE_H });
    }
    for (const dec of this.decoders) {
      const lane = document.createElement('div');
      lane.className = 'lane lane--decoder';
      const rows = dec.rows.length;
      lane.style.setProperty('--rows', rows);
      const label = document.createElement('div');
      label.className = 'lane__label';
      const title = document.createElement('span');
      title.className = 'lane__dec';
      title.textContent = dec.title;
      const sub = document.createElement('span');
      sub.className = 'lane__rows';
      sub.textContent = dec.sub;
      label.append(title, sub);
      const canvas = document.createElement('canvas');
      lane.append(label, canvas);
      this.lanesEl.append(lane);
      this.lanes.push({ kind: 'decoder', dec, canvas, height: rows * ROW_H + 8 });
    }
    this.#resize();
  }

  #resize() {
    this.dpr = window.devicePixelRatio || 1;
    const size = (c, h) => {
      const w = c.clientWidth;
      c.width = Math.max(1, Math.round(w * this.dpr));
      c.height = Math.max(1, Math.round(h * this.dpr));
      c.style.height = `${h}px`;
    };
    size(this.ruler, 30);
    for (const l of this.lanes) size(l.canvas, l.height);
    this.draw();
  }

  draw() {
    if (this.pending) return;
    this.pending = true;
    requestAnimationFrame(() => {
      this.pending = false;
      this.#drawNow();
    });
  }

  #ticks() {
    const sr = this.capture.samplerate;
    const stepS = niceStep((96 * this.spp) / sr); // ~96 px between labels
    const step = stepS * sr; // in samples
    const first = Math.ceil(this.start / step) * step;
    return { step, stepS, first };
  }

  #x(sample) {
    return ((sample - this.start) / this.spp) * this.dpr;
  }

  #drawNow() {
    this.#drawRuler();
    if (!this.capture) return;
    const ticks = this.#ticks();
    for (const l of this.lanes) {
      const ctx = l.canvas.getContext('2d');
      const { width: W, height: H } = l.canvas;
      ctx.clearRect(0, 0, W, H);
      this.#grid(ctx, W, H, ticks);
      if (l.kind === 'channel') this.#drawChannel(ctx, W, H, l.ch);
      else this.#drawDecoder(ctx, W, l.dec);
      this.#overlay(ctx, W, H);
    }
    this.#updateReadout();
    this.onChange?.();
  }

  /** Visible sample range, or the span between cursors A and B when both are set. */
  get range() {
    const { a, b } = this.cursors;
    if (a != null && b != null && a !== b) return { start: Math.min(a, b), end: Math.max(a, b), cursors: true };
    const len = this.capture?.length ?? 0;
    return { start: Math.max(0, Math.floor(this.start)), end: Math.min(len, Math.ceil(this.start + this.viewSamples)), cursors: false };
  }

  #grid(ctx, W, H, { step, first }) {
    ctx.strokeStyle = 'rgba(22,26,27,0.07)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    for (let s = first; ; s += step) {
      const x = Math.round(this.#x(s)) + 0.5;
      if (x > W) break;
      ctx.moveTo(x, 0);
      ctx.lineTo(x, H);
    }
    ctx.stroke();
  }

  #hatch(color) {
    let p = this.patterns.get(color + this.dpr);
    if (p) return p;
    const s = Math.round(6 * this.dpr);
    const c = new OffscreenCanvas(s, s);
    const g = c.getContext('2d');
    g.strokeStyle = color;
    g.globalAlpha = 0.55;
    g.lineWidth = Math.max(1, this.dpr);
    g.beginPath();
    g.moveTo(0, s);
    g.lineTo(s, 0);
    g.moveTo(-s / 2, s / 2);
    g.lineTo(s / 2, -s / 2);
    g.moveTo(s / 2, s * 1.5);
    g.lineTo(s * 1.5, s / 2);
    g.stroke();
    p = this.ruler.getContext('2d').createPattern(c, 'repeat');
    this.patterns.set(color + this.dpr, p);
    return p;
  }

  #drawChannel(ctx, W, H, ch) {
    const color = WIRES[ch];
    const cols = this.capture.columns(this.start, this.spp / this.dpr, W);
    const bit = 1 << ch;
    const yHi = Math.round(PAD * this.dpr) + 0.5;
    const yLo = Math.round(H - PAD * this.dpr) - 0.5;
    const bands = [];
    ctx.strokeStyle = color;
    ctx.lineWidth = Math.max(1, Math.round(1.5 * this.dpr));
    ctx.beginPath();
    let runStart = 0;
    let runLvl = -2;
    let prevLvl = -1;
    const flush = (end) => {
      if (runLvl === 0 || runLvl === 1) {
        const y = runLvl ? yHi : yLo;
        if ((prevLvl === 0 || prevLvl === 1) && prevLvl !== runLvl) {
          ctx.moveTo(runStart + 0.5, yHi);
          ctx.lineTo(runStart + 0.5, yLo);
        }
        ctx.moveTo(runStart, y);
        ctx.lineTo(end, y);
      } else if (runLvl === 2) {
        if (end - runStart <= 2) {
          for (let x = runStart; x < end; x++) {
            ctx.moveTo(x + 0.5, yHi);
            ctx.lineTo(x + 0.5, yLo);
          }
        } else {
          bands.push([runStart, end]);
        }
      }
      prevLvl = runLvl;
    };
    for (let c = 0; c < W; c++) {
      const o = cols[2 * c];
      const a = cols[2 * c + 1];
      const lvl = a & ~o & 0xff ? -1 : a & bit ? 1 : o & bit ? 2 : 0;
      if (lvl !== runLvl) {
        if (c > 0) flush(c);
        runStart = c;
        runLvl = lvl;
      }
    }
    flush(W);
    ctx.stroke();
    if (bands.length) {
      ctx.fillStyle = this.#hatch(color);
      ctx.beginPath();
      for (const [a, b] of bands) {
        ctx.rect(a, yHi, b - a, yLo - yHi);
      }
      ctx.fill();
      ctx.stroke();
    }
  }

  #drawDecoder(ctx, W, dec) {
    const anns = dec.anns;
    const spp = this.spp / this.dpr;
    const d = this.dpr;
    ctx.font = `500 ${Math.round(11 * d)}px "Martian Mono", ui-monospace, monospace`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    dec.rows.forEach((_, r) => {
      const list = anns.byRow[r] ?? [];
      const y0 = Math.round((4 + r * ROW_H + 2) * d);
      const h = Math.round((ROW_H - 4) * d);
      // First annotation that may be visible.
      let lo = 0;
      let hi = list.length;
      while (lo < hi) {
        const m = (lo + hi) >> 1;
        if (anns.start[list[m]] < this.start) lo = m + 1;
        else hi = m;
      }
      let lastPx = -1;
      for (let i = Math.max(0, lo - 1); i < list.length; i++) {
        const k = list[i];
        const x0 = (anns.start[k] - this.start) / spp;
        if (x0 > W) break;
        const x1 = (anns.end[k] - this.start) / spp;
        if (x1 < 0) continue;
        const info = KINDS[anns.kind[k]] ?? KINDS[1];
        const tone = info.tone === 'color' ? colorTone(anns.value[k]) : TONES[info.tone];
        if (x1 - x0 < 3 * d) {
          const px = Math.floor(x0);
          if (px === lastPx) continue;
          lastPx = px;
          ctx.fillStyle = tone.stroke;
          ctx.fillRect(px, y0, Math.max(1, Math.round(d)), h);
          continue;
        }
        const bx = Math.round(x0) + 0.5;
        const bw = Math.max(1, Math.round(x1 - x0) - 1);
        ctx.fillStyle = tone.fill;
        ctx.strokeStyle = tone.stroke;
        ctx.lineWidth = Math.max(1, Math.round(d));
        ctx.beginPath();
        ctx.roundRect(bx, y0 + 0.5, bw, h - 1, 3 * d);
        ctx.fill();
        ctx.stroke();
        // Centre the label in the visible part of the box.
        const label = info.box(anns.value[k]);
        const vx0 = Math.max(bx, 0);
        const vx1 = Math.min(bx + bw, W);
        if (ctx.measureText(label).width + 8 * d < vx1 - vx0) {
          ctx.fillStyle = tone.text;
          ctx.fillText(label, (vx0 + vx1) / 2, y0 + h / 2 + d);
        }
      }
    });
  }

  #overlay(ctx, W, H) {
    const line = (sample, color, dash) => {
      if (sample == null) return;
      const x = Math.round(this.#x(sample)) + 0.5;
      if (x < 0 || x > W) return;
      ctx.save();
      ctx.strokeStyle = color;
      ctx.lineWidth = Math.max(1, this.dpr);
      if (dash) ctx.setLineDash([3 * this.dpr, 3 * this.dpr]);
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, H);
      ctx.stroke();
      ctx.restore();
    };
    line(this.hover, 'rgba(22,26,27,0.35)', true);
    line(this.cursors.a, '#1f6b4f');
    line(this.cursors.b, '#1f6b4f', true);
  }

  #drawRuler() {
    const c = this.ruler;
    const ctx = c.getContext('2d');
    const { width: W, height: H } = c;
    const d = this.dpr;
    ctx.clearRect(0, 0, W, H);
    if (!this.capture) return;
    const { step, stepS, first } = this.#ticks();
    ctx.strokeStyle = 'rgba(22,26,27,0.5)';
    ctx.fillStyle = '#4a5356';
    ctx.lineWidth = Math.max(1, d);
    ctx.font = `${Math.round(10.5 * d)}px "Martian Mono", ui-monospace, monospace`;
    ctx.textBaseline = 'top';
    ctx.textAlign = 'left';
    const sr = this.capture.samplerate;
    // Unit from the largest time on screen ("3.9 ms", not "3900 µs"),
    // decimals from the tick step.
    const tEnd = Math.max(stepS, (this.start + this.viewSamples) / sr);
    let unit = UNITS[UNITS.length - 1];
    for (const u of UNITS) {
      if (tEnd >= u[0] * 0.999) {
        unit = u;
        break;
      }
    }
    const decimals = Math.max(0, -Math.floor(Math.log10(stepS / unit[0]) + 1e-9));
    ctx.beginPath();
    for (let s = first - step; ; s += step / 5) {
      const x = Math.round(this.#x(s)) + 0.5;
      if (x > W) break;
      if (x < 0) continue;
      const major = Math.abs(s / step - Math.round(s / step)) < 1e-6;
      ctx.moveTo(x, H);
      ctx.lineTo(x, H - (major ? 9 : 4) * d);
      if (major) {
        const t = s / sr / unit[0];
        ctx.fillText(`${t.toFixed(decimals)} ${unit[1]}`, x + 3 * d, 5 * d);
      }
    }
    ctx.stroke();
    for (const [name, sample] of [['A', this.cursors.a], ['B', this.cursors.b]]) {
      if (sample == null) continue;
      const x = this.#x(sample);
      if (x < 0 || x > W) continue;
      ctx.fillStyle = '#1f6b4f';
      ctx.beginPath();
      ctx.moveTo(x - 6 * d, H - 12 * d);
      ctx.lineTo(x + 6 * d, H - 12 * d);
      ctx.lineTo(x, H);
      ctx.fill();
      ctx.fillStyle = '#f5f7f6';
      ctx.font = `600 ${Math.round(8 * d)}px "Martian Mono", ui-monospace, monospace`;
      ctx.textAlign = 'center';
      ctx.fillText(name, x, H - 11.5 * d);
      ctx.textAlign = 'left';
      ctx.font = `${Math.round(10.5 * d)}px "Martian Mono", ui-monospace, monospace`;
    }
  }

  #updateReadout() {
    const sr = this.capture.samplerate;
    const { a, b } = this.cursors;
    const parts = [];
    if (a == null && b == null) {
      this.readout.textContent = 'Click to place cursor A, Shift-click for B';
      return;
    }
    if (a != null) parts.push(`A ${fmtTime(a / sr)}`);
    if (b != null) parts.push(`B ${fmtTime(b / sr)}`);
    if (a != null && b != null) {
      const dt = Math.abs(b - a) / sr;
      parts.push(`Δ ${fmtTime(dt)}${dt > 0 ? ` · ${fmtRate(1 / dt)}` : ''}`);
    }
    this.readout.textContent = parts.join('   ');
  }

  #sampleAt(clientX) {
    const c = this.lanes[0]?.canvas ?? this.ruler;
    const x = clientX - c.getBoundingClientRect().left;
    return { x, sample: this.start + x * this.spp };
  }

  #bindPointer() {
    const el = this.lanesEl;
    let drag = null;
    const onCanvas = (e) => e.target instanceof HTMLCanvasElement;
    el.addEventListener('pointerdown', (e) => {
      if (!this.capture || !onCanvas(e) || e.button !== 0) return;
      // Remember the lane now: once the pointer is captured, later events
      // target the container, not the canvas.
      drag = { x: e.clientX, start: this.start, moved: false, lane: this.lanes.find((l) => l.canvas === e.target) };
      el.setPointerCapture(e.pointerId);
    });
    el.addEventListener('pointermove', (e) => {
      if (!this.capture) return;
      if (drag) {
        const dx = e.clientX - drag.x;
        if (Math.abs(dx) > 3) drag.moved = true;
        if (drag.moved) {
          this.start = drag.start - dx * this.spp;
          this.#clamp();
          el.classList.add('is-panning');
        }
      }
      this.hover = onCanvas(e) || drag ? Math.round(this.#sampleAt(e.clientX).sample) : null;
      this.draw();
    });
    el.addEventListener('pointerup', (e) => {
      if (!drag) return;
      el.classList.remove('is-panning');
      if (!drag.moved && drag.lane) {
        let s = Math.max(0, Math.round(this.#sampleAt(e.clientX).sample));
        // On a channel lane, snap to an edge within 8 px.
        if (drag.lane.kind === 'channel') {
          const snap = this.capture.nearestEdge(drag.lane.ch, s, Math.max(2, 8 * this.spp));
          if (snap >= 0) s = snap;
        }
        if (e.shiftKey) this.cursors.b = s;
        else this.cursors.a = s;
      }
      drag = null;
      this.draw();
    });
    el.addEventListener('pointerleave', () => {
      this.hover = null;
      this.draw();
    });
    el.addEventListener(
      'wheel',
      (e) => {
        if (!this.capture) return;
        e.preventDefault();
        const horizontal = e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY);
        if (horizontal) this.pan(e.deltaX || e.deltaY);
        else this.zoom(Math.exp(e.deltaY * 0.0015), this.#sampleAt(e.clientX).x);
      },
      { passive: false },
    );
  }

  clearCursors() {
    this.cursors = { a: null, b: null };
    this.draw();
  }
}
