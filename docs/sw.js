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

// (kept only once all it takes to begin is kept too: see the message below)
async function page(e) {
  const fresh = fetch(e.request);
  const kept = await caches.match(HOME);
  if (!kept) return fresh;
  const late = new Promise((r) => setTimeout(r, WAIT, null));
  const r = await Promise.race([fresh.catch(() => null), late]);
  return r?.ok ? r : kept;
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

// the page, open: its stamps, all it takes to begin (`core`), and what else
// it fetched before this was here to keep it. The core first, then the page
// that asks for it, and only then what older ones were kept with let go: at
// every moment one whole version opens with no network.
self.addEventListener('message', (e) => {
  const { v, r, core, had } = e.data;
  e.waitUntil(
    (async () => {
      const c = await caches.open(KEPT);
      const get = async (url) => {
        if (await c.match(url)) return;
        const a = await fetch(url);
        if (!a.ok) throw new Error(`${url}: ${a.status}`);
        await c.put(url, a);
      };
      for (const url of core) await get(url);
      const home = await fetch(HOME, { cache: 'no-cache' });
      if (!home.ok || !(await home.clone().text()).includes(`app.js?v=${v}`)) return;
      await c.put(HOME, home);
      for (const q of await c.keys()) {
        const p = new URL(q.url).searchParams;
        const old = p.has('v') ? p.get('v') !== v : p.has('r') && p.get('r') !== r;
        if (old) await c.delete(q);
      }
      for (const url of had) await get(url).catch(() => {});
    })().catch(() => {}),
  );
});
