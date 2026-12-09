import { describe, expect, it } from "vitest";
import type { PublicAccount } from "@shared/types";
import {
  DEFAULT_SORT_BY,
  DEFAULT_SORT_DIRECTION,
  nextSortState,
  sortAccounts,
} from "../src/client/lib/account-sort";
import { getInitialSortPrefs } from "../src/client/lib/ui-prefs";

function makeAccount(
  id: string,
  overrides: Partial<PublicAccount> = {}
): PublicAccount {
  return {
    id,
    email: `${id}@example.com`,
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
    ...overrides,
  };
}

function makeQuota(
  groups: Array<{ name: string; buckets: Array<{ pct: number; reset?: string }> }>,
  lastError?: string
): PublicAccount["quota"] {
  return {
    checkedAt: "2026-12-08T00:00:00Z",
    lastError,
    groups: groups.map((g, gi) => ({
      name: g.name,
      buckets: g.buckets.map((b, bi) => ({
        id: `b-${gi}-${bi}`,
        name: bi === 0 ? "5h" : "weekly",
        window: bi === 0 ? "5h" : "weekly",
        remainingFraction: b.pct / 100,
        remainingPercent: b.pct,
        usedPercent: 100 - b.pct,
        resetTime: b.reset,
      })),
    })),
  };
}

