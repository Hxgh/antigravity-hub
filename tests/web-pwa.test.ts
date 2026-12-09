import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { afterEach, describe, expect, it, vi } from "vitest";
import { installMobileZoomGuards, registerPwaServiceWorker } from "../src/client/lib/pwa";

const origin = "http://127.0.0.1:2520";
const worker = readFileSync(new URL("../public/sw.js", import.meta.url), "utf8");

function setupWorker() {
  const handlers = new Map<string, (event: unknown) => void>();
  const cache = { add: vi.fn().mockResolvedValue(undefined), match: vi.fn() };
  const caches = {
    open: vi.fn().mockResolvedValue(cache),
    keys: vi.fn().mockResolvedValue(["ah-shell-v11", "ah-shell-v12", "another-app"]),
    delete: vi.fn().mockResolvedValue(true),
  };
  const skipWaiting = vi.fn();
  const claim = vi.fn();
  const fetch = vi.fn();
  runInNewContext(worker, {
    Request,
    Response,
    URL,
    caches,
    fetch,
    self: {
      location: { origin },
      skipWaiting,
      clients: { claim },
      addEventListener: (type: string, handler: (event: unknown) => void) => handlers.set(type, handler),
    },
  });
  return { cache, caches, handlers, skipWaiting, claim, fetch };
}

function navigation(path: string, headers = new Headers()) {
  return { url: new URL(path, origin).href, mode: "navigate", method: "GET", headers };
}

describe("PWA service worker", () => {
  it("installs only the public offline page without credentials and removes old app caches", async () => {
    const { handlers, caches, cache, skipWaiting, claim } = setupWorker();
    for (const type of ["install", "activate"]) {
      const waitUntil = vi.fn();
      handlers.get(type)?.({ waitUntil });
      expect(waitUntil).toHaveBeenCalledTimes(1);
      await waitUntil.mock.calls[0]?.[0];
    }
    const request = cache.add.mock.calls[0]?.[0] as Request;
    expect(cache.add).toHaveBeenCalledTimes(1);
    expect(request.url).toBe(origin + "/offline.html");
    expect(request.credentials).toBe("omit");
    expect(request.redirect).toBe("error");
    expect(caches.delete).toHaveBeenCalledExactlyOnceWith("ah-shell-v11");
    expect(skipWaiting).toHaveBeenCalledTimes(1);
    expect(claim).toHaveBeenCalledTimes(1);
  });

  it("leaves API calls, authenticated requests, and non-app navigations alone", () => {
    const { handlers, cache, fetch } = setupWorker();
    for (const request of [
      navigation("/api/dashboard"),
      navigation("/?token=example-only"),
      navigation("/#pair=example-only"),
      navigation("/", new Headers({ Authorization: "Bearer example-only" })),
      navigation("https://example.com/"),
      new Request(origin + "/assets/index-example.js"),
    ]) {
      const respondWith = vi.fn();
      handlers.get("fetch")?.({ request, respondWith });
      expect(respondWith).not.toHaveBeenCalled();
    }
    expect(fetch).not.toHaveBeenCalled();
    expect(cache.add).not.toHaveBeenCalled();
  });

  it("shows the offline page when Hub is unreachable and uses the fresh app otherwise", async () => {
    const { handlers, cache, fetch } = setupWorker();
    const offline = new Response("offline page");
    const online = new Response("live HTML");
    const request = navigation("/");
    cache.match.mockResolvedValue(offline);
    fetch.mockRejectedValueOnce(new TypeError("network offline"));
    fetch.mockResolvedValueOnce(new Response(null, { status: 503 }));
    fetch.mockResolvedValueOnce(online);
    for (const expected of [offline, offline, online]) {
      const respondWith = vi.fn();
      handlers.get("fetch")?.({ request, respondWith });
      expect(respondWith).toHaveBeenCalledTimes(1);
      await expect(respondWith.mock.calls[0]?.[0]).resolves.toBe(expected);
    }
    expect(cache.match).toHaveBeenCalledTimes(2);
    expect(cache.match).toHaveBeenCalledWith("/offline.html");
    expect(cache.add).not.toHaveBeenCalled();
  });
});

