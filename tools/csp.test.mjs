// node --test tools/csp.test.mjs
// Guards the CSP meta tag and keeps HTML sinks out of web/.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const WEB = fileURLToPath(new URL('../web/', import.meta.url));
const FIXTURE = fileURLToPath(new URL('./fixtures/csp-bad/', import.meta.url));

const POLICY =
  "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:; " +
  "font-src 'self'; connect-src 'self'; worker-src 'self'; manifest-src 'self'; base-uri 'none'; " +
  "form-action 'none'; require-trusted-types-for 'script'; trusted-types webla";

// Allow-list: put `csp-allow: <rule> <reason>` in a comment on the offending line or the line above.
const ALLOW = /csp-allow:\s*([\w-]+)\s*(.*)/;

const SINKS = [
  ['innerHTML', /\binnerHTML\b/],
  ['outerHTML', /\bouterHTML\b/],
  ['insertAdjacentHTML', /\binsertAdjacentHTML\b/],
  ['document.write', /\bdocument\s*\.\s*write(ln)?\b/],
  ['eval', /\beval\s*\(/],
  ['new-Function', /\bnew\s+Function\b/],
  ['timer-string', /\b(setTimeout|setInterval)\s*\(\s*(['"`]|String\b)/],
  ['setAttribute-style', /setAttribute\s*\(\s*['"`]style['"`]/i],
  ['setAttribute-on', /setAttribute\s*\(\s*['"`]on/i],
];
const HOST = /(?:https?:)?\/\/[a-z0-9][a-z0-9.-]*\.[a-z]{2,}/i;

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    else out.push(p);
  }
  return out;
}

function allowed(lines, i, rule, used) {
  for (const j of [i, i - 1]) {
    const m = lines[j] && ALLOW.exec(lines[j]);
    if (m && m[1] === rule) {
      used.push(`${rule}: ${m[2] || '(no reason given)'}`);
      return true;
    }
  }
  return false;
}

// Each problem is "file:line: message".
export function scanJs(file, text, used = []) {
  const lines = text.split('\n');
  const bad = [];
  lines.forEach((line, i) => {
    for (const [rule, re] of SINKS) {
      if (re.test(line) && !allowed(lines, i, rule, used)) bad.push(`${file}:${i + 1}: forbidden ${rule}`);
    }
  });
  return bad;
}

export function scanSw(file, text, used = []) {
  const lines = text.split('\n');
  const bad = [];
  lines.forEach((line, i) => {
    if (HOST.test(line) && !allowed(lines, i, 'host', used)) bad.push(`${file}:${i + 1}: cross-origin host`);
  });
  return bad;
}

export function scanHtml(file, text) {
  const bad = [];
  const at = (idx) => text.slice(0, idx).split('\n').length;
  const head = /<head[^>]*>\s*(<meta\b[^>]*>)/i.exec(text);
  const first = head && head[1];
  const policy = first && /http-equiv\s*=\s*"Content-Security-Policy"/i.test(first) && /content\s*=\s*"([^"]*)"/i.exec(first);
  if (!policy) bad.push(`${file}:${at(head ? head.index : 0)}: first element in <head> is not the CSP meta tag`);
  else if (policy[1] !== POLICY) bad.push(`${file}:${at(head.index)}: CSP differs from the agreed policy`);
  let m;
  const scripts = /<script\b([^>]*)>([\s\S]*?)<\/script>/gi;
  while ((m = scripts.exec(text))) {
    if (m[2].trim() !== '') bad.push(`${file}:${at(m.index)}: inline <script> body`);
  }
  const tags = /<([a-z][\w-]*)\b([^>]*)>/gi;
  while ((m = tags.exec(text))) {
    const [, tag, attrs] = m;
    if (tag.toLowerCase() === 'style') bad.push(`${file}:${at(m.index)}: <style> element`);
    if (/(^|\s)on[a-z]+\s*=/i.test(attrs)) bad.push(`${file}:${at(m.index)}: on* attribute`);
    if (/(^|\s)style\s*=/i.test(attrs)) bad.push(`${file}:${at(m.index)}: style= attribute`);
    // Plain links the user clicks are navigation, not loads; every other tag must stay same-origin.
    if (tag.toLowerCase() !== 'a' && /(src|href|action|data)\s*=\s*["']?(https?:)?\/\//i.test(attrs)) {
      bad.push(`${file}:${at(m.index)}: URL to another origin`);
    }
  }
  return bad;
}

function scanTree(root, report) {
  const bad = [];
  const used = [];
  for (const p of walk(root)) {
    const rel = relative(root, p);
    const text = readFileSync(p, 'utf8');
    if (rel === 'index.html') bad.push(...scanHtml(rel, text));
    else if (rel.endsWith('.js')) {
      bad.push(...scanJs(rel, text, used));
      if (rel === 'sw.js') bad.push(...scanSw(rel, text, used));
    }
  }
  if (report && used.length) console.log(`# csp-allow exceptions in use:\n#   ${used.join('\n#   ')}`);
  return bad;
}

test('web/ keeps the CSP and has no HTML sinks', () => {
  const bad = scanTree(WEB, true);
  assert.deepEqual(bad, []);
});

test('index.html links to other origins only through <a>', () => {
  const html = readFileSync(join(WEB, 'index.html'), 'utf8');
  const hrefs = [...html.matchAll(/<a\b[^>]*href\s*=\s*"(https?:[^"]*)"/gi)].map((m) => m[1]);
  for (const h of hrefs) assert.match(h, /^https:\/\//, `non-https link ${h}`);
});

test('a deliberately broken copy fails with file and line', () => {
  const bad = scanTree(FIXTURE, false);
  const want = [
    'index.html:5: first element in <head> is not the CSP meta tag',
    'index.html:9: inline <script> body',
    'index.html:10: <style> element',
    'index.html:12: on* attribute',
    'index.html:12: style= attribute',
    'index.html:13: URL to another origin',
    'sw.js:1: cross-origin host',
    'sw.js:2: forbidden innerHTML',
    'sw.js:3: forbidden eval',
    'sw.js:4: forbidden timer-string',
    'sw.js:5: forbidden setAttribute-style',
    'sw.js:6: forbidden document.write',
  ];
  assert.deepEqual(bad.slice().sort(), want.slice().sort());
});

test('an allow marker lets one line through and is reported', () => {
  const used = [];
  const src = '// csp-allow: eval needed for X\neval("1");\neval("2");';
  assert.deepEqual(scanJs('a.js', src, used), ['a.js:3: forbidden eval']);
  assert.deepEqual(used, ['eval: needed for X']);
});
