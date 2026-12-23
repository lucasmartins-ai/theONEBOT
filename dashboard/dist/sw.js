// theONEBOT PWA service worker (v12)
// Stale-while-revalidate for immutable static assets & icons; network-first for navigation.
// Strictly NEVER caches /api/* requests, authenticated requests, redirects to /api/*, or no-store responses.
const CACHE_NAME = 'theonebot-shell-v12';
const PRECACHE_URLS = [
  '/',
  '/manifest.webmanifest',
  '/apple-touch-icon.png',
  '/icon-192.png',
];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(CACHE_NAME)
      .then(async (cache) => {
        await Promise.allSettled(PRECACHE_URLS.map((u) => cache.add(u)));
        // Also precache the hashed JS/CSS entry bundles referenced by index.html so
        // cold offline boots immediately after a SW upgrade still start cleanly.
        const htmlRes = await cache.match('/');
        if (htmlRes) {
          const html = await htmlRes.clone().text();
          const assetPaths = new Set();
          const re = /(?:src|href)=["'](\/assets\/[^"']+)["']/g;
          let m;
          while ((m = re.exec(html)) !== null) {
            assetPaths.add(m[1]);
          }
          if (assetPaths.size > 0) {
            await cache.addAll([...assetPaths]).catch(() => undefined);
          }
        }
      })
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

function isSafeToCacheResponse(res, fallbackUrl) {
  if (!res || !res.ok || res.type !== 'basic' || res.redirected) return false;
  try {
    const finalUrl = new URL(res.url || fallbackUrl);
    if (finalUrl.origin !== self.location.origin || finalUrl.pathname.startsWith('/api/')) {
      return false;
    }
  } catch {
    return false;
  }
  const cc = (res.headers.get('cache-control') || '').toLowerCase();
  if (cc.includes('no-store') || cc.includes('private')) return false;
  return true;
}

self.addEventListener('fetch', (event) => {
  const req = event.request;
  const url = new URL(req.url);
  if (
    req.method !== 'GET' ||
    url.origin !== self.location.origin ||
    url.pathname.startsWith('/api/') ||
    req.headers.has('authorization')
  ) {
    return;
  }

  // Immutable hashed assets & icons: stale-while-revalidate for instant mobile boot.
  if (
    url.pathname.startsWith('/assets/') ||
    url.pathname.endsWith('.png') ||
    url.pathname.endsWith('.svg')
  ) {
    event.respondWith(
      caches.open(CACHE_NAME).then(async (cache) => {
        const cached = await cache.match(req);
        const fetched = fetch(req)
          .then((res) => {
            if (isSafeToCacheResponse(res, req.url)) {
              void cache.put(req, res.clone());
            }
            return res;
          })
          .catch(() => cached);
        return cached ?? fetched;
      }),
    );
    return;
  }

  // Navigation / index.html: network-first with cached fallback when Tailnet blips.
  event.respondWith(
    fetch(req)
      .then((res) => {
        if (isSafeToCacheResponse(res, req.url)) {
          const clone = res.clone();
          void caches.open(CACHE_NAME).then((cache) => cache.put(req, clone));
        }
        return res;
      })
      .catch(() => caches.match(req)),
  );
});
