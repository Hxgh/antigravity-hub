import { describe, expect, it } from "vitest";
import {
  canonicalEmailKey,
  defaultT3DisplayName,
  emailsMatch,
  formatCompactReset,
  formatHealthBadge,
  formatQuotaGroupName,
  formatQuotaWindowLabel,
  formatRelativeReset,
  formatSourceLabel,
  formatT3DisplayName,
  formatTierBadge,
  pickUnifiedT3AccentColor,
  quotaBarColor,
  quotaBarOpacity,
  quotaTextOpacity,
  resolveAccountModelCatalog,
  resolveCommonProbeModelCatalog,
  sortQuotaBuckets,
  summarizeModelFamilies,
} from "../src/client/lib/format";
import { countAccountStatuses, filterAccounts } from "../src/client/lib/account-filters";
import { getInitialLocalePreference, interpolate, resolveLocale } from "../src/client/lib/i18n";
import { getInitialThemeMode } from "../src/client/lib/theme";
import { accountMatchesTarget, partitionStatusBarTargets, resolveTargetSummaries } from "../src/client/lib/targets";
import { getInitialViewMode } from "../src/client/lib/ui-prefs";
import type { PublicAccount } from "@shared/types";

describe("client format, i18n, theme, and ui preference helpers", () => {
  it("formats source, tier, and health badges with restrained variants", () => {
    expect(formatSourceLabel("cpa")).toBe("CPA");
    expect(formatSourceLabel("cockpit")).toBe("Cockpit");
    expect(formatSourceLabel("sub2api")).toBe("Sub2API");
    expect(formatTierBadge("ultra")).toEqual({ label: "Ultra", variant: "secondary" });
    expect(formatTierBadge("pro")).toEqual({ label: "Pro", variant: "secondary" });
    expect(summarizeModelFamilies([
      { id: "claude-opus-5-5-thinking-low", name: "Claude Opus 5.5 Thinking (Low)" },
      { id: "claude-opus-5-5-thinking-high", name: "Claude Opus 5.5 Thinking (High)" },
      { id: "gemini-4-neon-high", name: "Gemini 4 Neon (High)" },
    ])).toEqual(["Claude Opus 5.5 Thinking", "Gemini 4 Neon"]);
    expect(
      resolveAccountModelCatalog(null, [
        { id: "claude-opus-5-5-thinking-low", name: "Claude Opus 5.5 Thinking (Low)" },
        { id: "claude-opus-5-5-thinking-high", name: "Claude Opus 5.5 Thinking (High)" },
        { id: "gemini-4-neon-high", name: "Gemini 4 Neon (High)" },
      ])
    ).toEqual([
      { id: "claude-opus-5-5", name: "Claude Opus 5.5" },
      { id: "gemini-4-neon", name: "Gemini 4 Neon" },
    ]);
    expect(formatHealthBadge("tos_violation")).toEqual({
      label: "403 TOS",
      variant: "destructive",
      dotClass: "bg-status-danger",
    });
    expect(formatHealthBadge("validation_required")).toMatchObject({
      variant: "warning",
      dotClass: "bg-status-warning",
    });
    expect(formatHealthBadge("healthy").dotClass).toBe("bg-status-success");
    expect(formatHealthBadge("unchecked").dotClass).toBe("bg-muted-foreground/60");
  });

  it("defaults locale, theme to system, and view mode to grid", () => {
    expect(getInitialLocalePreference()).toBe("system");
    expect(getInitialThemeMode()).toBe("system");
    expect(getInitialViewMode()).toBe("grid");
    expect(["zh-CN", "en-US"]).toContain(resolveLocale("system"));
    expect(resolveLocale("en-US")).toBe("en-US");
    expect(interpolate("Checked {current}/{total}", { current: 2, total: 5 })).toBe(
      "Checked 2/5"
    );
  });

  it("picks quota bar colors, smooth opacities, unified T3 naming presets, and recommended uniform accents", () => {
    expect(quotaBarColor(25)).toBe("bg-foreground");
    expect(quotaBarColor(10)).toBe("bg-status-warning");
    expect(quotaBarColor(5)).toBe("bg-status-danger");

    expect(quotaBarOpacity(0)).toBe(0.36);
    expect(quotaBarOpacity(100)).toBe(1);
    expect(quotaBarOpacity(50)).toBeGreaterThan(quotaBarOpacity(20));
    expect(quotaBarOpacity(80)).toBeGreaterThan(quotaBarOpacity(50));

    expect(quotaTextOpacity(0)).toBe(0.46);
    expect(quotaTextOpacity(100)).toBe(1);
    expect(quotaTextOpacity(60)).toBeGreaterThan(quotaTextOpacity(15));

    expect(formatQuotaGroupName("Gemini Models")).toBe("Gemini");
    expect(formatQuotaGroupName("Claude and GPT models")).toBe("Claude / GPT");
    expect(formatQuotaWindowLabel("weekly", "zh-CN")).toBe("周");
    expect(formatQuotaWindowLabel("weekly", "en-US")).toBe("7d");
    expect(formatQuotaWindowLabel("5h", "zh-CN")).toBe("5h");

    const nowMs = Date.parse("2026-12-06T08:00:00Z");
    expect(formatCompactReset("2026-12-09T13:20:00Z", "zh-CN", nowMs)).toBe("3d5h");
    expect(formatCompactReset("2026-12-09T08:00:00Z", "zh-CN", nowMs)).toBe("3d");
    expect(formatCompactReset("2026-12-06T12:32:00Z", "zh-CN", nowMs)).toBe("4h32m");
    expect(formatCompactReset("2026-12-06T13:00:00Z", "zh-CN", nowMs)).toBe("5h");
    expect(formatCompactReset("2026-12-06T08:45:00Z", "zh-CN", nowMs)).toBe("45m");
    expect(formatCompactReset("2026-12-06T08:00:30Z", "zh-CN", nowMs)).toBe("<1m");
    expect(formatCompactReset("2026-12-06T07:59:00Z", "zh-CN", nowMs)).toBe("0m");
    expect(formatCompactReset("1970-01-01T00:00:00Z", "zh-CN", nowMs)).toBeNull();
    expect(formatCompactReset(null, "zh-CN", nowMs)).toBeNull();
    expect(formatRelativeReset("2026-12-06T12:32:00Z", "zh-CN", nowMs)).toBe("4小时32分");
    expect(formatRelativeReset("2026-12-06T08:00:30Z", "en-US", nowMs)).toBe("<1m");
    expect(formatRelativeReset("2026-12-06T07:59:00Z", "zh-CN", nowMs)).toBe("0分钟");
    expect(formatRelativeReset("1970-01-01T00:00:00Z", "zh-CN", nowMs)).toBe("未开始计时");
    expect(
      sortQuotaBuckets([
        {
          id: "g-w",
          name: "Weekly",
          window: "weekly",
          remainingFraction: 0.9,
          usedPercent: 10,
          remainingPercent: 90,
        },
        {
          id: "g-5h",
          name: "5h",
          window: "5h",
          remainingFraction: 0.6,
          usedPercent: 40,
          remainingPercent: 60,
        },
      ]).map((b) => b.window)
    ).toEqual(["5h", "weekly"]);

    const sample: PublicAccount = {
      id: "acc_1",
      email: "user@example.com",
      alias: "Work Main",
      accentColor: "#10B981",
      sourceFormat: "cpa",
      tier: "pro",
      disabled: false,
      healthStatus: "healthy",
      proxy: { mode: "inherit", proxyUrl: "", noProxy: "" },
      effectiveProxyDisplay: "直连",
      hasRefreshToken: true,
      hasAccessToken: true,
      hasOauthClient: false,
      tokenPreview: "1//0...abcd",
      t3LiveStatus: {
        injected: false,
        enabled: false,
        sandboxExists: false,
        cacheExists: false,
        driftDetected: false,
      },
      availableModels: [],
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
      createdAt: "2026-12-05T00:00:00Z",
      updatedAt: "2026-12-05T00:00:00Z",
    };

    expect(defaultT3DisplayName(sample)).toBe("AG · Work Main");
    expect(formatT3DisplayName(sample, "compact")).toBe("Work Main");
    expect(formatT3DisplayName(sample, "prefix")).toBe("AG · Work Main");
    expect(formatT3DisplayName(sample, "tier")).toBe("[Pro] Work Main");
    expect(formatT3DisplayName({ ...sample, tier: "ultra20" }, "tier")).toBe("[Ultra 20] Work Main");
    expect(formatT3DisplayName({ ...sample, tier: "ultra5" }, "tier")).toBe("[Ultra 5] Work Main");
    expect(formatT3DisplayName({ ...sample, tier: "jio" }, "tier")).toBe("[Jio] Work Main");
    expect(formatT3DisplayName({ ...sample, tier: "unknown" }, "tier")).toBe("[AG] Work Main");
    expect(formatT3DisplayName(sample, "email")).toBe("Work Main (user@example.com)");

    expect(pickUnifiedT3AccentColor(sample, "brand", [])).toBe("#10B981");
    expect(pickUnifiedT3AccentColor(sample, "tier", [])).toBe("#6366F1");
    expect(pickUnifiedT3AccentColor({ ...sample, tier: "ultra20" }, "tier", [])).toBe("#0EA5E9");
    expect(pickUnifiedT3AccentColor({ ...sample, tier: "jio" }, "tier", [])).toBe("#10B981");
    expect(pickUnifiedT3AccentColor(sample, "match", ["#0EA5E9"])).toBe("#0EA5E9");

    // Target registry: hides unconfigured tools, prioritizes active tools, and folds overflow past cap
    const emptySummaries = resolveTargetSummaries([sample], {
      agyCliActiveEmail: null,
      t3SettingsExists: false,
      t3TotalAntigravityCount: 0,
      t3EnabledAntigravityCount: 0,
    });
    expect(emptySummaries).toEqual([]);

    const activeSample: PublicAccount = {
      ...sample,
      t3LiveStatus: { ...sample.t3LiveStatus, injected: true, enabled: true },
    };
    const pausedSample: PublicAccount = {
      ...sample,
      id: "acc_2",
      email: "paused@example.com",
      t3LiveStatus: { ...sample.t3LiveStatus, injected: true, enabled: false },
    };
    expect(accountMatchesTarget(activeSample, "t3")).toBe(true);
    expect(accountMatchesTarget(pausedSample, "t3")).toBe(true);
    expect(accountMatchesTarget(sample, "t3")).toBe(false);

    const bothSummaries = resolveTargetSummaries([activeSample, pausedSample], {
      agyCliActiveEmail: "user@example.com",
      t3SettingsExists: true,
      t3TotalAntigravityCount: 3,
      t3EnabledAntigravityCount: 2,
    });
    expect(bothSummaries[0]?.linkedCount).toBe(2);
    expect(bothSummaries[0]?.activeCount).toBe(1);
    expect(bothSummaries.map((s) => s.id)).toEqual(["t3", "cli"]);
    const partitioned = partitionStatusBarTargets(bothSummaries, 1);
    expect(partitioned.inline.map((s) => s.id)).toEqual(["t3"]);
    expect(partitioned.overflow.map((s) => s.id)).toEqual(["cli"]);
  });

  it("computes common probe models and shared effort gradients across selected accounts", () => {
    const hydrogenAll = [
      { id: "gemini-4-hydrogen-low", name: "Gemini 4 Hydrogen (Low)" },
      { id: "gemini-4-hydrogen-medium", name: "Gemini 4 Hydrogen (Medium)" },
      { id: "gemini-4-hydrogen-high", name: "Gemini 4 Hydrogen (High)" },
      { id: "gemini-4-hydrogen-xhigh", name: "Gemini 4 Hydrogen (XHigh)" },
    ];
    const richCatalog = [
      ...hydrogenAll,
      { id: "gemini-4-carbon-low", name: "Gemini 4 Carbon (Low)" },
      { id: "claude-opus-5-5-low", name: "Claude Opus 5.5 (Low)" },
      { id: "claude-opus-5-5-medium", name: "Claude Opus 5.5 (Medium)" },
      { id: "claude-opus-5-5-high", name: "Claude Opus 5.5 (High)" },
    ];

    const mixed = resolveCommonProbeModelCatalog([
      { availableModels: hydrogenAll },
      { availableModels: richCatalog },
    ]);
    expect(mixed.usedFallback).toBe(false);
    expect(mixed.defaultBaseId).toBe("gemini-4-hydrogen");
    expect(mixed.defaultEffort).toBe("low");
    expect(mixed.models.map((m) => m.baseId)).toEqual(["gemini-4-hydrogen"]);
    expect(mixed.models[0]?.variants.map((v) => v.effort)).toEqual([
      "low",
      "medium",
      "high",
      "xhigh",
    ]);

    const richOnly = resolveCommonProbeModelCatalog(
      [{ availableModels: richCatalog }, { availableModels: richCatalog }],
      "claude-opus-5-5-high"
    );
    expect(richOnly.defaultBaseId).toBe("claude-opus-5-5");
    expect(richOnly.defaultEffort).toBe("high");
    const claudeOpt = richOnly.models.find((m) => m.baseId === "claude-opus-5-5");
    expect(claudeOpt?.variants.map((v) => v.effort)).toEqual(["low", "medium", "high"]);

    const empty = resolveCommonProbeModelCatalog([{ availableModels: [] }]);
    expect(empty.usedFallback).toBe(true);
    expect(empty.defaultBaseId).toBe("gemini-4-hydrogen");
    expect(empty.defaultEffort).toBe("default");
  });

  it("counts and filters accounts by status and search query", () => {
    const base: PublicAccount = {
      id: "acc_healthy",
      email: "healthy@example.com",
      accentColor: "#10B981",
      sourceFormat: "manual",
      tier: "pro",
      disabled: false,
      healthStatus: "healthy",
      proxy: { mode: "inherit", proxyUrl: "", noProxy: "" },
      effectiveProxyDisplay: "direct",
      hasRefreshToken: true,
      hasAccessToken: true,
      hasOauthClient: false,
      tokenPreview: "",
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
      createdAt: "2026-12-06T00:00:00Z",
      updatedAt: "2026-12-06T00:00:00Z",
    };
    const issue: PublicAccount = {
      ...base,
      id: "acc_issue",
      email: "expired@example.com",
      healthStatus: "auth_expired",
      notes: "needs relogin",
    };
    const disabled: PublicAccount = {
      ...base,
      id: "acc_disabled",
      email: "paused@example.com",
      disabled: true,
      healthStatus: "tos_violation",
    };
    const pool = [base, issue, disabled];

    expect(countAccountStatuses(pool)).toEqual({ all: 2, available: 1, issues: 1, disabled: 1 });
    expect(filterAccounts(pool, "", "all").map((a) => a.id)).toEqual(["acc_healthy", "acc_issue"]);
    expect(filterAccounts(pool, "", "available").map((a) => a.id)).toEqual(["acc_healthy"]);
    expect(filterAccounts(pool, "", "issues").map((a) => a.id)).toEqual(["acc_issue"]);
    expect(filterAccounts(pool, "", "disabled").map((a) => a.id)).toEqual(["acc_disabled"]);
    expect(filterAccounts(pool, "relogin", "all").map((a) => a.id)).toEqual(["acc_issue"]);
  });

  it("matches Gmail dot and googlemail domain variations while keeping other domains strict", () => {
    const gmail = ["gmail", "com"].join(".");
    const googlemail = ["googlemail", "com"].join(".");

    expect(canonicalEmailKey(`First.Last@${gmail}`)).toBe(`firstlast@${gmail}`);
    expect(canonicalEmailKey(`First.Last@${googlemail}`)).toBe(`firstlast@${gmail}`);
    expect(emailsMatch(`first.last@${gmail}`, `firstlast@${gmail}`)).toBe(true);
    expect(emailsMatch(`first.last@${googlemail}`, `firstlast@${gmail}`)).toBe(true);
    expect(emailsMatch("first.last@example.com", "firstlast@example.com")).toBe(false);
  });
});
