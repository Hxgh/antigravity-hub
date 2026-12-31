import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AccountCard,
  AccountGridCard,
  type AccountItemProps,
} from "../src/client/components/AccountCard";
import {
  AccountFormModal,
  computeAccountEditDiff,
  reconcileAccountDraftAfterRefresh,
  type AccountEditBaseline,
  type AccountEditDraft,
} from "../src/client/components/AccountFormModal";
import { BatchProbeModal, ProbeTargetFields } from "../src/client/components/ProbeModal";
import { AuthorizedDevicesSection } from "../src/client/components/settings/AuthorizedDevicesSection";
import { SettingsModal } from "../src/client/components/SettingsModal";
import { ProgressToastBanner } from "../src/client/components/ui/toast";
import { TooltipProvider } from "../src/client/components/ui/tooltip";
import { I18nProvider, MESSAGES } from "../src/client/lib/i18n";
import { maskUrlCredentials, resolveCommonProbeModelCatalog } from "../src/client/lib/format";

function assertAriaControlsResolve(html: string) {
  const ids = new Set(Array.from(html.matchAll(/\bid="([^"]+)"/g), (m) => m[1]));
  for (const match of html.matchAll(/aria-expanded="true"[^>]*aria-controls="([^"]+)"/g)) {
    expect(ids.has(match[1])).toBe(true);
  }
}

function renderWithProviders(element: React.ReactElement): string {
  return renderToStaticMarkup(
    createElement(I18nProvider, {
      children: createElement(TooltipProvider, { children: element }),
    })
  );
}

const baseProps: AccountItemProps = {
  account: {
    id: "fixture-ui-1",
    email: "monochrome@example.com",
    alias: "ShouldNotReplaceEmail",
    accentColor: "#3B82F6",
    sourceFormat: "manual",
    tier: "pro",
    disabled: false,
    healthStatus: "healthy",
    proxy: { mode: "inherit", proxyUrl: "", noProxy: "" },
    effectiveProxyDisplay: "direct",
    hasRefreshToken: true,
    hasAccessToken: true,
    hasOauthClient: true,
    tokenPreview: "",
    quota: {
      checkedAt: "2026-12-06T08:00:00Z",
      groups: [
        {
          name: "Gemini Models",
          buckets: [
            {
              id: "5h",
              name: "5h",
              window: "5h",
              remainingFraction: 0.8,
              remainingPercent: 80,
              usedPercent: 20,
            },
            {
              id: "weekly",
              name: "Weekly",
              window: "weekly",
              remainingFraction: 0.65,
              remainingPercent: 65,
              usedPercent: 35,
            },
          ],
        },
        {
          name: "Claude Models",
          buckets: [
            {
              id: "5h",
              name: "5h",
              window: "5h",
              remainingFraction: 0.45,
              remainingPercent: 45,
              usedPercent: 55,
            },
          ],
        },
      ],
    },
    availableModels: [
      { id: "gemini-fixture", name: "Gemini Fixture" },
      { id: "claude-fixture", name: "Claude Fixture" },
    ],
    t3LiveStatus: {
      injected: false,
      enabled: false,
      sandboxExists: false,
      cacheExists: false,
      driftDetected: false,
    },
    appliedTargets: [],
    locked: false,
    capabilities: {
      editable: true,
      locked: false,
      canEditAlias: true,
      canEditEmail: true,
      canEditProxy: true,
      canEditTier: true,
      canSyncToT3: true,
      canRefreshQuota: true,
      canDelete: true,
    },
    createdAt: "2026-12-06T08:00:00Z",
    updatedAt: "2026-12-06T08:00:00Z",
  },
  selected: false,
  onToggleSelect: vi.fn(),
  onRefreshQuota: vi.fn(),
  onOpenProbe: vi.fn(),
  onOpenConfig: vi.fn(),
  onExportSingle: vi.fn(),
  onToggleT3Enabled: vi.fn(),
  onSetCliDefault: vi.fn(),
  onRelogin: vi.fn(),
  onDelete: vi.fn(),
};