describe("account sorting rules and defaults", () => {
  const nowMs = Date.parse("2026-12-08T12:00:00Z");

  it("defaults sort preferences to smart default without mutating inputs", () => {
    expect(DEFAULT_SORT_BY).toBe("smart");
    expect(getInitialSortPrefs()).toEqual({
      sortBy: "smart",
      sortDir: DEFAULT_SORT_DIRECTION.smart,
    });

    expect(nextSortState("smart", "desc", "quota")).toEqual({
      sortBy: "quota",
      sortDir: "desc",
    });
    expect(nextSortState("quota", "desc", "quota")).toEqual({
      sortBy: "quota",
      sortDir: "asc",
    });
    expect(nextSortState("quota", "asc", "reset")).toEqual({
      sortBy: "reset",
      sortDir: "asc",
    });
    expect(nextSortState("reset", "asc", "smart")).toEqual({
      sortBy: "smart",
      sortDir: "desc",
    });
  });

  it("applies the smart default ranking: healthy usable -> partial -> unchecked -> exhausted -> issues -> disabled", () => {
    const accounts = [
      makeAccount("disabled-full", {
        disabled: true,
        tier: "ultra20",
        quota: makeQuota([
          { name: "Gemini", buckets: [{ pct: 100 }] },
          { name: "Claude", buckets: [{ pct: 100 }] },
        ]),
      }),
      makeAccount("tos-issue", {
        healthStatus: "tos_violation",
        quota: makeQuota([{ name: "Gemini", buckets: [{ pct: 100 }] }]),
      }),
      makeAccount("rate-limit-issue", {
        healthStatus: "rate_limited",
      }),
      makeAccount("exhausted-later", {
        quota: makeQuota([
          { name: "Gemini", buckets: [{ pct: 0, reset: "2026-12-08T16:00:00Z" }] },
        ]),
      }),
      makeAccount("exhausted-overdue", {
        quota: makeQuota([
          { name: "Gemini", buckets: [{ pct: 0, reset: "2026-12-08T11:30:00Z" }] },
        ]),
      }),
      makeAccount("exhausted-soon", {
        quota: makeQuota([
          { name: "Gemini", buckets: [{ pct: 0, reset: "2026-12-08T12:30:00Z" }] },
        ]),
      }),
      makeAccount("unchecked-pro", {
        tier: "pro",
        createdAt: "2026-12-07T08:00:00Z",
      }),
      makeAccount("unchecked-ultra", {
        tier: "ultra",
        createdAt: "2026-12-06T08:00:00Z",
      }),
      makeAccount("partial-usable", {
        quota: makeQuota([
          { name: "Gemini", buckets: [{ pct: 80, reset: "2026-12-08T14:00:00Z" }] },
          { name: "Claude", buckets: [{ pct: 0, reset: "2026-12-08T15:00:00Z" }] },
        ]),
      }),
      makeAccount("single-group-full", {
        tier: "ultra20",
        quota: makeQuota([{ name: "Gemini", buckets: [{ pct: 100 }] }]),
      }),
      makeAccount("pro-80", {
        tier: "pro",
        quota: makeQuota([
          { name: "Gemini", buckets: [{ pct: 80, reset: "2026-12-08T13:00:00Z" }] },
          { name: "Claude", buckets: [{ pct: 90, reset: "2026-12-08T13:00:00Z" }] },
        ]),
      }),
      makeAccount("pro-100", {
        tier: "pro",
        quota: makeQuota([
          { name: "Gemini", buckets: [{ pct: 100, reset: "1970-01-01T00:00:00Z" }] },
          { name: "Claude", buckets: [{ pct: 100 }] },
        ]),
      }),
      makeAccount("ultra20-100", {
        tier: "ultra20",
        quota: makeQuota([
          { name: "Gemini", buckets: [{ pct: 100 }] },
          { name: "Claude", buckets: [{ pct: 100 }] },
        ]),
      }),
    ];

    const originalIds = accounts.map((a) => a.id);
    const sorted = sortAccounts(accounts, { nowMs });

    expect(accounts.map((a) => a.id)).toEqual(originalIds);
    expect(sorted.map((a) => a.id)).toEqual([
      "ultra20-100",
      "pro-100",
      "pro-80",
      "single-group-full",
      "partial-usable",
      "unchecked-ultra",
      "unchecked-pro",
      "exhausted-overdue",
      "exhausted-soon",
      "exhausted-later",
      "rate-limit-issue",
      "tos-issue",
      "disabled-full",
    ]);
  });

  it("sorts by remaining quota, reset time, tier, t3 status, email, and createdAt", () => {
    const accounts = [
      makeAccount("acc-10", {
        email: "acc10@example.com",
        tier: "free",
        createdAt: "2026-12-03T08:00:00Z",
        quota: makeQuota([{ name: "Gemini", buckets: [{ pct: 15, reset: "2026-12-08T12:20:00Z" }] }]),
        t3LiveStatus: {
          injected: true,
          enabled: false,
          sandboxExists: true,
          cacheExists: true,
          driftDetected: false,
        },
      }),
      makeAccount("acc-2", {
        email: "acc2@example.com",
        tier: "ultra5",
        createdAt: "2026-12-08T08:00:00Z",
        quota: makeQuota([{ name: "Gemini", buckets: [{ pct: 90, reset: "2026-12-08T16:00:00Z" }] }]),
        t3LiveStatus: {
          injected: true,
          enabled: true,
          sandboxExists: true,
          cacheExists: true,
          driftDetected: false,
        },
      }),
      makeAccount("acc-unknown", {
        email: "zed@example.com",
        tier: "unknown",
        createdAt: "2026-12-05T08:00:00Z",
        quota: makeQuota([{ name: "Gemini", buckets: [{ pct: 100, reset: "1970-01-01T00:00:00Z" }] }]),
      }),
      makeAccount("acc-unchecked", {
        email: "alpha@example.com",
        tier: "pro",
        createdAt: "2026-12-04T08:00:00Z",
      }),
    ];

    expect(sortAccounts(accounts, { sortBy: "quota", sortDir: "desc", nowMs }).map((a) => a.id)).toEqual([
      "acc-unknown",
      "acc-2",
      "acc-10",
      "acc-unchecked",
    ]);
    // Ascending quota still keeps unchecked below fetched quotas.
    expect(sortAccounts(accounts, { sortBy: "quota", sortDir: "asc", nowMs }).map((a) => a.id)).toEqual([
      "acc-10",
      "acc-2",
      "acc-unknown",
      "acc-unchecked",
    ]);

    // Reset time asc puts earliest active countdown first, unstarted 100% and unchecked below.
    expect(sortAccounts(accounts, { sortBy: "reset", sortDir: "asc", nowMs }).map((a) => a.id)).toEqual([
      "acc-10",
      "acc-2",
      "acc-unknown",
      "acc-unchecked",
    ]);
    expect(sortAccounts(accounts, { sortBy: "reset", sortDir: "desc", nowMs }).map((a) => a.id)).toEqual([
      "acc-2",
      "acc-10",
      "acc-unknown",
      "acc-unchecked",
    ]);

    // Tier keeps unknown at the bottom even in ascending order.
    expect(sortAccounts(accounts, { sortBy: "tier", sortDir: "desc", nowMs }).map((a) => a.id)).toEqual([
      "acc-2",
      "acc-unchecked",
      "acc-10",
      "acc-unknown",
    ]);
    expect(sortAccounts(accounts, { sortBy: "tier", sortDir: "asc", nowMs }).map((a) => a.id)).toEqual([
      "acc-10",
      "acc-unchecked",
      "acc-2",
      "acc-unknown",
    ]);

    // T3 status puts enabled -> paused -> unlinked on desc.
    expect(sortAccounts(accounts, { sortBy: "t3", sortDir: "desc", nowMs }).map((a) => a.id)).toEqual([
      "acc-2",
      "acc-10",
      "acc-unknown",
      "acc-unchecked",
    ]);

    // Natural numeric email ordering (acc2 before acc10).
    expect(sortAccounts(accounts, { sortBy: "email", sortDir: "asc", nowMs }).map((a) => a.id)).toEqual([
      "acc-2",
      "acc-10",
      "acc-unchecked",
      "acc-unknown",
    ]);

    // CreatedAt desc puts newest added first.
    expect(sortAccounts(accounts, { sortBy: "created", sortDir: "desc", nowMs }).map((a) => a.id)).toEqual([
      "acc-2",
      "acc-unknown",
      "acc-unchecked",
      "acc-10",
    ]);
  });
});
