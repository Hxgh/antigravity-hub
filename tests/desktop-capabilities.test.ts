import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppTopBar } from "../src/client/components/AppTopBar";
import { SettingsModal } from "../src/client/components/SettingsModal";
import { ReleaseNotesBody, UpdateDialog } from "../src/client/components/UpdateDialog";
import { TooltipProvider } from "../src/client/components/ui/tooltip";
import {
  shouldAllowContextMenuTarget,
  shouldBlockDesktopShortcut,
} from "../src/client/lib/desktop-hardening";
import { I18nProvider, MESSAGES } from "../src/client/lib/i18n";
import { detectDesktopPlatform } from "../src/client/lib/platform";
import { ThemeProvider } from "../src/client/lib/theme";
import {
  formatUpdateBytes,
  getUpdatePercent,
  getUpdateProgressFraction,
  isActionableUpdateState,
  RESUME_IDLE_DELAY_MS,
  RESUME_RECHECK_INTERVAL_MS,
  shouldRecheckOnVisible,
} from "../src/client/lib/updater";

function renderWithAppProviders(node: React.ReactElement): string {
  return renderToStaticMarkup(
    createElement(ThemeProvider, {
      children: createElement(I18nProvider, {
        children: createElement(TooltipProvider, { children: node }),
      }),
    })
  );
}

describe("desktop hardening", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("blocks browser navigation/reload/zoom shortcuts only on desktop outside shortcut recording", () => {
    expect(shouldBlockDesktopShortcut({ key: "F5" }, false)).toBe(false);
    expect(shouldBlockDesktopShortcut({ key: "F5" }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "F3" }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "r", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "R", ctrlKey: true, shiftKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "p", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "s", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "u", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "g", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "=", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "-", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "0", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "ArrowLeft", altKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "ArrowRight", altKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "[", metaKey: true }, true)).toBe(true);
    expect(shouldBlockDesktopShortcut({ key: "]", metaKey: true }, true)).toBe(true);

    // Allow text editing shortcuts
    expect(shouldBlockDesktopShortcut({ key: "c", metaKey: true }, true)).toBe(false);
    expect(shouldBlockDesktopShortcut({ key: "v", metaKey: true }, true)).toBe(false);
    expect(shouldBlockDesktopShortcut({ key: "a", metaKey: true }, true)).toBe(false);
    expect(shouldBlockDesktopShortcut({ key: "z", metaKey: true }, true)).toBe(false);

    // Allow key combos when ShortcutField is actively recording
    const recordingTarget = {
      closest: (sel: string) =>
        sel.includes("data-shortcut-recording") ? ({} as Element) : null,
    } as unknown as EventTarget;
    expect(
      shouldBlockDesktopShortcut({ key: "r", metaKey: true, target: recordingTarget }, true)
    ).toBe(false);
  });

  it("allows native contextmenu only inside editable controls", () => {
    const inputEl = {
      closest: (sel: string) => (sel.includes("input") ? ({} as Element) : null),
    } as unknown as EventTarget;
    const divEl = {
      closest: () => null,
    } as unknown as EventTarget;

    expect(shouldAllowContextMenuTarget(inputEl)).toBe(true);
    expect(shouldAllowContextMenuTarget(divEl)).toBe(false);
    expect(shouldAllowContextMenuTarget(null)).toBe(false);
  });
});

describe("desktop platform detection", () => {
  it("distinguishes macOS, Windows, and other desktop WebViews", () => {
    expect(detectDesktopPlatform("MacIntel")).toBe("macos");
    expect(detectDesktopPlatform("Win32")).toBe("windows");
    expect(detectDesktopPlatform("Windows NT 10.0; Win64; x64")).toBe("windows");
    expect(detectDesktopPlatform("Linux x86_64")).toBe("desktop");
    expect(detectDesktopPlatform(null)).toBe("desktop");
  });
});

