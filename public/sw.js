const CACHE_PREFIX = "ah-shell-";
const SHELL_CACHE = CACHE_PREFIX + "v12";
const OFFLINE_PAGE = "/offline.html";
const APP_ENTRY_PATHS = new Set(["/", "/index.html"]);

self.addEventListener("install", (event) => {
  event.waitUntil((async () => {
    const request = new Request(new URL(OFFLINE_PAGE, self.location.origin), {
      cache: "reload",
      credentials: "omit",
      redirect: "error",
    });
    const cache = await caches.open(SHELL_CACHE);
    await cache.add(request);
    await self.skipWaiting();
  })());
});

self.addEventListener("activate", (event) => {
  event.waitUntil((async () => {
    const keys = await caches.keys();
    await Promise.all(keys
      .filter((key) => key.startsWith(CACHE_PREFIX) && key !== SHELL_CACHE)
      .map((key) => caches.delete(key)));
    await self.clients.claim();
  })());
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET" || request.mode !== "navigate" || request.headers.has("Authorization")) return;

  const url = new URL(request.url);
  if (url.origin !== self.location.origin || url.search || url.hash || !APP_ENTRY_PATHS.has(url.pathname)) return;

  event.respondWith(networkFirstNavigation(request));
});

async function networkFirstNavigation(request) {
  let response;
  try {
    response = await fetch(request);
    if (![502, 503, 504].includes(response.status)) return response;
  } catch {
    // A stopped local server refuses the connection.
  }

  try {
    const cache = await caches.open(SHELL_CACHE);
    const page = await cache.match(OFFLINE_PAGE);
    if (page) return page;
  } catch {
    // The browser may have evicted the offline page.
  }

  return response || Response.error();
}
