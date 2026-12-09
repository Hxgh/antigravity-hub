import type { AccountHealthStatus, AccountTier, PublicAccount } from "@shared/types";
import { isIssueHealthStatus } from "../components/AccountCard";
import { parseResetTimestampMs } from "./format";

export type AccountSortKey =
  | "smart"
  | "quota"
  | "reset"
  | "tier"
  | "t3"
  | "email"
  | "created";

export type SortDirection = "asc" | "desc";

export const ACCOUNT_SORT_KEYS: readonly AccountSortKey[] = [
  "smart",
  "quota",
  "reset",
  "tier",
  "t3",
  "email",
  "created",
] as const;

export const DEFAULT_SORT_BY: AccountSortKey = "smart";

export const DEFAULT_SORT_DIRECTION: Record<AccountSortKey, SortDirection> = {
  smart: "desc",
  quota: "desc",
  reset: "asc",
  tier: "desc",
  t3: "desc",
  email: "asc",
  created: "desc",
};

const TIER_DESC_RANK: Record<AccountTier, number> = {
  ultra20: 0,
  ultra5: 1,
  ultra: 2,
  pro: 3,
  jio: 4,
  free: 5,
  unknown: 6,
};

export interface AccountQuotaMetrics {
  hasQuota: boolean;
  hasQuotaError: boolean;
  activeGroupCount: number;
  usableGroupCount: number;
  minRemaining: number;
  maxGroupMin: number;
  avgRemaining: number;
  soonestResetMs: number | null;
  hasExpiredReset: boolean;
}

export function isAccountSortKey(value: string | null | undefined): value is AccountSortKey {
  return Boolean(value && (ACCOUNT_SORT_KEYS as readonly string[]).includes(value));
}

export function isSortDirection(value: string | null | undefined): value is SortDirection {
  return value === "asc" || value === "desc";
}

/**
 * Resolve the next sort state when selecting a key (e.g. clicking a column header or menu option).
 * Selecting a new key applies its natural default direction; re-selecting a directional key toggles asc/desc.
 */
export function nextSortState(
  currentKey: AccountSortKey,
  currentDir: SortDirection,
  nextKey: AccountSortKey
): { sortBy: AccountSortKey; sortDir: SortDirection } {
  if (nextKey === "smart") {
    return { sortBy: "smart", sortDir: DEFAULT_SORT_DIRECTION.smart };
  }
  if (nextKey === currentKey) {
    return { sortBy: nextKey, sortDir: currentDir === "asc" ? "desc" : "asc" };
  }
  return { sortBy: nextKey, sortDir: DEFAULT_SORT_DIRECTION[nextKey] };
}

function issueSeverityRank(status: AccountHealthStatus): number {
  switch (status) {
    case "rate_limited":
      return 0;
    case "proxy_error":
      return 1;
    case "validation_required":
      return 2;
    case "auth_expired":
      return 3;
    case "error":
      return 4;
    case "tos_violation":
      return 5;
    default:
      return 6;
  }
}

