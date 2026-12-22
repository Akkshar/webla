// Offline support. Network first: online, every file comes fresh from the
// server (so a deploy is never mixed with older cached files); offline,
// the last copy of each file is served from the cache.
//
// Our own files are cached under their path without the query string, so
// /webla/?demo=sensors and /webla/ share one entry. (v1 cached by full
// URL and could pair an old index.html with a new app.js.)
const CACHE = 'webla-v3';
const SHELL = [
  './',
  'index.html',
  'style.css',
  'src/app.js',
  'src/checks.js',
  'src/core.js',
  'src/fx2lafw.js',
  'src/kinds.js',
  'src/scope.js',
  'src/trigger.js',
  'core.wasm',
  'manifest.webmanifest',
  'icon.svg',
];

self.addEventListener('install', (e) => {
  e.waitUntil(
    caches
      .open(CACHE)
      .then((c) => c.addAll(SHELL))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener('activate', (e) => {
  e.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

// Only same-origin GETs for the shell list or fonts/*.woff2 are handled;
// everything else (other origins, firmware/, unknown paths) goes straight
// to the network.
function shellKey(url) {
  if (url.origin !== self.location.origin) return null;
  const scope = new URL(self.registration.scope);
  if (!url.pathname.startsWith(scope.pathname)) return null;
  const rel = url.pathname.slice(scope.pathname.length);
  const listed = SHELL.some((p) => new URL(p, scope).pathname === url.pathname);
  if (!listed && !/^fonts\/[^/]+\.woff2$/.test(rel)) return null;
  return url.origin + url.pathname;
}

self.addEventListener('fetch', (e) => {
  const req = e.request;
  if (req.method !== 'GET') return;
  const key = shellKey(new URL(req.url));
  if (!key) return;
  e.respondWith(
    (async () => {
      const cache = await caches.open(CACHE);
      try {
        const res = await fetch(req);
        if (res.ok) e.waitUntil(cache.put(key, res.clone()));
        return res;
      } catch (err) {
        const hit = await cache.match(key);
        if (hit) return hit;
        throw err;
      }
    })(),
  );
});