describe("UI visual and interaction invariants", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("keeps healthy cards monochrome/exception-only and identifies accounts by email", () => {
    for (const AccountView of [AccountCard, AccountGridCard]) {
      const healthyHtml = renderWithProviders(createElement(AccountView, baseProps));
      expect(healthyHtml).toContain("monochrome@example.com");
      expect(healthyHtml).not.toContain("ShouldNotReplaceEmail");
      expect(healthyHtml).not.toMatch(/text-status-(?:danger|warning)|text-(?:rose|amber)-/);
      // Healthy account must not show decorative colored status dots or accent color styling.
      expect(healthyHtml).not.toContain("#3B82F6");

      const issueHtml = renderWithProviders(
        createElement(AccountView, {
          ...baseProps,
          account: { ...baseProps.account, healthStatus: "tos_violation" },
        })
      );
      expect(issueHtml).toContain("text-status-danger");
      const warningHtml = renderWithProviders(
        createElement(AccountView, {
          ...baseProps,
          account: { ...baseProps.account, healthStatus: "auth_expired" },
        })
      );
      expect(warningHtml).toContain("text-status-warning");
    }
  });

  it("renders all quota.groups directly row-by-row without hiding groups", () => {
    for (const AccountView of [AccountCard, AccountGridCard]) {
      const html = renderWithProviders(createElement(AccountView, baseProps));
      expect(html).toContain("Gemini");
      expect(html).toContain("Claude");
      expect(html).toContain(">80%</span>");
      expect(html).toContain(">65%</span>");
      expect(html).toContain(">45%</span>");
    }
  });

  it("keeps System Settings paths read-only with no manual OAuth form or sidebar badges", () => {
    vi.stubGlobal("window", {
      __TAURI_INTERNALS__: {},
      location: { origin: "http://127.0.0.1:2520" },
      navigator: { language: "zh-CN" },
      localStorage: { getItem: () => null, setItem: vi.fn(), removeItem: vi.fn() },
    });
    const html = renderWithProviders(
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
          t3Apply: {
            limit: 3,
            strategy: "highest_remaining",
          },
          globalProxy: { proxyUrl: "", noProxy: "localhost,127.0.0.1,::1" },
          savedProxies: [],
          hasDefaultOauthClientSecret: true,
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
        onClose: vi.fn(),
        onSaved: vi.fn(),
        onUpdated: vi.fn(),
      })
    );

    expect(MESSAGES["zh-CN"].modals.settingsTitle).toBe("设置");

    // Paths must not be rendered inside editable <input> fields.
    expect(html).not.toMatch(/<input[^>]+value="\/fixture\/(?:data|agy|t3)"/);
    expect(html).not.toMatch(/oauth.*client.*secret/i);

    // Destructive actions must keep ConfirmModal guards in SettingsModal source.
    const settingsSrc = readFileSync(
      new URL("../src/client/components/SettingsModal.tsx", import.meta.url),
      "utf8"
    );
    for (const kind of ["revoke_device", "revoke_all", "rotate_device_key", "stop_web"]) {
      expect(settingsSrc).toContain(`"${kind}"`);
    }
    expect(settingsSrc).toContain("<ConfirmModal");
    expect(settingsSrc).toContain("probeConcurrency");
  });

  it("keeps AccountFormModal free of global alias or manual Instance ID inputs and shows lock/conflict UX", () => {
    const html = renderWithProviders(
      createElement(AccountFormModal, {
        account: baseProps.account,
        globalProxyUrl: "",
        agyCliActiveEmail: "monochrome@example.com",
        existingInstances: [
          {
            instanceId: "antigravity",
            displayName: "Antigravity",
            enabled: true,
            sandboxHash: "fixture-hash",
            sandboxExists: true,
            cacheExists: false,
            externalEmail: "monochrome@example.com",
            proxySummary: "direct",
          },
        ],
        onAccountChanged: vi.fn(),
        onClose: vi.fn(),
        onSaved: vi.fn(),
      })
    );
    expect(html).not.toContain("ShouldNotReplaceEmail");
    expect(html).not.toMatch(/placeholder="[^"]*instance[-_ ]?id/i);

    const formSrc = readFileSync(
      new URL("../src/client/components/AccountFormModal.tsx", import.meta.url),
      "utf8"
    );
    const t3SectionSrc = readFileSync(
      new URL("../src/client/components/account-form/T3IntegrationSection.tsx", import.meta.url),
      "utf8"
    );
    expect(formSrc).toContain("externalT3Match");
    expect(formSrc).toContain("isCliDefaultAccount");
    expect(t3SectionSrc).toContain("apply-lock");
    expect(t3SectionSrc).toContain("t.t3Apply.lockUnlinked");
  });

  it("aligns monochrome kit/theme.css tokens, flat border layering, and settings/topbar layout", () => {
    const css = readFileSync(new URL("../src/client/index.css", import.meta.url), "utf8");
    const kitTheme = readFileSync(new URL("../src/client/kit/theme.css", import.meta.url), "utf8");
    expect(kitTheme).toContain("--kit-paper: #fcfcfc;");
    expect(kitTheme).toContain("--kit-bg: light-dark(var(--kit-paper), #000000);");
    expect(kitTheme).toContain("--kit-title-height: 52px;");
    expect(kitTheme).toContain(':root[data-header="compact"]');

    expect(css).toContain('@import "./kit/theme.css";');
    expect(css).toContain("--bg: var(--kit-bg);");
    expect(css).toContain("--topbar-height: var(--kit-bar-height);");
    expect(css).toContain("--line-strong: var(--kit-edge);");
    expect(css).toContain("var(--kit-mac-inset)");
    expect(css).toContain("var(--kit-mac-sep)");
    expect(css).not.toContain("#f7f7f5");
    expect(css).not.toContain("#0c0d0c");
    expect(css).not.toContain("#f2efe9");
    expect(css).not.toContain("#059669");
    expect(css).not.toContain("--shadow-xs");
    expect(css).not.toContain("box-shadow");

    for (const rel of [
      "../src/client/components/ui/card.tsx",
      "../src/client/components/ui/dialog.tsx",
      "../src/client/components/ui/dropdown-menu.tsx",
      "../src/client/components/ui/toast.tsx",
      "../src/client/components/ui/tooltip.tsx",
      "../src/client/components/ui/input.tsx",
      "../src/client/components/ui/switch.tsx",
      "../src/client/components/ui/checkbox.tsx",
      "../src/client/components/WebAuthGate.tsx",
      "../src/client/components/settings/ShortcutField.tsx",
    ]) {
      const src = readFileSync(new URL(rel, import.meta.url), "utf8");
      expect(src).not.toMatch(/\bshadow-(?:2xs|xs|sm|md|lg|xl)\b/);
    }

    for (const rel of [
      "../src/client/components/ui/dialog.tsx",
      "../src/client/components/ui/dropdown-menu.tsx",
      "../src/client/components/ui/toast.tsx",
      "../src/client/components/ui/tooltip.tsx",
    ]) {
      const src = readFileSync(new URL(rel, import.meta.url), "utf8");
      expect(src).toContain("border-line-strong");
    }

    const primitivesSrc = readFileSync(new URL("../src/client/components/SettingPrimitives.tsx", import.meta.url), "utf8");
    expect(primitivesSrc).toContain("min-h-14");

    const settingsSrc = readFileSync(new URL("../src/client/components/SettingsModal.tsx", import.meta.url), "utf8");
    expect(settingsSrc).toContain("t.modals.appearanceLabel");
    expect(settingsSrc).toContain("t.modals.languageLabel");
    expect(settingsSrc).toContain("t.modals.settingsNavWindow");
    expect(settingsSrc).toContain("t.modals.headerStyleLabel");
    expect(settingsSrc).toContain("w-[var(--kit-control-w)]");
    expect(settingsSrc).not.toContain("titleControl=");
    expect(settingsSrc).toContain("handleCloseToTrayChange");
    expect(settingsSrc).toContain("handleToggleShortcutChange");
    expect(settingsSrc).toContain("handleAutoResolveShortcutChange");

    const topBarSrc = readFileSync(new URL("../src/client/components/AppTopBar.tsx", import.meta.url), "utf8");
    expect(topBarSrc).not.toContain("DropdownMenu");
    expect(topBarSrc).not.toContain("Languages");
    expect(topBarSrc).not.toContain("themeMenuLabel");
    expect(topBarSrc).not.toContain("langLabel");
  });

  it("keeps notice, badge, toast, filter tabs, and dialogs on restrained semantic status tokens", () => {
    const noticeSrc = readFileSync(new URL("../src/client/components/ui/notice.tsx", import.meta.url), "utf8");
    expect(noticeSrc).toContain("border-status-warning/");
    expect(noticeSrc).toContain("border-status-danger/");
    expect(noticeSrc).toContain("text-foreground");
    expect(noticeSrc).not.toContain("border-l-");
    expect(noticeSrc).not.toMatch(/text-(?:amber|rose)-/);

    const badgeSrc = readFileSync(new URL("../src/client/components/ui/badge.tsx", import.meta.url), "utf8");
    expect(badgeSrc).toContain("text-status-success");
    expect(badgeSrc).toContain("text-status-warning");
    expect(badgeSrc).toContain("text-status-danger");
    expect(badgeSrc).not.toMatch(/(?:emerald|amber|rose)-/);

    const toastSrc = readFileSync(new URL("../src/client/components/ui/toast.tsx", import.meta.url), "utf8");
    expect(toastSrc).toContain("border-status-danger/");
    expect(toastSrc).not.toMatch(/text-rose-/);

    const t3ApplySrc = readFileSync(new URL("../src/client/components/T3ApplyDialog.tsx", import.meta.url), "utf8");
    expect(t3ApplySrc).not.toMatch(/(?:emerald|amber|rose)-/);

    const appSrc = readFileSync(new URL("../src/client/App.tsx", import.meta.url), "utf8");
    expect(appSrc).not.toMatch(/issueAccent\s*&&\s*"text-rose-/);
    expect(appSrc).not.toMatch(/issueAccent\s*\?\s*"text-rose-/);
  });

  it("avoids duplicate notices and duplicate action buttons in modal and shortcut flows", () => {
    const formSrc = readFileSync(new URL("../src/client/components/AccountFormModal.tsx", import.meta.url), "utf8");
    expect(formSrc).toContain("account.healthMessage ? (");
    expect(formSrc).toContain("t.modals.officialLoginGenerateLink");
    expect(formSrc).toContain("isEdit && !hasEditChanges");
    expect(formSrc).toContain("reloginImmediateSavedNotice");

    const appSrcForModal = readFileSync(new URL("../src/client/App.tsx", import.meta.url), "utf8");
    expect(appSrcForModal).toContain("reloginNoticeRevision");

    const loginFlowSrc = readFileSync(new URL("../src/client/components/OfficialLoginFlow.tsx", import.meta.url), "utf8");
    expect(loginFlowSrc).not.toContain("t.modals.officialLoginGenerateLink");

    const reloginSrc = readFileSync(new URL("../src/client/components/ReloginModal.tsx", import.meta.url), "utf8");
    expect(reloginSrc).toContain("t.modals.officialLoginGenerateLink");

    const shortcutSrc = readFileSync(new URL("../src/client/components/settings/ShortcutField.tsx", import.meta.url), "utf8");
    expect(shortcutSrc).toContain("!checkResult.suggestedShortcut");
  });

  it("tracks AccountFormModal edit dirty state separately from immediate re-login updates", () => {
    const expiredAcc = {
      ...baseProps.account,
      tier: "unknown" as const,
      notes: "original note",
      healthStatus: "auth_expired" as const,
      t3LiveStatus: {
        ...baseProps.account.t3LiveStatus,
        injected: true,
        enabled: true,
        displayName: "monochrome",
        accentColor: "#3B82F6",
        hiddenModels: [],
      },
    };
    const baseline: AccountEditBaseline = {
      fallbackAccent: "#10B981",
      initialDisplayName: "monochrome",
    };
    const initialDraft: AccountEditDraft = {
      email: expiredAcc.email,
      accountTier: expiredAcc.tier,
      notes: expiredAcc.notes,
      locked: expiredAcc.locked,
      t3ApplyLocked: Boolean(expiredAcc.t3ApplyLocked),
      proxyOverride: expiredAcc.proxy,
      t3Enabled: true,
      t3DisplayName: "monochrome",
      t3AccentColor: "#3B82F6",
      t3HiddenModels: [],
    };

    expect(computeAccountEditDiff(expiredAcc, initialDraft, baseline).hasChanges).toBe(false);
    expect(
      computeAccountEditDiff(expiredAcc, { ...initialDraft, notes: "updated note" }, baseline)
        .hasChanges
    ).toBe(true);
    expect(
      computeAccountEditDiff(expiredAcc, { ...initialDraft, t3Enabled: false }, baseline)
        .shouldSyncT3
    ).toBe(true);

    const refreshedAfterRelogin = {
      ...expiredAcc,
      tier: "pro" as const,
      healthStatus: "healthy" as const,
    };

    // Unmodified draft follows refreshed metadata and stays clean (no Save prompt needed after re-login).
    const cleanReconciled = reconcileAccountDraftAfterRefresh(
      expiredAcc,
      refreshedAfterRelogin,
      initialDraft,
      baseline
    );
    expect(cleanReconciled.draft.accountTier).toBe("pro");
    expect(
      computeAccountEditDiff(refreshedAfterRelogin, cleanReconciled.draft, {
        ...baseline,
        initialDisplayName: cleanReconciled.nextInitialDisplayName,
      }).hasChanges
    ).toBe(false);

    // User's unsaved note edits stay intact across re-login while untouched refreshed fields update cleanly.
    const dirtyDraft: AccountEditDraft = {
      ...initialDraft,
      notes: "unsaved local note",
    };
    const dirtyReconciled = reconcileAccountDraftAfterRefresh(
      expiredAcc,
      refreshedAfterRelogin,
      dirtyDraft,
      baseline
    );
    expect(dirtyReconciled.draft.notes).toBe("unsaved local note");
    expect(dirtyReconciled.draft.accountTier).toBe("pro");
    expect(
      computeAccountEditDiff(refreshedAfterRelogin, dirtyReconciled.draft, {
        ...baseline,
        initialDisplayName: dirtyReconciled.nextInitialDisplayName,
      }).hasChanges
    ).toBe(true);
  });

  it("keeps T3 target filters aligned with the compact account filter tabs and defines segmented tokens globally", () => {
    const css = readFileSync(new URL("../src/client/index.css", import.meta.url), "utf8");
    const rootStyles = css.match(/:root \{([\s\S]*?)\}/)?.[1] ?? "";
    expect(rootStyles).toContain("--tb-h: var(--ctl-sm);");
    expect(rootStyles).toContain("--tb-r: var(--ctl-r);");

    const filterSegStyles = css.match(/\.ah-filter-seg \{([\s\S]*?)\}/)?.[1] ?? "";
    expect(filterSegStyles).toContain("height: var(--tb-h);");
    expect(filterSegStyles).toContain("border-radius: var(--tb-r);");

    const filterTabStyles = css.match(/\.ah-filter-tab \{([\s\S]*?)\}/)?.[1] ?? "";
    expect(filterTabStyles).toContain("--tab-h: calc(var(--tb-h) - 6px);");
    expect(filterTabStyles).toContain("height: var(--tab-h);");

    const targetFilterStyles = css.match(/\.ah-target-filter-tab \{([\s\S]*?)\}/)?.[1] ?? "";
    expect(targetFilterStyles).toContain("height: calc(var(--tb-h) - 6px);");
    expect(targetFilterStyles).toContain("border-radius: 5px;");
  });

  it("masks credentials in bare, prefixed, and malformed proxy URLs", () => {
    for (const raw of [
      "http://leakuser:leakpass@127.0.0.1:7890",
      "独立代理: socks5://leakuser:leakpass@127.0.0.1:1080",
      "malformed://leakuser:leakpass@host",
    ]) {
      const masked = maskUrlCredentials(raw);
      expect(masked).not.toContain("leakuser");
      expect(masked).not.toContain("leakpass");
      expect(masked).toContain("***:***@");
    }
  });

  it("never leaks error reason text onto healthy cards in zh-CN or en-US and keeps aria-controls valid", () => {
    const healthyWithStaleMsg: AccountItemProps = {
      ...baseProps,
      account: {
        ...baseProps.account,
        healthStatus: "healthy",
        healthMessage: "stale diagnostic text that must not turn healthy card into error",
      },
    };
    for (const lang of ["zh-CN", "en-US"] as const) {
      vi.stubGlobal("window", {
        location: { origin: "http://127.0.0.1:2520" },
        navigator: { language: lang },
        localStorage: { getItem: () => lang, setItem: vi.fn(), removeItem: vi.fn() },
      });
      for (const AccountView of [AccountCard, AccountGridCard]) {
        const html = renderWithProviders(createElement(AccountView, healthyWithStaleMsg));
        expect(html).not.toMatch(/text-(?:rose|amber)-/);
        expect(html).not.toContain("stale diagnostic text");
        assertAriaControlsResolve(html);
      }
    }
  });

  it("keeps pool cards clean while supporting low-friction disable/restore and disabling invalid CLI actions", () => {
    const authExpiredProps: AccountItemProps = {
      ...baseProps,
      onToggleDisabled: vi.fn(),
      account: {
        ...baseProps.account,
        healthStatus: "auth_expired",
        healthMessage: "401 UNAUTHENTICATED",
      },
    };
    for (const AccountView of [AccountCard, AccountGridCard]) {
      const html = renderWithProviders(createElement(AccountView, authExpiredProps));
      expect(html).toContain("重新登录 · monochrome@example.com");
      expect(html).not.toContain("已停用 · monochrome@example.com");
      assertAriaControlsResolve(html);
    }

    const disabledIssueProps: AccountItemProps = {
      ...authExpiredProps,
      account: {
        ...authExpiredProps.account,
        disabled: true,
      },
    };
    for (const AccountView of [AccountCard, AccountGridCard]) {
      const html = renderWithProviders(createElement(AccountView, disabledIssueProps));
      expect(html).not.toContain(">已停用<");
      expect(html).not.toContain("恢复使用 · monochrome@example.com");
      expect(html).toContain("重新登录 · monochrome@example.com");
      assertAriaControlsResolve(html);
    }

    const disabledGridHtml = renderWithProviders(createElement(AccountGridCard, disabledIssueProps));
    expect(disabledGridHtml).toContain("opacity-85");

    const cardSrc = readFileSync(new URL("../src/client/components/AccountCard.tsx", import.meta.url), "utf8");
    expect(cardSrc).toContain("cliDefaultDisabled");
    expect(cardSrc).toContain("TooltipContent");
    expect(cardSrc).toContain("disabled={cliDefaultDisabled}");
    expect(cardSrc).toContain("<Pause ");
    expect(cardSrc).not.toContain("PauseCircle");
    expect(cardSrc).not.toContain("min-h-[72px]");

    const appSrc = readFileSync(new URL("../src/client/App.tsx", import.meta.url), "utf8");
    expect(appSrc).toContain('type FilterStatus = "all" | "available" | "issues" | "disabled"');
    expect(appSrc).toContain("handleToggleDisabled");
    expect(appSrc).toContain("handleBatchDisabled");
    expect(appSrc).toContain("activeAccountIds");
    expect(appSrc).toContain("<ReloginModal");
    expect(appSrc).not.toContain("beforeinstallprompt");
    expect(appSrc).not.toContain("t.installPwa");
    expect(appSrc).not.toContain("canonicalLoopbackUrl");

    const loginFlowSrc = readFileSync(
      new URL("../src/client/components/OfficialLoginFlow.tsx", import.meta.url),
      "utf8"
    );
    expect(loginFlowSrc).toContain("startOfficialLogin");
    expect(loginFlowSrc).toContain("completeOfficialLogin");
    expect(loginFlowSrc).toContain("cancelOfficialLogin");
    expect(loginFlowSrc).toContain("openAuthBrowserUrl");
    expect(loginFlowSrc).toContain("<AccountIssueAlert");

    const reloginModalSrc = readFileSync(
      new URL("../src/client/components/ReloginModal.tsx", import.meta.url),
      "utf8"
    );
    expect(reloginModalSrc).toContain("<CopyableAccountEmail");

    const formSrc = readFileSync(
      new URL("../src/client/components/AccountFormModal.tsx", import.meta.url),
      "utf8"
    );
    expect(formSrc).toContain("<OfficialLoginFlow");
    expect(formSrc).toContain("<AccountIssueAlert");
    expect(formSrc).toContain("isAuthExpiredIssue");
    expect(formSrc).toContain("isValidationIssue");
    expect(formSrc).toContain("validationIssueNotice");
    expect(formSrc).toContain("!isAuthExpiredIssue");
    expect(formSrc).toContain("tabOfficialLogin");
    expect(formSrc).toContain("tabManualImport");
    expect(formSrc).toContain("resolveRtAccount");
    expect(formSrc).toContain("findExternalT3Conflict");
    expect(formSrc).not.toContain('onValueChange={(v) => setTier(v as AccountTier)}');
  });

  it("removes hardcoded built-in plan priority UI from settings and account forms", () => {
    const settingsSrc = readFileSync(
      new URL("../src/client/components/SettingsModal.tsx", import.meta.url),
      "utf8"
    );
    const integrationsSrc = readFileSync(
      new URL("../src/client/components/settings/IntegrationsSection.tsx", import.meta.url),
      "utf8"
    );
    const combinedSettingsSrc = `${settingsSrc}\n${integrationsSrc}`;
    expect(combinedSettingsSrc).not.toContain("planOrder");
    expect(combinedSettingsSrc).not.toContain("movePlan");
    expect(combinedSettingsSrc).not.toContain("Ultra 20");
    expect(combinedSettingsSrc).not.toContain("Jio");
    expect(integrationsSrc).toContain("t.t3Apply.strategyHint");

    const typesSrc = readFileSync(
      new URL("../src/shared/types.ts", import.meta.url),
      "utf8"
    );
    expect(typesSrc).not.toContain("planOrder");
  });

  it("renders T3ApplyDialog cleanly with non-destructive brand apply and inline quick-switch controls", async () => {
    const dialogSrc = readFileSync(
      new URL("../src/client/components/T3ApplyDialog.tsx", import.meta.url),
      "utf8"
    );
    expect(dialogSrc).toContain("previewT3Apply");
    expect(dialogSrc).toContain("applyT3Selection");
    expect(dialogSrc).toContain("updateAccount");
    expect(dialogSrc).not.toContain("onRefreshAllQuotas");
    expect(dialogSrc).toContain("presetCount");
    expect(dialogSrc).toContain("standbyHeading");
    expect(dialogSrc).toContain("appliedNextStepsTitle");
    expect(dialogSrc).toContain("appliedFlowStep1");
    expect(dialogSrc).toContain("appliedFlowStep2");
    expect(dialogSrc).toContain("appliedFlowStep3");
    expect(dialogSrc).toContain("unavailableReason");
    expect(dialogSrc).toContain("minQuotaPercent");
    expect(dialogSrc).toContain("staleResetNotice");
    expect(dialogSrc).toContain("lowFallbackNotice");
    expect(dialogSrc).not.toContain("autoFocus");
    expect(dialogSrc).not.toContain("openFullPolicy");
    expect(dialogSrc).not.toContain("editPolicy");
    expect(dialogSrc).toContain('variant="brand"');
    expect(dialogSrc).not.toContain('variant="danger"');

    // Keep DialogHeader free of extra action buttons next to the top-right close button,
    // and ensure DialogContent defaults focus to the container rather than first <Select>/<Input>.
    const headerMatch = dialogSrc.match(/<DialogHeader>([\s\S]*?)<\/DialogHeader>/);
    expect(headerMatch).not.toBeNull();
    expect(headerMatch![1]).not.toContain("RefreshCw");
    expect(headerMatch![1]).not.toContain("<Button");

    const dialogBaseSrc = readFileSync(
      new URL("../src/client/components/ui/dialog.tsx", import.meta.url),
      "utf8"
    );
    expect(dialogBaseSrc).toContain("if (!event.defaultPrevented)");
    expect(dialogBaseSrc).toContain("event.preventDefault()");

    const [{ createElement }, { renderToStaticMarkup }, { I18nProvider }, { T3ApplyDialog }] =
      await Promise.all([
        import("react"),
        import("react-dom/server"),
        import("../src/client/lib/i18n"),
        import("../src/client/components/T3ApplyDialog"),
      ]);
    expect(typeof T3ApplyDialog).toBe("function");
    expect(() =>
      renderToStaticMarkup(
        createElement(
          I18nProvider,
          null,
          createElement(T3ApplyDialog, {
            t3ApplySettings: { limit: 3, strategy: "highest_remaining" },
            onClose: () => {},
            onApplied: () => {},
          })
        )
      )
    ).not.toThrow();

    const collectLeafKeys = (obj: Record<string, unknown>, prefix = ""): string[] =>
      Object.entries(obj)
        .flatMap(([k, v]) => {
          const path = prefix ? `${prefix}.${k}` : k;
          return v && typeof v === "object" && !Array.isArray(v)
            ? collectLeafKeys(v as Record<string, unknown>, path)
            : [path];
        })
        .sort();
    const zhKeys = collectLeafKeys(MESSAGES["zh-CN"]);
    const enKeys = collectLeafKeys(MESSAGES["en-US"]);
    expect(zhKeys).toEqual(enKeys);
    for (const key of [
      "t3Apply.strategyHint",
      "t3Apply.blockedWhileRefreshing",
      "t3Apply.standbyHeading",
      "t3Apply.lockedUnlinkedSection",
      "t3Apply.presetCount",
      "t3Apply.minQuotaOption",
      "t3Apply.staleResetNotice",
      "t3Apply.lowFallbackNotice",
      "t3Apply.badgeExhausted",
      "t3Apply.badgeResetDue",
      "refreshFiltered",
      "modals.officialLoginMultilineError",
      "modals.jsonPreviewSummary",
      "modals.proxyOverrideRowLabel",
      "proxyStatusHint",
      "issueDetails.copyVerificationLink",
      "issueDetails.copyAccount",
      "keepAliveBanner",
      "keepAliveAction",
      "keepAliveLastActive",
      "toasts.keepAliveDone",
    ]) {
      expect(zhKeys).toContain(key);
    }
  });

  it("centralizes proxy configuration and hides per-account proxy selectors during add/login flows", () => {
    const loginFlowSrc = readFileSync(
      new URL("../src/client/components/OfficialLoginFlow.tsx", import.meta.url),
      "utf8"
    );
    expect(loginFlowSrc).not.toContain("<Select");
    expect(loginFlowSrc).not.toContain("t.modals.proxySettings");
    expect(loginFlowSrc).toContain("reloginCustomProxyNotice");

    const formSrc = readFileSync(
      new URL("../src/client/components/AccountFormModal.tsx", import.meta.url),
      "utf8"
    );
    expect(formSrc).toContain("showProxyOverride");
    expect(formSrc).toContain("isEdit && (showProxyOverride || proxyOverride.mode !== \"inherit\")");
    expect(formSrc).not.toContain("t.globalProxyAutoHint");
    expect(formSrc).toContain("setAccountTier(e.target.value as AccountTier)");
    expect(formSrc).toContain("t.modals.accountTierAuto");
  });

  it("hides repeated unknown tier labels in favor of model counts and supports manual tiers", () => {
    for (const AccountView of [AccountCard, AccountGridCard]) {
      const unknownHtml = renderWithProviders(
        createElement(AccountView, {
          ...baseProps,
          account: {
            ...baseProps.account,
            tier: "unknown",
          },
        })
      );
      expect(unknownHtml).not.toContain("未识别");
      expect(unknownHtml).not.toContain("Unrecognized");
      expect(unknownHtml).toMatch(/2\s*(?:模型|models)/);

      const effortVariantsHtml = renderWithProviders(
        createElement(AccountView, {
          ...baseProps,
          account: {
            ...baseProps.account,
            tier: "unknown",
            availableModels: [
              { id: "gemini-4-hydrogen-low", name: "Gemini 4 Hydrogen (Low)" },
              { id: "gemini-4-hydrogen-medium", name: "Gemini 4 Hydrogen (Medium)" },
              { id: "gemini-4-hydrogen-high", name: "Gemini 4 Hydrogen (High)" },
              { id: "gemini-4-hydrogen-xhigh", name: "Gemini 4 Hydrogen (XHigh)" },
            ],
          },
        })
      );
      expect(effortVariantsHtml).toMatch(/1\s*(?:模型|models)/);
      expect(effortVariantsHtml).not.toMatch(/4\s*(?:模型|models)/);

      const ultra5Html = renderWithProviders(
        createElement(AccountView, {
          ...baseProps,
          account: {
            ...baseProps.account,
            tier: "ultra5",
          },
        })
      );
      expect(ultra5Html).toContain("Ultra 5");
    }
  });

  it("keeps mobile status bar non-scrollable and syncs via shared SSE quota jobs", () => {
    const statusBarSrc = readFileSync(
      new URL("../src/client/components/StatusBar.tsx", import.meta.url),
      "utf8"
    );
    expect(statusBarSrc).not.toContain("overflow-x-auto");
    expect(statusBarSrc).toContain("DropdownMenuTrigger");

    const appSrc = readFileSync(
      new URL("../src/client/App.tsx", import.meta.url),
      "utf8"
    );
    expect(appSrc).toContain("startQuotaRefresh");
    expect(appSrc).toContain("startProbeBatch");
    expect(appSrc).toContain("subscribeHubEvents");
    expect(appSrc).toContain("probe_started");
    expect(appSrc).toContain("probe_progress");
    expect(appSrc).toContain("probe_completed");
    expect(appSrc).toContain("t.batchProbe");
    expect(appSrc).toContain("BatchProbeModal");
    expect(appSrc).toContain("commonProbeModel");
    expect(appSrc).not.toContain("refreshBatchQuota");
    expect(appSrc).not.toContain("id: `target-${item.id}`");
    expect(appSrc).toContain("refreshFiltered");
    expect(appSrc).toContain("refreshSingleQuota");
    expect(appSrc).toContain("quotaRefreshLocked: false");
    expect(appSrc).toContain("t3ApplyDisabled={false}");

    const probeModalSrc = readFileSync(
      new URL("../src/client/components/ProbeModal.tsx", import.meta.url),
      "utf8"
    );
    expect(probeModalSrc).toContain("commonProbeModel");
    expect(probeModalSrc).toContain("hydrogen");
    expect(probeModalSrc).toContain("resolveCommonProbeModelCatalog");
    expect(probeModalSrc).toContain("BatchProbeModal");
    const singleProbeModalSrc = probeModalSrc.slice(
      probeModalSrc.indexOf("export function ProbeModal"),
      probeModalSrc.indexOf("export function BatchProbeModal")
    );
    expect(singleProbeModalSrc).toContain("onOpenChange={(open) => !open && onClose()}");
    expect(singleProbeModalSrc).not.toMatch(/<DialogContent[^>]*\bbusy=/);

    const resolution = resolveCommonProbeModelCatalog(
      [
        {
          availableModels: [
            { id: "gemini-4-hydrogen-low", name: "Gemini 4 Hydrogen (Low)" },
            { id: "gemini-4-hydrogen-medium", name: "Gemini 4 Hydrogen (Medium)" },
            { id: "gemini-4-hydrogen-high", name: "Gemini 4 Hydrogen (High)" },
          ],
        },
        {
          availableModels: [
            { id: "gemini-4-hydrogen-low", name: "Gemini 4 Hydrogen (Low)" },
            { id: "gemini-4-hydrogen-medium", name: "Gemini 4 Hydrogen (Medium)" },
            { id: "gemini-4-hydrogen-high", name: "Gemini 4 Hydrogen (High)" },
            { id: "claude-opus-5-5-low", name: "Claude Opus 5.5 (Low)" },
          ],
        },
      ],
      "gemini-4-hydrogen-low"
    );
    const defaultOpt = resolution.models.find((m) => m.baseId === resolution.defaultBaseId)!;
    const fieldsHtml = renderWithProviders(
      createElement(ProbeTargetFields, {
        idPrefix: "batch-probe",
        models: resolution.models,
        selectedBaseId: resolution.defaultBaseId,
        selectedEffort: resolution.defaultEffort,
        effortOptions: defaultOpt.variants,
        customModel: "",
        prompt: "Reply exactly: OK",
        effectiveModel: defaultOpt.variants[0]!.id,
        busy: false,
        onModelChange: vi.fn(),
        onEffortChange: vi.fn(),
        onCustomModelChange: vi.fn(),
        onPromptChange: vi.fn(),
      })
    );
    expect(fieldsHtml).toContain("batch-probe-model-select");
    expect(fieldsHtml).toContain("batch-probe-effort-select");
    expect(fieldsHtml).toContain("gemini-4-hydrogen-low");
    expect(fieldsHtml).not.toContain("claude-opus-5-5");

    expect(() =>
      renderWithProviders(
        createElement(BatchProbeModal, {
          accounts: [baseProps.account],
          disabledSkippedCount: 1,
          commonProbeModel: "gemini-4-hydrogen-low",
          onClose: vi.fn(),
          onConfirm: vi.fn().mockResolvedValue(undefined),
        })
      )
    ).not.toThrow();

    const progressHtml = renderWithProviders(
      createElement(ProgressToastBanner, {
        item: {
          id: "quota",
          label: "1/6 · 查额中",
          detail: "very-long-account-address@example.com",
          trailing: "1.0s",
        },
      })
    );
    expect(progressHtml).toContain("whitespace-nowrap");
    expect(progressHtml).toContain("truncate");
    expect(progressHtml).toContain("1.0s");

    const cssSrc = readFileSync(
      new URL("../src/client/index.css", import.meta.url),
      "utf8"
    );
    expect(cssSrc).toContain(".ah-compact-filters .ah-icon-btn");

    const t3ApplySrc = readFileSync(
      new URL("../src/client/components/T3ApplyDialog.tsx", import.meta.url),
      "utf8"
    );
    expect(t3ApplySrc).toContain("w-auto min-w-[6.75rem] max-w-full");
    expect(t3ApplySrc).not.toContain("h-7 w-28");
    expect(t3ApplySrc).toContain("blockedWhileRefreshing");
    expect(t3ApplySrc).toContain("quotaRevision");

    const primitivesSrc = readFileSync(
      new URL("../src/client/components/SettingPrimitives.tsx", import.meta.url),
      "utf8"
    );
    expect(primitivesSrc).toContain("inline-flex min-w-0 flex-wrap items-center gap-2");

    vi.stubGlobal("window", {
      __TAURI_INTERNALS__: {},
      location: { origin: "http://127.0.0.1:2520" },
      navigator: { language: "zh-CN" },
      localStorage: { getItem: () => "zh-CN", setItem: vi.fn(), removeItem: vi.fn() },
    });
    const devicesHtml = renderWithProviders(
      createElement(AuthorizedDevicesSection, {
        sectionRef: vi.fn(),
        isDesktop: true,
        ws: {
          running: true,
          autoStart: true,
          allowLan: true,
          bindHost: "0.0.0.0",
          port: 2520,
          requireAuth: true,
          localUrl: "http://127.0.0.1:2520/",
          devices: [
            {
              deviceId: "dev-fixture-1",
              deviceName: "Workstation",
              keyPreview: "ahd_...c456",
              hasKey: true,
              activeSessions: 2,
              remoteIp: "192.0.2.10",
              userAgent: "Mozilla/5.0",
              createdAt: "2026-12-07T08:00:00Z",
              lastSeenAt: "2026-12-07T14:51:00Z",
              isCurrent: false,
            },
            {
              deviceId: "dev-fixture-2",
              deviceName: "Mobile Fixture",
              keyPreview: "ahd_...29e5",
              hasKey: true,
              activeSessions: 0,
              remoteIp: "",
              userAgent: "iPhone",
              createdAt: "2026-12-08T00:00:00Z",
              lastSeenAt: null,
              isCurrent: false,
            },
          ],
        },
        busyAction: null,
        addingDevice: false,
        onToggleAddingDevice: vi.fn(),
        onCancelAddingDevice: vi.fn(),
        newDeviceName: "",
        onNewDeviceNameChange: vi.fn(),
        newDeviceInputRef: { current: null },
        onCreateDevice: vi.fn(),
        revealedKey: null,
        onDismissRevealedKey: vi.fn(),
        webAddresses: [],
        copiedField: null,
        onMarkCopied: vi.fn(),
        onPairWebAddress: vi.fn(),
        onRequestRevokeAll: vi.fn(),
        onRequestRotateDeviceKey: vi.fn(),
        onRequestRevokeDevice: vi.fn(),
        onSignOutWeb: vi.fn(),
      })
    );
    expect(devicesHtml).toContain("@container");
    expect(devicesHtml).toContain("@[350px]:col-span-2");
    expect(devicesHtml).toContain("ahd_...c456");
    expect(devicesHtml).toContain("192.0.2.10");
    // IP and timestamp must be separate elements rather than "IP / time" so narrow wraps never orphan a leading slash.
    expect(devicesHtml).not.toContain("192.0.2.10 /");
    expect(devicesHtml).toContain("2 个活跃会话");
    expect(devicesHtml).toContain("尚未连接");

    expect(appSrc).toContain("sortAccounts");
    expect(appSrc).toContain("ah-sort-btn");
    expect(appSrc).toContain("ah-table-sort-btn");
    expect(appSrc).toContain("aria-sort");

    // Table row preserves 5-column parity with Grid Card: same fields, quota/issue rendering, and empty copy.
    const tableRichHtml = renderWithProviders(
      createElement(AccountCard, {
        ...baseProps,
        account: {
          ...baseProps.account,
          locked: true,
          notes: "Primary fixture pool account",
          proxy: { mode: "custom", proxyUrl: "http://127.0.0.1:7890", noProxy: "" },
        },
      })
    );
    expect(tableRichHtml.match(/<td\b/g)?.length).toBe(5);
    expect(tableRichHtml).not.toContain("Primary fixture pool account");
    expect(tableRichHtml).not.toContain("ShouldNotReplaceEmail");
    expect(tableRichHtml).not.toMatch(/text-(?:rose|amber)-/);

    const tableUnfetchedHtml = renderWithProviders(
      createElement(AccountCard, {
        ...baseProps,
        account: {
          ...baseProps.account,
          quota: undefined,
        },
      })
    );
    expect(tableUnfetchedHtml).toContain("尚未查询用量");

    const tableIssueHtml = renderWithProviders(
      createElement(AccountCard, {
        ...baseProps,
        account: {
          ...baseProps.account,
          healthStatus: "auth_expired",
          healthMessage: "401 UNAUTHENTICATED: token expired in fixture",
        },
      })
    );
    expect(tableIssueHtml).toContain("重新登录 · monochrome@example.com");
    expect(tableIssueHtml).toContain("401 UNAUTHENTICATED: token expired in fixture");

    const settingsModalSrc = readFileSync(
      new URL("../src/client/components/SettingsModal.tsx", import.meta.url),
      "utf8"
    );
    const shortcutFieldSrc = readFileSync(
      new URL("../src/client/components/settings/ShortcutField.tsx", import.meta.url),
      "utf8"
    );
    expect(settingsModalSrc).toContain("<ShortcutField");
    expect(settingsModalSrc).toContain("shortcutAutoResolveLabel");
    expect(shortcutFieldSrc).toContain("checkToggleShortcut");
    expect(shortcutFieldSrc).toContain("resolveToggleShortcut");
    expect(shortcutFieldSrc).toContain("setToggleShortcutPaused");
  });
});
