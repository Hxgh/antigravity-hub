import type {
  AccountHealthStatus,
  AccountModelInfo,
  AccountTier,
  PublicAccount,
  QuotaBucket,
  SourceFormat,
} from "@shared/types";
import type { Locale, Messages } from "./i18n";

export function formatSourceLabel(fmt: SourceFormat): string {
  switch (fmt) {
    case "cpa":
      return "CPA";
    case "cockpit":
      return "Cockpit";
    case "sub2api":
      return "Sub2API";
    case "manual":
      return "T3";
  }
}

export function formatTierBadge(tier: AccountTier, unknownLabel = "Unknown"): {
  label: string;
  variant: "secondary" | "outline";
} {
  switch (tier) {
    case "ultra20":
      return { label: "Ultra 20", variant: "secondary" };
    case "ultra5":
      return { label: "Ultra 5", variant: "secondary" };
    case "ultra":
      return { label: "Ultra", variant: "secondary" };
    case "pro":
      return { label: "Pro", variant: "secondary" };
    case "free":
      return { label: "Free", variant: "outline" };
    case "jio":
      return { label: "Jio", variant: "outline" };
    default:
      return { label: unknownLabel, variant: "outline" };
  }
}

export function summarizeModelFamilies(models?: AccountModelInfo[]): string[] {
  if (!models || models.length === 0) return [];
  const seen = new Set<string>();
  const families: string[] = [];
  for (const m of models) {
    const clean = m.name.replace(/\s*\([^)]*\)\s*$/, "").trim() || m.id;
    if (!seen.has(clean)) {
      seen.add(clean);
      families.push(clean);
    }
  }
  return families;
}

export type ProbeEffortLevel =
  | "low"
  | "medium"
  | "high"
  | "xhigh"
  | "thinking"
  | "default";

export interface ProbeModelVariant {
  effort: ProbeEffortLevel;
  id: string;
}

export interface ProbeModelOption {
  baseId: string;
  name: string;
  variants: ProbeModelVariant[];
}

export interface ProbeModelCatalogResolution {
  models: ProbeModelOption[];
  defaultBaseId: string;
  defaultEffort: ProbeEffortLevel;
  preferredMatched: boolean;
  populatedCount: number;
  usedFallback: boolean;
}

const EFFORT_PRIORITY: ProbeEffortLevel[] = [
  "low",
  "medium",
  "high",
  "xhigh",
  "thinking",
  "default",
];

function splitModelEffort(m: AccountModelInfo): {
  baseId: string;
  baseName: string;
  effort: ProbeEffortLevel;
  variantId: string;
} {
  const variantId = m.id.trim();
  let baseId = variantId;
  let effort: ProbeEffortLevel = "default";
  const lower = baseId.toLowerCase();
  for (const suffix of ["-xhigh", "-high", "-medium", "-low"] as const) {
    if (lower.endsWith(suffix)) {
      baseId = baseId.slice(0, -suffix.length);
      effort = suffix.slice(1) as ProbeEffortLevel;
      break;
    }
  }
  if (baseId.toLowerCase().endsWith("-thinking")) {
    baseId = baseId.slice(0, -"-thinking".length);
    if (effort === "default") {
      effort = "thinking";
    }
  }
  const baseName =
    m.name
      .replace(/\s*\((low|medium|high|xhigh)\)\s*$/i, "")
      .replace(/\s+Thinking$/i, "")
      .trim() || baseId;
  return { baseId, baseName, effort, variantId };
}

function rankProbeBaseModel(baseId: string): [number, number, string] {
  const lower = baseId.trim().toLowerCase();
  let tier = 4;
  if (lower.includes("hydrogen")) tier = 0;
  else if (lower.includes("carbon")) tier = 1;
  else if (lower.includes("neon")) tier = 2;
  else if (lower.includes("gemini") && !lower.includes("orchestrator")) tier = 3;
  else if (lower.includes("claude") || lower.includes("orchestrator")) tier = 5;
  return [tier, lower.length, lower];
}

