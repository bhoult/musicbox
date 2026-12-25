// What this browser fetched of musicbox, kept to open and play it again:
// at once, and with no network at all. GitHub Pages lets a browser keep a
// file ten minutes; this keeps each till its stamp (tools/stamp-page.sh)
// changes. The page itself is asked for anew each time it opens and what is
// kept used only when it will not come, so a new version is never held up.

const KEPT = 'musicbox';
const HOME = new URL('./', self.location).href;
// how long the network has to answer for the page before what is kept opens
const WAIT = 4000;

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));

async function put(key, r) {
  // (whole answers alone; no room for it: it is fetched again next time)
  if (r.ok && r.status === 200) await (await caches.open(KEPT)).put(key, r).catch(() => {});
}

async function page(e) {
  const fresh = fetch(e.request).then((r) => {
    e.waitUntil(put(HOME, r.clone()));
    return r;
  });
  const kept = await caches.match(HOME);
  if (!kept) return fresh;
  const late = new Promise((r) => setTimeout(r, WAIT, null));
  return (await Promise.race([fresh.catch(() => null), late])) ?? kept;
}

// a recording: the one kept, for good. A file of the page's: the one kept,
// and asked for again behind it, so that one caught halfway through a
// release is put right by the next visit.
async function stamped(e, recording) {
  const kept = await caches.match(e.request.url);
  if (kept && recording) return kept;
  const fresh = fetch(e.request.url, kept ? { cache: 'no-cache' } : {}).then((r) => {
    e.waitUntil(put(e.request.url, r.clone()));
    return r;
  });
  if (!kept) return fresh;
  e.waitUntil(fresh.catch(() => {}));
  return kept;
}

self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== 'GET' || !url.href.startsWith(HOME)) return;
  if (e.request.mode === 'navigate') {
    if (url.origin + url.pathname === HOME) e.respondWith(page(e));
  } else if (url.searchParams.get('r') && !url.searchParams.has('v')) {
    e.respondWith(stamped(e, true));
  } else if (url.searchParams.get('v')) {
    e.respondWith(stamped(e, false));
  }
});

// the page, open: its stamps (whatever is kept under others is let go), and
// what it fetched before this was here to keep it
self.addEventListener('message', (e) => {
  const { v, r, had } = e.data;
  e.waitUntil(
    (async () => {
      const c = await caches.open(KEPT);
      for (const q of await c.keys()) {
        const p = new URL(q.url).searchParams;
        const old = p.has('v') ? p.get('v') !== v : p.has('r') && p.get('r') !== r;
        if (old) await c.delete(q);
      }
      for (const url of [HOME, ...had]) {
        if (!(await c.match(url))) await fetch(url).then((a) => put(url, a)).catch(() => {});
      }
    })(),
  );
});