export function measureAccountQuota(
  account: PublicAccount,
  nowMs: number = Date.now()
): AccountQuotaMetrics {
  const quota = account.quota;
  if (!quota || quota.lastError) {
    return {
      hasQuota: false,
      hasQuotaError: Boolean(quota?.lastError),
      activeGroupCount: 0,
      usableGroupCount: 0,
      minRemaining: -1,
      maxGroupMin: -1,
      avgRemaining: -1,
      soonestResetMs: null,
      hasExpiredReset: false,
    };
  }

  const groupMins: number[] = [];
  const allPercents: number[] = [];
  const consumedFutureResets: number[] = [];
  const anyFutureResets: number[] = [];
  let usableGroupCount = 0;
  let hasExpiredReset = false;

  for (const group of quota.groups) {
    if (group.buckets.length === 0) continue;
    const groupPercents: number[] = [];
    for (const bucket of group.buckets) {
      const pct = bucket.remainingPercent;
      if (Number.isFinite(pct) && pct >= 0 && pct <= 100) {
        groupPercents.push(pct);
        allPercents.push(pct);
      }
      const resetMs = parseResetTimestampMs(bucket.resetTime);
      if (resetMs !== null) {
        if (resetMs > nowMs) {
          anyFutureResets.push(resetMs);
          if (pct < 100) {
            consumedFutureResets.push(resetMs);
          }
        } else if (pct < 100) {
          hasExpiredReset = true;
        }
      }
    }
    if (groupPercents.length > 0) {
      const groupMin = Math.min(...groupPercents);
      if (groupMin > 0) usableGroupCount++;
      groupMins.push(groupMin);
    }
  }

  if (groupMins.length === 0) {
    return {
      hasQuota: false,
      hasQuotaError: false,
      activeGroupCount: 0,
      usableGroupCount: 0,
      minRemaining: -1,
      maxGroupMin: -1,
      avgRemaining: -1,
      soonestResetMs: null,
      hasExpiredReset,
    };
  }

  const soonestResetMs =
    consumedFutureResets.length > 0
      ? Math.min(...consumedFutureResets)
      : anyFutureResets.length > 0
        ? Math.min(...anyFutureResets)
        : null;

  return {
    hasQuota: true,
    hasQuotaError: false,
    activeGroupCount: groupMins.length,
    usableGroupCount,
    minRemaining: Math.min(...groupMins),
    maxGroupMin: Math.max(...groupMins),
    avgRemaining:
      allPercents.length > 0
        ? allPercents.reduce((sum, value) => sum + value, 0) / allPercents.length
        : 0,
    soonestResetMs,
    hasExpiredReset,
  };
}

function compareEmail(a: PublicAccount, b: PublicAccount): number {
  return (
    a.email.localeCompare(b.email, undefined, { numeric: true, sensitivity: "base" }) ||
    a.id.localeCompare(b.id)
  );
}

function compareTimestampMs(isoA?: string | null, isoB?: string | null): number {
  const msA = isoA ? Date.parse(isoA) : 0;
  const msB = isoB ? Date.parse(isoB) : 0;
  const safeA = Number.isFinite(msA) ? msA : 0;
  const safeB = Number.isFinite(msB) ? msB : 0;
  return safeA - safeB;
}

function compareSoonestResetAsc(a: number | null, b: number | null): number {
  if (a !== null && b !== null) return a - b;
  if (a !== null) return -1;
  if (b !== null) return 1;
  return 0;
}

type SmartBand = 0 | 1 | 2 | 3 | 4;

function resolveSmartBand(metrics: AccountQuotaMetrics): SmartBand {
  if (!metrics.hasQuota) {
    return metrics.hasQuotaError ? 4 : 2;
  }
  if (metrics.minRemaining > 0) return 0; // All groups usable
  if (metrics.maxGroupMin > 0) return 1; // Partial quota remaining
  return 3; // Exhausted across all groups
}

function compareWithinSameHealthGroup(
  a: PublicAccount,
  b: PublicAccount,
  ma: AccountQuotaMetrics,
  mb: AccountQuotaMetrics
): number {
  const bandA = resolveSmartBand(ma);
  const bandB = resolveSmartBand(mb);
  if (bandA !== bandB) return bandA - bandB;

  if (bandA === 0) {
    // Fully usable accounts: fuller model-group coverage, higher min/avg remaining, higher plan, earlier reset, email.
    return (
      mb.activeGroupCount - ma.activeGroupCount ||
      mb.minRemaining - ma.minRemaining ||
      mb.avgRemaining - ma.avgRemaining ||
      TIER_DESC_RANK[a.tier] - TIER_DESC_RANK[b.tier] ||
      compareSoonestResetAsc(ma.soonestResetMs, mb.soonestResetMs) ||
      compareEmail(a, b)
    );
  }

  if (bandA === 1) {
    return (
      mb.usableGroupCount - ma.usableGroupCount ||
      mb.avgRemaining - ma.avgRemaining ||
      TIER_DESC_RANK[a.tier] - TIER_DESC_RANK[b.tier] ||
      compareSoonestResetAsc(ma.soonestResetMs, mb.soonestResetMs) ||
      compareEmail(a, b)
    );
  }

  if (bandA === 2) {
    // Unchecked accounts: higher tier first, then newest added, then email.
    return (
      TIER_DESC_RANK[a.tier] - TIER_DESC_RANK[b.tier] ||
      compareTimestampMs(b.createdAt, a.createdAt) ||
      compareEmail(a, b)
    );
  }

  if (bandA === 3) {
    // Exhausted accounts: overdue resets first, then soonest recovery, then tier, then email.
    return (
      Number(mb.hasExpiredReset) - Number(ma.hasExpiredReset) ||
      compareSoonestResetAsc(ma.soonestResetMs, mb.soonestResetMs) ||
      TIER_DESC_RANK[a.tier] - TIER_DESC_RANK[b.tier] ||
      compareEmail(a, b)
    );
  }

  return TIER_DESC_RANK[a.tier] - TIER_DESC_RANK[b.tier] || compareEmail(a, b);
}

