import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { ProbeJobSnapshot, PublicAccount } from "../src/shared/types";
import {
  AccountCard,
  AccountGridCard,
  type AccountItemProps,
} from "../src/client/components/AccountCard";
import { TooltipProvider } from "../src/client/components/ui/tooltip";
import { ProgressToastBanner } from "../src/client/components/ui/toast";
import {
  clearTerminalQuotaStatus,
  isQuotaStatusActive,
  mergeConcurrentQuotaStatuses,
  mergeProbeStatuses,
  mergeQuotaStatuses,
  summarizeProbeProgress,
  summarizeQuotaProgress,
} from "../src/client/lib/batch-progress";
import { I18nProvider, MESSAGES } from "../src/client/lib/i18n";

const props: AccountItemProps = {
  account: {
    id: "fixture",
    email: "user@example.com",
    accentColor: "#888888",
    sourceFormat: "manual",
    tier: "free",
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
      groups: [{
        name: "Gemini",
        buckets: [{
          id: "weekly",
          name: "Weekly",
          window: "weekly",
          remainingFraction: 0.73,
          remainingPercent: 73,
          usedPercent: 27,
        }],
      }],
    },
    availableModels: [],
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

describe("account quota progress in both views", () => {
  it("renders an icon-only T3 configuration button with an accessible name", () => {
    const html = renderToStaticMarkup(
      createElement(I18nProvider, {
        children: createElement(TooltipProvider, {
          children: createElement(AccountCard, props),
        }),
      })
    );
    expect(html).toMatch(/aria-label="配入 T3 · user@example\.com"[^>]*><svg/);
    expect(html).not.toContain(">配入 T3<");
    expect(html).not.toContain("已停用 · user@example.com");
  });

  it.each([
    ["queued", "排队中", true],
    ["usage", "查额中", true],
    ["models", "同步模型中", true],
    ["done", "已更新", false],
    ["error", "查询失败", false],
  ] as const)("renders %s alongside the saved quota", (quotaStatus, label, quotaRefreshLocked) => {
    for (const AccountView of [AccountCard, AccountGridCard]) {
      const html = renderToStaticMarkup(
        createElement(I18nProvider, {
          children: createElement(TooltipProvider, {
            children: createElement(AccountView, { ...props, quotaStatus, quotaRefreshLocked }),
          }),
        })
      );
      expect(html).toContain(`>${label}</span>`);
      expect(html).toContain(">73%</span>");
    }
  });

  it("omits redundant pool switch and preserves T3 switch pending state in table view", () => {
    for (const AccountView of [AccountCard, AccountGridCard]) {
      const unlinkedHtml = renderToStaticMarkup(
        createElement(I18nProvider, {
          children: createElement(TooltipProvider, {
            children: createElement(AccountView, props),
          }),
        })
      );
      expect(unlinkedHtml).not.toMatch(/role="switch"/);
    }

    const injectedHtml = renderToStaticMarkup(
      createElement(I18nProvider, {
        children: createElement(TooltipProvider, {
          children: createElement(AccountCard, {
            ...props,
            busyAction: "t3",
            account: {
              ...props.account,
              t3LiveStatus: {
                injected: true,
                instanceId: "inst_1",
                displayName: "Inst 1",
                enabled: true,
                sandboxExists: true,
                cacheExists: true,
                driftDetected: false,
              },
            },
          }),
        }),
      })
    );
    const t3Switch = injectedHtml.match(/<button[^>]+role="switch"[^>]*>/)?.[0];
    expect(t3Switch).toContain('aria-checked="true"');
    expect(t3Switch).toContain('aria-busy="true"');
    expect(t3Switch).toContain('aria-disabled="true"');
    expect(t3Switch).not.toMatch(/\sdisabled[=\s>]/);
  });

  it.each([
    ["probing", "测活中"],
    ["queued", "测活排队"],
  ] as const)(
    "shows %s feedback inline while keeping the More menu trigger enabled",
    (probeStatus, label) => {
      for (const AccountView of [AccountCard, AccountGridCard]) {
        const html = renderToStaticMarkup(
          createElement(I18nProvider, {
            children: createElement(TooltipProvider, {
              children: createElement(AccountView, { ...props, probeStatus }),
            }),
          })
        );
        expect(html).toContain(`>${label}<`);
        const moreButton = html.match(/<button[^>]+aria-label="[^"]*更多操作[^"]*"[^>]*>/)?.[0];
        expect(moreButton).toBeTruthy();
        expect(moreButton).not.toMatch(/\sdisabled[=\s>]/);
      }
    }
  );
});

function makeSummaryAccount(id: string, email: string): PublicAccount {
  return {
    id,
    email,
    accentColor: "#3b82f6",
    sourceFormat: "manual",
    tier: "pro",
    disabled: false,
    healthStatus: "healthy",
    proxy: { mode: "inherit", proxyUrl: "", noProxy: "" },
    effectiveProxyDisplay: "direct",
    hasRefreshToken: true,
    hasAccessToken: true,
    hasOauthClient: true,
    tokenPreview: "tok_***",
    availableModels: [],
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
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
  };
}

describe("batch progress synchronization helpers", () => {
  const accounts = [
    makeSummaryAccount("a1", "first@example.com"),
    makeSummaryAccount("a2", "second@example.com"),
    makeSummaryAccount("a3", "third@example.com"),
    makeSummaryAccount("a4", "fourth@example.com"),
    makeSummaryAccount("a5", "fifth@example.com"),
    makeSummaryAccount("a6", "sixth@example.com"),
  ];

  it("derives completed count and concurrent active accounts from quotaStatuses", () => {
    const summary = summarizeQuotaProgress({
      accounts,
      statuses: {
        a1: "done",
        a2: "error",
        a3: "incomplete",
        a4: "usage",
        a5: "models",
        a6: "usage",
      },
      total: 14,
      fallbackCurrent: 4,
      fallbackAccount: accounts[3],
      fallbackPhase: "usage",
      messages: MESSAGES["zh-CN"],
    });
    expect(summary.label).toBe("3/14 · 3 个查额中");
    expect(summary.detail).toBe("fourth@example.com");
    expect(summary.detailSuffix).toBe("等 3 个");
    expect(summary.detailTitle).toBe("fourth@example.com, fifth@example.com, sixth@example.com");

    const single = summarizeQuotaProgress({
      accounts,
      statuses: { a1: "done", a2: "models", a3: "queued" },
      total: 14,
      fallbackCurrent: 2,
      messages: MESSAGES["zh-CN"],
    });
    expect(single.label).toBe("1/14 · 同步模型中");
    expect(single.detail).toBe("second@example.com");

    const completed = summarizeQuotaProgress({
      accounts,
      statuses: { a1: "done", a2: "done", a3: "error" },
      total: 14,
      fallbackCurrent: 3,
      messages: MESSAGES["zh-CN"],
    });
    expect(completed.label).toBe("已处理 3/14");
    expect(completed.detail).toBeUndefined();
  });

  it("derives exact completed count and concurrent active emails for probe jobs", () => {
    const baseJob: ProbeJobSnapshot = {
      jobId: 7,
      running: true,
      model: "claude-sonnet",
      current: 2,
      total: 6,
      activeAccountId: "a5",
      statuses: {
        a1: "done",
        a2: "error",
        a3: "probing",
        a4: "probing",
        a5: "probing",
        a6: "queued",
      },
    };
    const concurrent = summarizeProbeProgress({
      accounts,
      probeJob: baseJob,
      messages: MESSAGES["zh-CN"],
    });
    expect(concurrent.label).toBe("测活 2/6 · 3 个并发 · claude-sonnet");
    expect(concurrent.detail).toBe("third@example.com");
    expect(concurrent.detailSuffix).toBe("等 3 个");
    expect(concurrent.detailTitle).toBe("third@example.com, fourth@example.com, fifth@example.com");

    const single = summarizeProbeProgress({
      accounts,
      probeJob: {
        ...baseJob,
        statuses: { a1: "done", a2: "probing", a3: "queued" },
      },
      messages: MESSAGES["en-US"],
    });
    expect(single.label).toBe("Probing 1/6 · claude-sonnet");
    expect(single.detail).toBe("second@example.com");
  });

  it("never regresses advanced SSE account statuses when snapshots arrive out of order", () => {
    expect(
      mergeQuotaStatuses(
        { a1: "done", a2: "models", a3: "usage", a4: "incomplete" },
        { a1: "queued", a2: "usage", a3: "queued", a4: "queued", a5: "queued" }
      )
    ).toEqual({
      a1: "done",
      a2: "models",
      a3: "usage",
      a4: "incomplete",
      a5: "queued",
    });

    expect(
      mergeProbeStatuses(
        { a1: "done", a2: "probing", a3: "error" },
        { a1: "queued", a2: "queued", a3: "queued", a4: "queued" }
      )
    ).toEqual({
      a1: "done",
      a2: "probing",
      a3: "error",
      a4: "queued",
    });
  });

  it("preserves concurrent single-account statuses and clears only terminal targeted status", () => {
    expect(isQuotaStatusActive("queued")).toBe(true);
    expect(isQuotaStatusActive("usage")).toBe(true);
    expect(isQuotaStatusActive("models")).toBe(true);
    expect(isQuotaStatusActive("done")).toBe(false);
    expect(isQuotaStatusActive("error")).toBe(false);
    expect(isQuotaStatusActive("incomplete")).toBe(false);
    expect(isQuotaStatusActive(undefined)).toBe(false);

    const sameJobMerged = mergeConcurrentQuotaStatuses(
      { a1: "models", a2: "queued", single1: "usage", single2: "done" },
      { a1: "usage", a2: "usage" },
      true
    );
    expect(sameJobMerged).toEqual({
      a1: "models",
      a2: "usage",
      single1: "usage",
      single2: "done",
    });

    const newRunMerged = mergeConcurrentQuotaStatuses(
      { single1: "done", single2: "usage" },
      { single1: "queued" },
      false
    );
    expect(newRunMerged).toEqual({
      single1: "queued",
      single2: "usage",
    });

    expect(
      clearTerminalQuotaStatus(
        { single1: "done", single2: "usage", single3: "error" },
        "single1"
      )
    ).toEqual({
      single2: "usage",
      single3: "error",
    });

    const activeUnchanged = { single1: "usage", single2: "done" } as const;
    expect(clearTerminalQuotaStatus(activeUnchanged, "single1")).toBe(activeUnchanged);
  });

  it("keeps concurrent suffix unclipped and renders live elapsed clock in ProgressToastBanner", () => {
    const now = Date.now();
    const html = renderToStaticMarkup(
      createElement(ProgressToastBanner, {
        item: {
          id: "quota",
          label: "1/14 · 3 个查额中",
          detail: "very-long-account-address@example.com",
          detailSuffix: "等 3 个",
          detailTitle: "very-long-account-address@example.com, second@example.com, third@example.com",
          elapsed: { baseMs: 10_000, syncedAtMs: now },
        },
      })
    );
    expect(html).toContain("very-long-account-address@example.com");
    expect(html).toContain("shrink-0 whitespace-nowrap\">等 3 个");
    expect(html).toMatch(/10\.\ds/);
  });

  it("aligns AccountGridCard header badges without block-div line-box offset", () => {
    const injectedGridHtml = renderToStaticMarkup(
      createElement(I18nProvider, {
        children: createElement(TooltipProvider, {
          children: createElement(AccountGridCard, {
            ...props,
            account: {
              ...props.account,
              tier: "pro",
              t3LiveStatus: {
                injected: true,
                enabled: false,
                instanceId: "inst-1",
                displayName: "Codex",
                sandboxExists: true,
                cacheExists: true,
                driftDetected: false,
              },
            },
          }),
        }),
      })
    );
    expect(injectedGridHtml).toContain("rounded-[5px]");
    expect(injectedGridHtml).toContain("h-[18px] w-[18px]");
    expect(injectedGridHtml).not.toMatch(/<div><button[^>]+aria-label=/);
  });
});
