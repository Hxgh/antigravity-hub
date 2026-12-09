import { afterEach, describe, expect, it, vi } from "vitest";
import {
  captureWebPairingTicket,
  clearLegacyWebAccessToken,
  clearWebPairingTicket,
  createWebPairingLink,
  getWebPairingTicket,
  loginWithDeviceKey,
  restoreWebAuth,
} from "../src/client/api";

describe("Web Access privacy", () => {
  afterEach(() => {
    clearWebPairingTicket();
    vi.unstubAllGlobals();
  });

  it("creates and captures a pairing ticket in a fragment without redeeming automatically", async () => {
    const ticket = "fixture-only-one-time-pairing-ticket";
    const fetch = vi.fn().mockResolvedValueOnce(Response.json({ ticket, expiresInSeconds: 120 }));
    vi.stubGlobal("fetch", fetch);
    const link = await createWebPairingLink("http://127.0.0.1:2520/");
    expect(link).toBe("http://127.0.0.1:2520/#pair=" + ticket);
    const replaceState = vi.fn();
    vi.stubGlobal("window", { location: new URL(link), history: { state: null, replaceState } });
    captureWebPairingTicket();
    expect(replaceState).toHaveBeenCalledWith(null, "", "/");
    expect(getWebPairingTicket()).toBe(ticket);
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("migrates an existing device session and stops sending a JS-readable token", async () => {
    const saved = new Map([["ah.web.sessionToken", "legacy-fixture-session"]]);
    const localStorage = {
      getItem: (key: string) => saved.get(key) ?? null,
      removeItem: (key: string) => saved.delete(key),
      setItem: vi.fn(),
    };
    vi.stubGlobal("window", { localStorage });
    const fetch = vi.fn()
      .mockResolvedValueOnce(Response.json({ ok: true }))
      .mockResolvedValueOnce(Response.json({ authenticated: true, requiresAuth: true }))
      .mockResolvedValueOnce(Response.json({ deviceId: "fixture-device", deviceName: "Test browser" }));
    vi.stubGlobal("fetch", fetch);
    expect((await restoreWebAuth()).authenticated).toBe(true);
    expect(fetch).toHaveBeenNthCalledWith(1, "/api/auth/session", expect.objectContaining({
      headers: expect.objectContaining({ Authorization: "Bearer legacy-fixture-session" }),
    }));
    expect(fetch).toHaveBeenNthCalledWith(2, "/api/auth/status", expect.objectContaining({
      headers: { Accept: "application/json" },
      credentials: "same-origin",
    }));
    await loginWithDeviceKey("local-fixture-device-key");
    expect(saved.size).toBe(0);
    expect(localStorage.setItem).not.toHaveBeenCalled();
  });

  it("removes old login parameters without reading or submitting them", () => {
    const replaceState = vi.fn();
    const fetch = vi.fn();
    vi.stubGlobal("window", {
      location: {
        href: "http://127.0.0.1:2520/?token=example-only&view=grid&token=example-duplicate#settings",
      },
      history: { replaceState },
    });
    vi.stubGlobal("fetch", fetch);

    expect(clearLegacyWebAccessToken()).toBeUndefined();
    expect(replaceState).toHaveBeenCalledExactlyOnceWith({}, "", "/?view=grid#settings");
    expect(fetch).not.toHaveBeenCalled();
  });
});