/**
 * Default smart sort:
 * 1. Active healthy/unchecked accounts before issue accounts and disabled accounts.
 * 2. Fully usable > partially usable > unchecked > exhausted > quota-error.
 * 3. Within usable: more complete quota groups, higher min/avg remaining %, higher plan tier, sooner reset, email.
 */
export function compareAccountsSmart(
  a: PublicAccount,
  b: PublicAccount,
  ma: AccountQuotaMetrics,
  mb: AccountQuotaMetrics
): number {
  if (a.disabled !== b.disabled) {
    return Number(a.disabled) - Number(b.disabled);
  }

  const issueA = isIssueHealthStatus(a.healthStatus);
  const issueB = isIssueHealthStatus(b.healthStatus);
  if (issueA !== issueB) {
    return Number(issueA) - Number(issueB);
  }

  if (issueA && issueB) {
    const sevDiff = issueSeverityRank(a.healthStatus) - issueSeverityRank(b.healthStatus);
    if (sevDiff !== 0) return sevDiff;
  }

  return compareWithinSameHealthGroup(a, b, ma, mb);
}

function compareQuota(
  a: PublicAccount,
  b: PublicAccount,
  ma: AccountQuotaMetrics,
  mb: AccountQuotaMetrics,
  dir: SortDirection
): number {
  if (a.disabled !== b.disabled) return Number(a.disabled) - Number(b.disabled);

  const issueA = isIssueHealthStatus(a.healthStatus);
  const issueB = isIssueHealthStatus(b.healthStatus);
  if (issueA !== issueB) return Number(issueA) - Number(issueB);

  // Accounts with fetched quota always appear ahead of unchecked accounts in both directions.
  if (ma.hasQuota !== mb.hasQuota) return Number(mb.hasQuota) - Number(ma.hasQuota);

  if (ma.hasQuota && mb.hasQuota) {
    const sign = dir === "desc" ? -1 : 1;
    const minDiff = (ma.minRemaining - mb.minRemaining) * sign;
    if (minDiff !== 0) return minDiff;
    const avgDiff = (ma.avgRemaining - mb.avgRemaining) * sign;
    if (avgDiff !== 0) return avgDiff;
    const groupDiff = mb.activeGroupCount - ma.activeGroupCount;
    if (groupDiff !== 0) return groupDiff;
  }

  return compareAccountsSmart(a, b, ma, mb);
}