describe("Browser-native PWA setup", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  function stubBrowser(secure: boolean, hasServiceWorker = true) {
    const register = vi.fn().mockResolvedValue(undefined);
    const window = Object.assign(new EventTarget(), { isSecureContext: secure });
    vi.stubGlobal("window", window);
    vi.stubGlobal("navigator", hasServiceWorker ? { serviceWorker: { register } } : {});
    return { window, register };
  }

  it("provides a stable install identity and a public entry from the manifest", () => {
    const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
    expect(html).toContain('<link rel="manifest" href="/manifest.webmanifest"');
    const manifest = JSON.parse(readFileSync(new URL("../public/manifest.webmanifest", import.meta.url), "utf8"));
    expect(manifest).toMatchObject({
      id: "/",
      start_url: "/",
      scope: "/",
      display: "standalone",
      name: "Antigravity Hub",
      short_name: "Antigravity Hub",
    });
    expect(html).toContain('<meta name="apple-mobile-web-app-title" content="Antigravity Hub" />');
    for (const expectedSize of ["192x192", "512x512"]) {
      const icon = manifest.icons.find((entry: { sizes: string }) => entry.sizes === expectedSize);
      expect(icon).toBeDefined();
      expect(readFileSync(new URL(`../public${icon.src}`, import.meta.url)).length).toBeGreaterThan(0);
    }
  });

  it("registers in a secure context and leaves the native install prompt to the browser", () => {
    const { window, register } = stubBrowser(true);
    registerPwaServiceWorker();
    expect(register).toHaveBeenCalledExactlyOnceWith("/sw.js", { scope: "/", updateViaCache: "none" });
    const prompt = vi.fn().mockResolvedValue(undefined);
    const event = Object.assign(new Event("beforeinstallprompt", { cancelable: true }), { prompt });
    expect(window.dispatchEvent(event)).toBe(true);
    expect(prompt).not.toHaveBeenCalled();
  });

  it("works without service workers on non-secure or unsupported origins", () => {
    const { register } = stubBrowser(false);
    registerPwaServiceWorker();
    expect(register).not.toHaveBeenCalled();

    stubBrowser(true, false);
    expect(registerPwaServiceWorker).not.toThrow();
  });

  it("locks mobile zoom in viewport meta, stylesheet, and touch/gesture listeners", () => {
    const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
    expect(html).toContain("minimum-scale=1.0, maximum-scale=1.0, user-scalable=no");

    const css = readFileSync(new URL("../src/client/index.css", import.meta.url), "utf8");
    expect(css).toContain("touch-action: pan-x pan-y;");
    expect(css).toContain("@media (pointer: coarse)");
    expect(css).toContain("@supports (-webkit-touch-callout: none)");
    expect(css).toContain("font-size: 16px !important;");
    const coarseBlock = css.slice(css.indexOf("@media (pointer: coarse)"));
    expect(coarseBlock).not.toMatch(/\bselect\b/);

    const doc = new EventTarget() as unknown as Document;
    const dispose = installMobileZoomGuards(doc);

    for (const type of ["gesturestart", "gesturechange", "gestureend"]) {
      const event = new Event(type, { cancelable: true });
      doc.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(true);
    }

    for (const type of ["touchstart", "touchmove"]) {
      const multi = Object.assign(new Event(type, { cancelable: true }), {
        touches: [{}, {}],
      });
      doc.dispatchEvent(multi);
      expect(multi.defaultPrevented).toBe(true);

      const single = Object.assign(new Event(type, { cancelable: true }), {
        touches: [{}],
      });
      doc.dispatchEvent(single);
      expect(single.defaultPrevented).toBe(false);
    }

    dispose();
    const afterDispose = Object.assign(new Event("touchstart", { cancelable: true }), {
      touches: [{}, {}],
    });
    doc.dispatchEvent(afterDispose);
    expect(afterDispose.defaultPrevented).toBe(false);
  });
});
