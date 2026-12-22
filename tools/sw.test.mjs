// node --test tools/sw.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const src = readFileSync(new URL('../web/sw.js', import.meta.url), 'utf8');

// Run sw.js against a stubbed worker scope served from https://example.test/webla/.
function load() {
  const listeners = {};
  const store = new Map();
  const fetched = [];
  const cache = {
    put: async (k, v) => void store.set(String(k), v),
    match: async (k) => store.get(String(k)),
    addAll: async () => {},
  };
  const self = {
    location: new URL('https://example.test/webla/sw.js'),
    registration: { scope: 'https://example.test/webla/' },
    addEventListener: (t, f) => (listeners[t] = f),
    skipWaiting: async () => {},
    clients: { claim: async () => {} },
  };
  const caches = { open: async () => cache, keys: async () => [], delete: async () => true };
  const fetchStub = async (req) => {
    fetched.push(req.url);
    return { ok: true, url: req.url, clone() { return this; } };
  };
  vm.runInNewContext(src, { self, caches, fetch: fetchStub, URL, Promise });

  // Returns { handled, key } for a request; key is the cache key written on a fetch.
  async function request(url, method = 'GET') {
    let responded = null;
    const pending = [];
    const e = {
      request: { url, method },
      respondWith: (p) => (responded = p),
      waitUntil: (p) => pending.push(p),
    };
    listeners.fetch(e);
    if (responded) await responded;
    await Promise.all(pending);
    return { handled: responded !== null };
  }
  return { request, store, fetched };
}

test('cross-origin, non-GET, firmware and unknown paths are not intercepted', async () => {
  const sw = load();
  const base = 'https://example.test/webla/';
  assert.equal((await sw.request('https://fonts.googleapis.com/css2?family=X')).handled, false);
  assert.equal((await sw.request('https://other.test/webla/index.html')).handled, false);
  assert.equal((await sw.request(base + 'index.html', 'POST')).handled, false);
  assert.equal((await sw.request(base + 'firmware/fx2lafw.hex')).handled, false);
  assert.equal((await sw.request(base + 'secret.json')).handled, false);
  assert.equal((await sw.request(base + 'fonts/a/b.woff2')).handled, false);
  assert.equal((await sw.request('https://example.test/other/index.html')).handled, false);
  assert.equal(sw.store.size, 0);
});

test('shell paths and fonts/*.woff2 are handled; query strings share one cache key', async () => {
  const sw = load();
  const base = 'https://example.test/webla/';
  assert.equal((await sw.request(base)).handled, true);
  assert.equal((await sw.request(base + '?demo=sensors')).handled, true);
  assert.equal((await sw.request(base + '?sw')).handled, true);
  assert.deepEqual([...sw.store.keys()], [base]);
  assert.equal((await sw.request(base + 'src/app.js?v=1')).handled, true);
  assert.equal((await sw.request(base + 'src/app.js?v=2')).handled, true);
  assert.equal((await sw.request(base + 'fonts/inter.woff2')).handled, true);
  assert.deepEqual([...sw.store.keys()].sort(), [base, base + 'src/app.js', base + 'fonts/inter.woff2'].sort());
});