/** Resolve an account's clean deduplicated model catalog (preferring live T3 catalog, else normalized agy models). */
export function resolveAccountModelCatalog(
  account?: Pick<PublicAccount, "availableModels" | "t3LiveStatus"> | null,
  fallbackModels?: AccountModelInfo[]
): AccountModelInfo[] {
  const liveModels = account?.t3LiveStatus?.models ?? [];
  if (liveModels.length > 0) return liveModels;

  const rawModels =
    account?.availableModels && account.availableModels.length > 0
      ? account.availableModels
      : (fallbackModels ?? []);

  const out: AccountModelInfo[] = [];
  const seen = new Set<string>();
  for (const m of rawModels) {
    const { baseId, baseName } = splitModelEffort(m);
    if (!baseId || seen.has(baseId)) continue;
    seen.add(baseId);
    out.push({ id: baseId, name: baseName });
  }
  return out;
}

/**
 * Compute shared base models and shared reasoning effort levels across the given accounts.
 * Falls back cleanly to `gemini-4-hydrogen` when no account has synced models yet or sets are disjoint.
 */
export function resolveCommonProbeModelCatalog(
  accounts: Array<Pick<PublicAccount, "availableModels">>,
  preferredModelId?: string | null
): ProbeModelCatalogResolution {
  const populated = accounts.filter((acc) => acc.availableModels.length > 0);
  const buildFallback = (preferredMatched = false): ProbeModelCatalogResolution => ({
    models: [
      {
        baseId: "gemini-4-hydrogen",
        name: "Gemini 4 Hydrogen",
        variants: [{ effort: "default", id: "gemini-4-hydrogen" }],
      },
    ],
    defaultBaseId: "gemini-4-hydrogen",
    defaultEffort: "default",
    preferredMatched,
    populatedCount: populated.length,
    usedFallback: true,
  });

  if (populated.length === 0) {
    const pref = preferredModelId?.trim();
    const matchesFallback = Boolean(pref && splitModelEffort({ id: pref, name: pref }).baseId.toLowerCase() === "gemini-4-hydrogen");
    return buildFallback(matchesFallback);
  }

  type AccountModelMap = Map<
    string,
    { baseId: string; name: string; variants: Map<ProbeEffortLevel, string> }
  >;
  const perAccount: AccountModelMap[] = populated.map((acc) => {
    const map: AccountModelMap = new Map();
    for (const model of acc.availableModels) {
      const { baseId, baseName, effort, variantId } = splitModelEffort(model);
      if (!baseId || !variantId) continue;
      const key = baseId.toLowerCase();
      let entry = map.get(key);
      if (!entry) {
        entry = { baseId, name: baseName, variants: new Map() };
        map.set(key, entry);
      }
      if (!entry.variants.has(effort)) {
        entry.variants.set(effort, variantId);
      }
    }
    return map;
  });

  const first = perAccount[0];
  if (!first) {
    return buildFallback(false);
  }
  const commonModels: ProbeModelOption[] = [];
  for (const [key, entry] of first.entries()) {
    if (!perAccount.every((map) => map.has(key))) continue;
    const sharedVariants: ProbeModelVariant[] = EFFORT_PRIORITY.filter((effort) =>
      perAccount.every((map) => map.get(key)?.variants.has(effort))
    ).map((effort) => ({
      effort,
      id: entry.variants.get(effort) ?? entry.baseId,
    }));
    commonModels.push({
      baseId: entry.baseId,
      name: entry.name,
      variants:
        sharedVariants.length > 0
          ? sharedVariants
          : [{ effort: "default", id: entry.baseId }],
    });
  }

  commonModels.sort((a, b) => {
    const [ta, la, sa] = rankProbeBaseModel(a.baseId);
    const [tb, lb, sb] = rankProbeBaseModel(b.baseId);
    return ta - tb || la - lb || sa.localeCompare(sb);
  });

  const firstCommon = commonModels[0];
  if (!firstCommon) {
    return buildFallback(false);
  }

  const pref = preferredModelId?.trim();
  if (pref) {
    const prefLower = pref.toLowerCase();
    const { baseId: prefBaseId, effort: prefEffort } = splitModelEffort({
      id: pref,
      name: pref,
    });
    const prefBaseLower = prefBaseId.toLowerCase();
    const matched = commonModels.find(
      (opt) =>
        opt.baseId.toLowerCase() === prefBaseLower ||
        opt.variants.some((v) => v.id.toLowerCase() === prefLower)
    );
    if (matched) {
      const exactVariant = matched.variants.find(
        (v) => v.id.toLowerCase() === prefLower || v.effort === prefEffort
      );
      return {
        models: commonModels,
        defaultBaseId: matched.baseId,
        defaultEffort: exactVariant
          ? exactVariant.effort
          : (matched.variants[0]?.effort ?? "default"),
        preferredMatched: true,
        populatedCount: populated.length,
        usedFallback: false,
      };
    }
  }

  return {
    models: commonModels,
    defaultBaseId: firstCommon.baseId,
    defaultEffort: firstCommon.variants[0]?.effort ?? "default",
    preferredMatched: false,
    populatedCount: populated.length,
    usedFallback: false,
  };
}