describe("updater state helpers and visibility throttling", () => {
  it("computes actionable state, progress fractions, and byte formatting", () => {
    expect(isActionableUpdateState({ status: "idle" })).toBe(false);
    expect(isActionableUpdateState({ status: "checking" })).toBe(false);
    expect(
      isActionableUpdateState({ status: "up_to_date", current: "0.1.0", checkedAt: 100 })
    ).toBe(false);
    expect(
      isActionableUpdateState({
        status: "error",
        current: "0.1.0",
        stage: "check",
        message: "offline",
      })
    ).toBe(false);
    expect(
      isActionableUpdateState({
        status: "error",
        current: "0.1.0",
        stage: "download",
        message: "timeout",
      })
    ).toBe(true);

    const dl = {
      status: "downloading" as const,
      current: "0.1.0",
      version: "0.2.0",
      tag: "v0.2.0",
      notes: "",
      releaseUrl: "https://github.com/Hxgh/antigravity-hub/releases/tag/v0.2.0",
      assetName: "antigravity-hub_0.2.0_macos-arm64.app.tar.gz",
      downloadedBytes: 5 * 1024 * 1024,
      totalBytes: 10 * 1024 * 1024,
    };
    expect(isActionableUpdateState(dl)).toBe(true);
    expect(getUpdateProgressFraction(dl)).toBeCloseTo(0.5);
    expect(getUpdatePercent(dl)).toBe(50);
    expect(formatUpdateBytes(5 * 1024 * 1024)).toBe("5.0 MB");
    expect(formatUpdateBytes(2048)).toBe("2 KB");
    expect(formatUpdateBytes(0)).toBe("");
  });

  it("throttles visibilitychange rechecks cleanly without interrupting active updates", () => {
    const t0 = 1_700_000_000_000;
    expect(shouldRecheckOnVisible({ status: "idle" }, t0, t0 + 5_000)).toBe(false);
    expect(shouldRecheckOnVisible({ status: "idle" }, t0, t0 + RESUME_IDLE_DELAY_MS)).toBe(true);

    const upToDate = { status: "up_to_date" as const, current: "0.1.0", checkedAt: 100 };
    expect(shouldRecheckOnVisible(upToDate, t0, t0 + 60_000)).toBe(false);
    expect(shouldRecheckOnVisible(upToDate, t0, t0 + RESUME_RECHECK_INTERVAL_MS)).toBe(true);

    const checkErr = {
      status: "error" as const,
      current: "0.1.0",
      stage: "check" as const,
      message: "network",
    };
    expect(shouldRecheckOnVisible(checkErr, t0, t0 + 60_000)).toBe(false);
    expect(shouldRecheckOnVisible(checkErr, t0, t0 + RESUME_RECHECK_INTERVAL_MS)).toBe(true);

    expect(
      shouldRecheckOnVisible(
        {
          status: "available",
          current: "0.1.0",
          version: "0.2.0",
          tag: "v0.2.0",
          notes: "",
          releaseUrl: "https://github.com/Hxgh/antigravity-hub/releases",
          assetName: "a.tar.gz",
          totalBytes: 100,
        },
        0,
        t0
      )
    ).toBe(false);
  });
});