function compareReset(
  a: PublicAccount,
  b: PublicAccount,
  ma: AccountQuotaMetrics,
  mb: AccountQuotaMetrics,
  dir: SortDirection
): number {
  if (a.disabled !== b.disabled) return Number(a.disabled) - Number(b.disabled);

  const issueA = isIssueHealthStatus(a.healthStatus);
  const issueB = isIssueHealthStatus(b.healthStatus);
  if (issueA !== issueB) return Number(issueA) - Number(issueB);

  const resetBucket = (m: AccountQuotaMetrics): number => {
    if (dir === "asc") {
      if (m.hasExpiredReset) return 0;
      if (m.soonestResetMs !== null) return 1;
      return m.hasQuota ? 2 : 3;
    }
    if (m.soonestResetMs !== null) return 0;
    if (m.hasExpiredReset) return 1;
    return m.hasQuota ? 2 : 3;
  };

  const bucketA = resetBucket(ma);
  const bucketB = resetBucket(mb);
  if (bucketA !== bucketB) return bucketA - bucketB;

  if (ma.soonestResetMs !== null && mb.soonestResetMs !== null) {
    const diff =
      dir === "asc"
        ? ma.soonestResetMs - mb.soonestResetMs
        : mb.soonestResetMs - ma.soonestResetMs;
    if (diff !== 0) return diff;
  }

  return compareAccountsSmart(a, b, ma, mb);
}

function compareTier(
  a: PublicAccount,
  b: PublicAccount,
  ma: AccountQuotaMetrics,
  mb: AccountQuotaMetrics,
  dir: SortDirection
): number {
  const knownA = a.tier !== "unknown";
  const knownB = b.tier !== "unknown";
  // Keep unrecognized tiers at the end in both directions.
  if (knownA !== knownB) return Number(knownB) - Number(knownA);

  if (knownA && knownB) {
    const rankDiff =
      dir === "desc"
        ? TIER_DESC_RANK[a.tier] - TIER_DESC_RANK[b.tier]
        : TIER_DESC_RANK[b.tier] - TIER_DESC_RANK[a.tier];
    if (rankDiff !== 0) return rankDiff;
  }

  return compareAccountsSmart(a, b, ma, mb);
}

function t3Rank(account: PublicAccount): number {
  if (!account.t3LiveStatus.injected) return 0;
  return account.t3LiveStatus.enabled ? 2 : 1;
}

function compareT3(
  a: PublicAccount,
  b: PublicAccount,
  ma: AccountQuotaMetrics,
  mb: AccountQuotaMetrics,
  dir: SortDirection
): number {
  const diff = dir === "desc" ? t3Rank(b) - t3Rank(a) : t3Rank(a) - t3Rank(b);
  if (diff !== 0) return diff;
  return compareAccountsSmart(a, b, ma, mb);
}

export function sortAccounts(
  accounts: readonly PublicAccount[],
  options: {
    sortBy?: AccountSortKey;
    sortDir?: SortDirection;
    nowMs?: number;
  } = {}
): PublicAccount[] {
  const sortBy = options.sortBy ?? DEFAULT_SORT_BY;
  const sortDir = options.sortDir ?? DEFAULT_SORT_DIRECTION[sortBy];
  const nowMs = options.nowMs ?? Date.now();

  if (accounts.length <= 1) return [...accounts];

  const decorated = accounts.map((account, index) => ({
    account,
    index,
    metrics: measureAccountQuota(account, nowMs),
  }));

  decorated.sort((left, right) => {
    const a = left.account;
    const b = right.account;
    const ma = left.metrics;
    const mb = right.metrics;

    let cmp = 0;
    switch (sortBy) {
      case "quota":
        cmp = compareQuota(a, b, ma, mb, sortDir);
        break;
      case "reset":
        cmp = compareReset(a, b, ma, mb, sortDir);
        break;
      case "tier":
        cmp = compareTier(a, b, ma, mb, sortDir);
        break;
      case "t3":
        cmp = compareT3(a, b, ma, mb, sortDir);
        break;
      case "email":
        cmp = sortDir === "asc" ? compareEmail(a, b) : compareEmail(b, a);
        break;
      case "created":
        cmp =
          sortDir === "desc"
            ? compareTimestampMs(b.createdAt, a.createdAt)
            : compareTimestampMs(a.createdAt, b.createdAt);
        if (cmp === 0) cmp = compareEmail(a, b);
        break;
      case "smart":
      default:
        cmp = compareAccountsSmart(a, b, ma, mb);
        break;
    }

    return cmp || left.index - right.index;
  });

  return decorated.map((item) => item.account);
}
