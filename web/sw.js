// Offline support: serve the app from cache, refresh the cache in the
// background (stale-while-revalidate). Only same-origin files and the two
// Google Fonts hosts are cached; captures never leave the page.
const CACHE = 'webla-v1';
const SHELL = [
  './',
  'index.html',
  'style.css',
  'src/app.js',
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

self.addEventListener('fetch', (e) => {
  const req = e.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  const own = url.origin === self.location.origin;
  if (!own && !/^fonts\.(googleapis|gstatic)\.com$/.test(url.hostname)) return;
  e.respondWith(
    caches.open(CACHE).then(async (cache) => {
      // ?demo and other query strings share the cached page.
      const hit = await cache.match(req, { ignoreSearch: own });
      const fresh = fetch(req)
        .then((res) => {
          if (res.ok) cache.put(req, res.clone());
          return res;
        })
        .catch(() => hit);
      if (hit) {
        e.waitUntil(fresh);
        return hit;
      }
      return fresh;
    }),
  );
});