describe("updater UI and localization parity", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("keeps zh-CN and en-US modal and toast keys identical", () => {
    expect(Object.keys(MESSAGES["zh-CN"].modals).sort()).toEqual(
      Object.keys(MESSAGES["en-US"].modals).sort()
    );
    expect(Object.keys(MESSAGES["zh-CN"].toasts).sort()).toEqual(
      Object.keys(MESSAGES["en-US"].toasts).sort()
    );
  });

  it("renders circular progress ring button in AppTopBar only for desktop actionable states", () => {
    vi.stubGlobal("window", {
      __TAURI_INTERNALS__: {},
      location: { origin: "http://127.0.0.1:2520" },
      navigator: { language: "en-US" },
      localStorage: { getItem: () => null, setItem: vi.fn(), removeItem: vi.fn() },
      matchMedia: () => ({ matches: false, addEventListener: vi.fn(), removeEventListener: vi.fn() }),
    });

    const downloadingHtml = renderWithAppProviders(
      createElement(AppTopBar, {
        isDesktop: true,
        refreshLabel: "Refresh",
        refreshDisabled: false,
        refreshSpinning: false,
        t3ApplyLabel: "Sync",
        t3ApplyDisabled: false,
        updateState: {
          status: "downloading",
          current: "0.1.0",
          version: "0.2.0",
          tag: "v0.2.0",
          notes: "",
          releaseUrl: "https://github.com/Hxgh/antigravity-hub/releases/tag/v0.2.0",
          assetName: "antigravity-hub_0.2.0_macos-arm64.app.tar.gz",
          downloadedBytes: 250,
          totalBytes: 1000,
        },
        onOpenUpdate: vi.fn(),
        onOpenImport: vi.fn(),
        onRefresh: vi.fn(),
        onOpenT3Apply: vi.fn(),
        onOpenSettings: vi.fn(),
      })
    );
    expect(downloadingHtml).toContain("ah-update-btn");
    expect(downloadingHtml).toContain("ah-update-ring-fill");
    expect(downloadingHtml).toContain('aria-label="Settings"');
    expect(downloadingHtml).not.toContain('aria-label="Appearance"');
    expect(downloadingHtml).not.toContain('aria-label="EN"');
    expect(downloadingHtml).not.toContain('aria-label="外观"');
    expect(downloadingHtml).not.toContain('aria-label="中文"');

    const webHtml = renderWithAppProviders(
      createElement(AppTopBar, {
        isDesktop: false,
        refreshLabel: "Refresh",
        refreshDisabled: false,
        refreshSpinning: false,
        t3ApplyLabel: "Sync",
        t3ApplyDisabled: false,
        updateState: {
          status: "available",
          current: "0.1.0",
          version: "0.2.0",
          tag: "v0.2.0",
          notes: "",
          releaseUrl: "https://github.com/Hxgh/antigravity-hub/releases/tag/v0.2.0",
          assetName: "antigravity-hub_0.2.0_macos-arm64.app.tar.gz",
          totalBytes: 1000,
        },
        onOpenUpdate: vi.fn(),
        onOpenImport: vi.fn(),
        onRefresh: vi.fn(),
        onOpenT3Apply: vi.fn(),
        onOpenSettings: vi.fn(),
      })
    );
    expect(webHtml).not.toContain("ah-update-btn");
  });

  it("renders release notes markdown cleanly with XSS escaping and desktop Settings sections", () => {
    vi.stubGlobal("window", {
      __TAURI_INTERNALS__: {},
      location: { origin: "http://127.0.0.1:2520" },
      navigator: { language: "zh-CN" },
      localStorage: { getItem: () => null, setItem: vi.fn(), removeItem: vi.fn() },
      matchMedia: () => ({ matches: false, addEventListener: vi.fn(), removeEventListener: vi.fn() }),
    });

    const notesHtml = renderWithAppProviders(
      createElement(ReleaseNotesBody, {
        notes: "### 更新内容\n- 支持 `SHA-256` 断点续传\n- <script>alert(1)</script> 安全转义",
      })
    );
    expect(notesHtml).toContain("更新内容");
    expect(notesHtml).toContain("<code");
    expect(notesHtml).toContain("SHA-256");
    expect(notesHtml).not.toContain("<script>");
    expect(notesHtml).toContain("&lt;script&gt;");

    // Verify UpdateDialog and SettingsModal SSR safely without throwing
    expect(() =>
      renderWithAppProviders(
        createElement(UpdateDialog, {
          state: {
            status: "ready",
            current: "0.1.0",
            version: "0.2.0",
            tag: "v0.2.0",
            notes: "- Ready",
            publishedAt: "2026-12-01T10:00:00Z",
            releaseUrl: "https://github.com/Hxgh/antigravity-hub/releases/tag/v0.2.0",
            assetName: "antigravity-hub_0.2.0_macos-arm64.app.tar.gz",
            totalBytes: 10 * 1024 * 1024,
          },
          onClose: vi.fn(),
        })
      )
    ).not.toThrow();

    expect(() =>
      renderWithAppProviders(
        createElement(SettingsModal, {
          settings: {
            dataDir: "/fixture/data",
            agyBinaryPath: "/fixture/agy",
            t3Dir: "/fixture/t3",
            staggerDelayMs: 500,
            quotaConcurrency: 3,
            probeConcurrency: 3,
            autoRefreshOnEnter: true,
            autoRefreshIntervalMinutes: 15,
            closeToTray: true,
            toggleShortcut: "CommandOrControl+Option+A",
            autoResolveShortcutConflict: true,
            t3Apply: { limit: 3, strategy: "highest_remaining" },
            globalProxy: { proxyUrl: "", noProxy: "localhost,127.0.0.1,::1" },
            savedProxies: [],
            hasDefaultOauthClientSecret: false,
            webServer: {
              autoStart: true,
              allowLan: true,
              bindHost: "0.0.0.0",
              port: 2520,
              requireAuth: true,
            },
          },
          environment: {
            agyDetected: true,
            agyPath: "/fixture/agy",
            agyVersion: "1.0.0-fixture",
            t3Dir: "/fixture/t3",
            t3DirExists: true,
            t3SettingsExists: true,
            t3SandboxesDirExists: true,
            t3CachesDirExists: true,
            t3EnabledAntigravityCount: 1,
            t3TotalAntigravityCount: 1,
            t3PollingWarning: false,
            t3Instances: [],
            dataDir: "/fixture/data",
            accentPalette: ["#3B82F6"],
          },
          webServer: {
            running: true,
            autoStart: true,
            allowLan: true,
            bindHost: "0.0.0.0",
            port: 2520,
            requireAuth: true,
            localUrl: "http://127.0.0.1:2520/",
            devices: [],
          },
          updateState: {
            status: "available",
            current: "0.1.0",
            version: "0.2.0",
            tag: "v0.2.0",
            notes: "- Notes",
            releaseUrl: "https://github.com/Hxgh/antigravity-hub/releases/tag/v0.2.0",
            assetName: "antigravity-hub_0.2.0_macos-arm64.app.tar.gz",
            totalBytes: 1000,
          },
          onClose: vi.fn(),
          onSaved: vi.fn(),
          onUpdated: vi.fn(),
        })
      )
    ).not.toThrow();
  });
});