export function formatHealthBadge(
  status: AccountHealthStatus,
  messages?: Messages["health"]
): {
  label: string;
  variant: "success" | "destructive" | "warning" | "secondary" | "outline";
  dotClass: string;
} {
  const m = messages ?? {
    healthy: "正常",
    tos_violation: "403 TOS",
    validation_required: "需验证",
    auth_expired: "凭据失效",
    rate_limited: "限流 429",
    proxy_error: "代理异常",
    disabled: "已停用",
    error: "异常",
    unchecked: "未检测",
  };

  switch (status) {
    case "healthy":
      return { label: m.healthy, variant: "success", dotClass: "bg-status-success" };
    case "tos_violation":
      return { label: m.tos_violation, variant: "destructive", dotClass: "bg-status-danger" };
    case "validation_required":
      return { label: m.validation_required, variant: "warning", dotClass: "bg-status-warning" };
    case "auth_expired":
      return { label: m.auth_expired, variant: "warning", dotClass: "bg-status-warning" };
    case "rate_limited":
      return { label: m.rate_limited, variant: "warning", dotClass: "bg-status-warning" };
    case "proxy_error":
      return { label: m.proxy_error, variant: "warning", dotClass: "bg-status-warning" };
    case "disabled":
      return { label: m.disabled, variant: "secondary", dotClass: "bg-muted-foreground" };
    case "error":
      return { label: m.error, variant: "destructive", dotClass: "bg-status-danger" };
    default:
      return { label: m.unchecked, variant: "outline", dotClass: "bg-muted-foreground/60" };
  }
}

export function formatProxySummary(
  account: PublicAccount,
  globalProxyUrl: string,
  t: Messages
): { modeLabel: string; address: string; isDirect: boolean; isSpecial: boolean } {
  const cleanGlobal = globalProxyUrl.trim() ? maskUrlCredentials(globalProxyUrl.trim()) : "";
  if (account.proxy.mode === "direct") {
    return {
      modeLabel: t.proxyMode.direct,
      address: "",
      isDirect: true,
      isSpecial: Boolean(cleanGlobal),
    };
  }
  if (account.proxy.mode === "custom") {
    if (account.proxy.proxyUrl) {
      const addr = maskUrlCredentials(account.proxy.proxyUrl);
      const isSpecial = addr.toLowerCase() !== cleanGlobal.toLowerCase();
      return {
        modeLabel: isSpecial ? t.proxyMode.custom : t.proxyMode.inherit,
        address: addr,
        isDirect: false,
        isSpecial,
      };
    }
    return {
      modeLabel: t.proxyMode.direct,
      address: "",
      isDirect: true,
      isSpecial: Boolean(cleanGlobal),
    };
  }
  if (cleanGlobal) {
    return {
      modeLabel: t.proxyMode.inherit,
      address: cleanGlobal,
      isDirect: false,
      isSpecial: false,
    };
  }
  return { modeLabel: t.proxyMode.direct, address: "", isDirect: true, isSpecial: false };
}

export function maskUrlCredentials(raw: string): string {
  try {
    const u = new URL(raw);
    if (u.username || u.password) {
      u.username = "***";
      u.password = "***";
    }
    return u.toString().replace(/\/$/, "");
  } catch {
    return raw.replace(/:\/\/[^\s/?#]*@/g, "://***:***@");
  }
}

export function quotaBarColor(remainingPercent: number): string {
  if (remainingPercent < 10) return "bg-status-danger";
  if (remainingPercent < 25) return "bg-status-warning";
  return "bg-foreground";
}

/** Smooth monotonic opacity curve for quota progress bar fill (0% -> 0.36, 100% -> 1.0). */
export function quotaBarOpacity(remainingPercent: number): number {
  const clamped = Math.max(0, Math.min(100, remainingPercent));
  const p = clamped / 100;
  const eased = 0.35 * p + 0.65 * Math.pow(p, 0.72);
  return Number((0.36 + 0.64 * eased).toFixed(3));
}

/** Smooth monotonic opacity curve for quota percentage label (0% -> 0.46, 100% -> 1.0). */
export function quotaTextOpacity(remainingPercent: number): number {
  const clamped = Math.max(0, Math.min(100, remainingPercent));
  const p = clamped / 100;
  const eased = 0.35 * p + 0.65 * Math.pow(p, 0.75);
  return Number((0.46 + 0.54 * eased).toFixed(3));
}

const EPOCH_SENTINEL_MS = 86_400_000;

/**
 * Parse an official reset timestamp, returning null for empty, invalid, or
 * Protobuf zero-timestamp placeholders (e.g. "1970-01-01T00:00:00Z").
 */
export function parseResetTimestampMs(iso?: string | null): number | null {
  if (!iso) return null;
  const target = Date.parse(iso);
  if (Number.isNaN(target) || target <= EPOCH_SENTINEL_MS) return null;
  return target;
}

export function formatRelativeReset(
  iso?: string | null,
  locale: Locale = "zh-CN",
  nowMs: number = Date.now()
): string {
  const target = parseResetTimestampMs(iso);
  if (target === null) return locale === "zh-CN" ? "未开始计时" : "Not started";
  const diffMs = target - nowMs;
  if (diffMs <= 0) return locale === "zh-CN" ? "0分钟" : "0m";
  const totalMins = Math.floor(diffMs / 60000);
  if (totalMins <= 0) return locale === "zh-CN" ? "<1分钟" : "<1m";
  const days = Math.floor(totalMins / (60 * 24));
  const hours = Math.floor((totalMins % (60 * 24)) / 60);
  const mins = totalMins % 60;
  if (locale === "en-US") {
    if (days > 0) return hours > 0 ? `${days}d ${hours}h` : `${days}d`;
    if (hours > 0) return mins > 0 ? `${hours}h ${mins}m` : `${hours}h`;
    return `${mins}m`;
  }
  if (days > 0) return hours > 0 ? `${days}天${hours}小时` : `${days}天`;
  if (hours > 0) return mins > 0 ? `${hours}小时${mins}分` : `${hours}小时`;
  return `${mins}分钟`;
}

/** Strict numeric reset countdown for inline quota bar headers (e.g. "4h32m", "3d5h", "45m", "<1m", "0m"). */
export function formatCompactReset(
  iso?: string | null,
  _locale: Locale = "zh-CN",
  nowMs: number = Date.now()
): string | null {
  const target = parseResetTimestampMs(iso);
  if (target === null) return null;
  const diffMs = target - nowMs;
  if (diffMs <= 0) return "0m";
  const totalMins = Math.floor(diffMs / 60000);
  if (totalMins <= 0) return "<1m";
  const days = Math.floor(totalMins / (60 * 24));
  const hours = Math.floor((totalMins % (60 * 24)) / 60);
  const mins = totalMins % 60;
  if (days > 0) return hours > 0 ? `${days}d${hours}h` : `${days}d`;
  if (hours > 0) return mins > 0 ? `${hours}h${mins}m` : `${hours}h`;
  return `${mins}m`;
}

export function formatShortTime(iso?: string | null, locale: Locale = "zh-CN"): string {
  if (!iso) return locale === "zh-CN" ? "从未" : "Never";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(locale, {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** Clean display name for an official quota group without hardcoding specific model lists. */
export function formatQuotaGroupName(rawName: string): string {
  const cleaned = rawName
    .replace(/\s+models$/i, "")
    .replace(/\s+and\s+/i, " / ")
    .trim();
  return cleaned || rawName;
}

/** Short localized label for an official quota window (e.g. "5h", "weekly"). */
export function formatQuotaWindowLabel(window: string, locale: Locale = "zh-CN"): string {
  const lower = window.trim().toLowerCase();
  if (lower === "weekly" || lower === "7d" || lower === "week") {
    return locale === "zh-CN" ? "周" : "7d";
  }
  if (lower === "daily" || lower === "24h" || lower === "day") {
    return locale === "zh-CN" ? "日" : "1d";
  }
  return window.trim();
}

/** Order buckets within a quota group so shorter rolling windows (e.g. 5h) appear before longer ones (e.g. weekly). */
export function sortQuotaBuckets(buckets: QuotaBucket[]): QuotaBucket[] {
  const rank = (w: string): number => {
    const lower = w.trim().toLowerCase();
    if (lower.endsWith("m") || lower.endsWith("min")) return 0;
    if (lower === "5h" || lower.endsWith("h")) return 1;
    if (lower === "daily" || lower === "1d" || lower === "24h") return 2;
    if (lower === "weekly" || lower === "7d" || lower === "week") return 3;
    return 4;
  };
  return [...buckets].sort((a, b) => rank(a.window) - rank(b.window));
}

export type T3NameFormat = "compact" | "prefix" | "tier" | "email";
export type T3AccentStrategy = "brand" | "tier" | "match";

const T3_NAME_FORMAT_KEY = "ah-t3-name-format";
const T3_ACCENT_KEY = "ah-t3-default-accent";

export function getSavedT3NameFormat(): T3NameFormat {
  if (typeof window === "undefined") return "prefix";
  const saved = window.localStorage.getItem(T3_NAME_FORMAT_KEY);
  if (saved === "compact" || saved === "prefix" || saved === "tier" || saved === "email") {
    return saved;
  }
  return "prefix";
}

export function saveT3NameFormat(fmt: T3NameFormat): void {
  if (typeof window === "undefined") return;
  window.localStorage.setItem(T3_NAME_FORMAT_KEY, fmt);
}

export function getSavedT3AccentColor(): string | null {
  if (typeof window === "undefined") return null;
  const saved = window.localStorage.getItem(T3_ACCENT_KEY);
  return saved && /^#[0-9a-fA-F]{6}$/.test(saved) ? saved.toUpperCase() : null;
}

export function saveT3AccentColor(color: string): void {
  if (typeof window === "undefined") return;
  if (/^#[0-9a-fA-F]{6}$/.test(color.trim())) {
    window.localStorage.setItem(T3_ACCENT_KEY, color.trim().toUpperCase());
  }
}

export function formatT3DisplayName(account: PublicAccount, format: T3NameFormat): string {
  const emailLocal = account.email.split("@")[0] || account.email;
  const shortName = account.alias?.trim() || account.label?.trim() || emailLocal;
  const tierTag = formatTierBadge(account.tier, "AG").label;

  switch (format) {
    case "compact":
      return shortName;
    case "prefix":
      return `AG · ${shortName}`;
    case "tier":
      return `[${tierTag}] ${shortName}`;
    case "email":
      return account.alias?.trim() ? `${account.alias.trim()} (${account.email})` : account.email;
  }
}

export function canonicalEmailKey(email?: string | null): string {
  const trimmed = (email ?? "").trim().toLowerCase();
  const atIndex = trimmed.lastIndexOf("@");
  if (atIndex <= 0) return trimmed;
  const local = trimmed.slice(0, atIndex);
  const domain = trimmed.slice(atIndex + 1);
  if (domain === "gmail.com" || domain === "googlemail.com") {
    return `${local.replaceAll(".", "")}@gmail.com`;
  }
  return trimmed;
}

export function emailsMatch(a?: string | null, b?: string | null): boolean {
  const ka = canonicalEmailKey(a);
  const kb = canonicalEmailKey(b);
  return ka.length > 0 && ka === kb;
}

export function defaultT3DisplayName(account: PublicAccount): string {
  if (account.t3LiveStatus.displayName) return account.t3LiveStatus.displayName;
  if (account.t3Binding?.displayName) return account.t3Binding.displayName;
  return formatT3DisplayName(account, getSavedT3NameFormat());
}

export function pickUnifiedT3AccentColor(
  account: PublicAccount,
  strategy: T3AccentStrategy,
  existingColors: string[],
  fallbackBrand = "#10B981"
): string {
  if (strategy === "tier") {
    if (account.tier === "pro") return "#6366F1";
    if (account.tier === "free" || account.tier === "jio") return "#10B981";
    return "#0EA5E9";
  }
  if (strategy === "match") {
    const first = existingColors.find((c) => /^#[0-9a-fA-F]{6}$/.test(c));
    if (first) return first.toUpperCase();
  }
  return fallbackBrand;
}
