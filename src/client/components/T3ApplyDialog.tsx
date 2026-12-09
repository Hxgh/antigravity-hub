import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, CheckCircle2, ChevronDown, Loader2, Lock, RefreshCw } from "lucide-react";
import type {
  T3ApplyAccount,
  T3ApplyPlan,
  T3ApplyResult,
  T3ApplySettings,
  T3ApplyStrategy,
} from "@shared/types";
import { applyT3Selection, previewT3Apply, updateAccount, updateSettings } from "../api";
import { interpolate, useI18n } from "../lib/i18n";
import { TargetMark } from "../lib/targets";
import { cn } from "../lib/utils";
import {
  formatCompactReset,
  formatHealthBadge,
  formatQuotaGroupName,
  formatQuotaWindowLabel,
  formatTierBadge,
} from "../lib/format";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "./ui/dialog";
import { Select } from "./ui/input";
import { Notice } from "./ui/notice";

interface T3ApplyDialogProps {
  t3ApplySettings?: T3ApplySettings;
  quotaRunning?: boolean;
  quotaRevision?: number;
  onUpdated?: () => void;
  onClose: () => void;
  onApplied: (result: T3ApplyResult) => void;
}

interface AppliedOutcome {
  result: T3ApplyResult;
  activatedEmails: string[];
  deactivatedCount: number;
}

const DEFAULT_POLICY: T3ApplySettings = {
  limit: 3,
  strategy: "highest_remaining",
  minQuotaPercent: 20,
};

const LIMIT_PRESETS = [1, 2, 3, 5, 8, 10];
const MIN_QUOTA_PRESETS = [0, 10, 20, 30, 50];

function quotaPctClass(pct: number): string {
  if (pct <= 0) return "text-status-danger font-medium";
  if (pct < 25) return "text-status-warning";
  return "text-muted-foreground";
}

export function T3ApplyDialog({
  t3ApplySettings = DEFAULT_POLICY,
  quotaRunning = false,
  quotaRevision = 0,
  onUpdated,
  onClose,
  onApplied,
}: T3ApplyDialogProps) {
  const { locale, t } = useI18n();
  const [plan, setPlan] = useState<T3ApplyPlan | null>(null);
  const [appliedOutcome, setAppliedOutcome] = useState<AppliedOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [revision, setRevision] = useState(0);
  const [applying, setApplying] = useState(false);
  const [updatingAccountId, setUpdatingAccountId] = useState<string | null>(null);
  const [savingPolicy, setSavingPolicy] = useState(false);
  const [policy, setPolicy] = useState<T3ApplySettings>(t3ApplySettings);
  const applyingRef = useRef(false);
  const prevQuotaRunningRef = useRef(quotaRunning);
  const prevQuotaRevisionRef = useRef(quotaRevision);

  useEffect(() => {
    setPolicy(t3ApplySettings);
  }, [t3ApplySettings]);

  const loadPreview = useCallback(() => {
    setRevision((value) => value + 1);
  }, []);

  useEffect(() => {
    const batchJustFinished = prevQuotaRunningRef.current && !quotaRunning;
    const quotaChanged = prevQuotaRevisionRef.current !== quotaRevision;
    prevQuotaRunningRef.current = quotaRunning;
    prevQuotaRevisionRef.current = quotaRevision;
    if ((batchJustFinished || quotaChanged) && !appliedOutcome) {
      loadPreview();
    }
  }, [quotaRunning, quotaRevision, appliedOutcome, loadPreview]);

  useEffect(() => {
    if (appliedOutcome) return;
    let active = true;
    setLoading((prev) => prev || plan === null);
    previewT3Apply()
      .then((preview) => {
        if (active) {
          setPlan(preview);
          setError(null);
        }
      })
      .catch((err) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [revision, appliedOutcome]);

  async function savePolicyUpdate(next: T3ApplySettings) {
    if (savingPolicy || applyingRef.current) return;
    if (!Number.isInteger(next.limit) || next.limit < 1 || next.limit > 20) {
      setError(t.t3Apply.limitInvalid);
      return;
    }
    const minQuota = next.minQuotaPercent ?? 20;
    if (!Number.isInteger(minQuota) || minQuota < 0 || minQuota > 100) {
      setError(t.t3Apply.minQuotaInvalid);
      return;
    }
    setError(null);
    setSavingPolicy(true);
    try {
      const updated = await updateSettings({
        t3Apply: { ...next, minQuotaPercent: minQuota },
      });
      setPolicy(updated.t3Apply);
      onUpdated?.();
      loadPreview();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingPolicy(false);
    }
  }

  async function togglePin(account: T3ApplyAccount, locked: boolean) {
    if (updatingAccountId || applyingRef.current) return;
    setError(null);
    setUpdatingAccountId(account.id);
    try {
      await updateAccount({ id: account.id, t3ApplyLocked: locked });
      onUpdated?.();
      loadPreview();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setUpdatingAccountId(null);
    }
  }

  async function apply() {
    if (!plan || applyingRef.current) return;
    applyingRef.current = true;
    setApplying(true);
    setError(null);
    try {
      const result = await applyT3Selection(plan);
      setAppliedOutcome({
        result,
        activatedEmails: plan.selected.map((acc) => acc.email),
        deactivatedCount: result.removedCount,
      });
      onApplied(result);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      loadPreview();
    } finally {
      applyingRef.current = false;
      setApplying(false);
    }
  }

  const effectiveMinQuota = policy.minQuotaPercent ?? 20;
  const planMinQuota = plan?.minQuotaPercent ?? effectiveMinQuota;

  const limitOptions = useMemo(() => {
    const set = new Set(LIMIT_PRESETS);
    if (policy.limit >= 1 && policy.limit <= 20) set.add(policy.limit);
    return Array.from(set).sort((a, b) => a - b);
  }, [policy.limit]);

  const minQuotaOptions = useMemo(() => {
    const set = new Set(MIN_QUOTA_PRESETS);
    if (effectiveMinQuota >= 0 && effectiveMinQuota <= 100) set.add(effectiveMinQuota);
    return Array.from(set).sort((a, b) => a - b);
  }, [effectiveMinQuota]);

  const busy = applying || savingPolicy || updatingAccountId !== null;
  const changes = Boolean(plan && (plan.enable.length > 0 || plan.remove.length > 0));
  const newEntries = new Set(plan?.enable.map(({ id }) => id));
  const activeIds = new Set(plan?.selected.map(({ id }) => id));
  const activeToDeactivate = plan?.remove.filter((acc) => acc.currentlyEnabled) ?? [];
  const pausedToCleanup = plan?.remove.filter((acc) => !acc.currentlyEnabled) ?? [];
  const unlinkedLocked = plan?.locked.filter((acc) => !activeIds.has(acc.id)) ?? [];
  const standby = plan?.standby ?? [];
  const staleResetCount = useMemo(() => {
    if (!plan) return 0;
    const seen = new Set<string>();
    let count = 0;
    for (const acc of [...plan.selected, ...plan.remove, ...standby]) {
      if (seen.has(acc.id)) continue;
      seen.add(acc.id);
      if (
        !acc.t3ApplyLocked &&
        acc.quotaStaleReset &&
        acc.unavailableReason !== "disabled" &&
        acc.unavailableReason !== "missing_rt" &&
        acc.unavailableReason !== "health_issue" &&
        acc.unavailableReason !== "quota_error"
      ) {
        count += 1;
      }
    }
    return count;
  }, [plan, standby]);
  const hasFallbackLowOrPartial = Boolean(
    plan &&
      planMinQuota > 0 &&
      plan.selected.some(
        (acc) =>
          !acc.t3ApplyLocked &&
          (acc.quotaBand === "low" || acc.quotaBand === "partial")
      )
  );
  const moreAccounts = useMemo(() => {
    const seen = new Set<string>();
    const combined: Array<{ acc: T3ApplyAccount; kind: "paused" | "standby" | "locked" }> = [];
    for (const acc of standby) {
      if (seen.has(acc.id)) continue;
      seen.add(acc.id);
      combined.push({ acc, kind: "standby" });
    }
    for (const acc of pausedToCleanup) {
      if (seen.has(acc.id)) continue;
      seen.add(acc.id);
      combined.push({ acc, kind: "paused" });
    }
    for (const acc of unlinkedLocked) {
      if (seen.has(acc.id)) continue;
      seen.add(acc.id);
      combined.push({ acc, kind: "locked" });
    }
    return combined;
  }, [standby, pausedToCleanup, unlinkedLocked]);

  function renderQuotaSummary(acc: T3ApplyAccount) {
    const buckets = acc.quotaBuckets ?? [];
    if (buckets.length === 0) {
      return <span className="text-[10.5px] text-muted-foreground/75">{t.t3Apply.quotaUnchecked}</span>;
    }

    const byGroup = new Map<string, typeof buckets>();
    for (const b of buckets) {
      const list = byGroup.get(b.groupName) ?? [];
      list.push(b);
      byGroup.set(b.groupName, list);
    }

    return (
      <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[10.5px] font-mono tabular-nums">
        {Array.from(byGroup.entries()).map(([groupName, items]) => {
          const shortGroup = byGroup.size > 1 ? `${formatQuotaGroupName(groupName)} ` : "";
          return (
            <span key={groupName} className="inline-flex flex-wrap items-center gap-1.5">
              {shortGroup && (
                <span className="font-sans text-[10px] text-muted-foreground">{shortGroup}</span>
              )}
              {items.map((bucket, idx) => {
                const resetCompact = formatCompactReset(bucket.resetTime, locale);
                return (
                  <span
                    key={`${bucket.window}-${idx}`}
                    className={cn("inline-flex items-center gap-0.5", quotaPctClass(bucket.remainingPercent))}
                  >
                    <span>
                      {formatQuotaWindowLabel(bucket.window, locale)} {bucket.remainingPercent.toFixed(0)}%
                    </span>
                    {resetCompact && (
                      <span className="text-[9.5px] text-muted-foreground/70">·{resetCompact}</span>
                    )}
                  </span>
                );
              })}
            </span>
          );
        })}
      </div>
    );
  }

  function renderUnavailableBadge(acc: T3ApplyAccount) {
    if (acc.unavailableReason === "disabled") {
      return (
        <Badge variant="secondary" className="h-[18px] px-1.5 text-[10px]">
          {t.t3Apply.badgeDisabled}
        </Badge>
      );
    }
    if (acc.unavailableReason === "missing_rt") {
      return (
        <Badge variant="warning" className="h-[18px] px-1.5 text-[10px]">
          {t.t3Apply.badgeMissingRt}
        </Badge>
      );
    }
    if (acc.unavailableReason === "health_issue" && acc.healthStatus) {
      const badge = formatHealthBadge(acc.healthStatus);
      return (
        <Badge variant={badge.variant} className="h-[18px] px-1.5 text-[10px]">
          {t.health[acc.healthStatus]}
        </Badge>
      );
    }
    if (acc.unavailableReason === "quota_error") {
      return (
        <Badge variant="warning" className="h-[18px] px-1.5 text-[10px]">
          {t.t3Apply.badgeQuotaError}
        </Badge>
      );
    }
    if (acc.unavailableReason === "exhausted") {
      return (
        <Badge variant={acc.quotaStaleReset ? "warning" : "destructive"} className="h-[18px] px-1.5 text-[10px]">
          {acc.quotaStaleReset ? t.t3Apply.badgeResetDue : t.t3Apply.badgeExhausted}
        </Badge>
      );
    }
    if (acc.quotaBand === "low" && planMinQuota > 0) {
      return (
        <Badge variant="warning" className="h-[18px] px-1.5 text-[10px]">
          {interpolate(t.t3Apply.badgeLowQuota, { percent: planMinQuota })}
        </Badge>
      );
    }
    if (acc.quotaBand === "partial") {
      return (
        <Badge variant="warning" className="h-[18px] px-1.5 text-[10px]">
          {t.t3Apply.badgePartialQuota}
        </Badge>
      );
    }
    if (acc.quotaStaleReset) {
      return (
        <Badge variant="outline" className="h-[18px] px-1.5 text-[10px]">
          {t.t3Apply.badgeResetDue}
        </Badge>
      );
    }
    return null;
  }

  function renderAccountRow(
    acc: T3ApplyAccount,
    indexBadge: number | null,
    mode: "selected" | "remove" | "paused" | "locked" | "standby"
  ) {
    const isUpdating = updatingAccountId === acc.id;
    const tierBadge =
      acc.tier && acc.tier !== "unknown"
        ? formatTierBadge(acc.tier, t.modals.accountTierUnknown)
        : null;
    const isPinned = Boolean(acc.t3ApplyLocked);
    const pinTooltip = isPinned
      ? t.t3Apply.unpinTooltip
      : acc.currentlyEnabled
        ? t.t3Apply.pinKeepTooltip
        : t.t3Apply.pinSkipTooltip;

    let stateLabel: string | null = null;
    let stateToneClass = "text-muted-foreground";
    if (mode === "selected") {
      if (acc.currentlyEnabled) {
        stateLabel = t.t3Apply.badgeKeepActive;
      } else if (acc.currentlyLinked) {
        stateLabel = `↺ ${t.t3Apply.badgeResume}`;
        stateToneClass = "font-medium text-status-success";
      } else if (newEntries.has(acc.id)) {
        stateLabel = `+ ${t.t3Apply.newEntry}`;
        stateToneClass = "font-medium text-status-success";
      }
    } else if (mode === "paused") {
      stateLabel = t.t3Apply.badgePausedOld;
    }

    const metaOffsetClass = indexBadge !== null ? "pl-5" : undefined;
    const unavailableBadge = renderUnavailableBadge(acc);
    const hasMetaRow = Boolean(stateLabel || unavailableBadge || acc.isCliDefault);
    const quotaNode = renderQuotaSummary(acc);

    const lockButton = isPinned ? (
      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={busy}
        title={pinTooltip}
        aria-label={pinTooltip}
        onClick={() => void togglePin(acc, false)}
        className="h-6 shrink-0 gap-1 px-2 text-[10.5px]"
      >
        {isUpdating ? (
          <Loader2 aria-hidden="true" className="h-3 w-3 motion-safe:animate-spin" />
        ) : (
          <Lock aria-hidden="true" className="h-3 w-3" />
        )}
        <span>{t.t3Apply.badgePinned}</span>
      </Button>
    ) : (
      <Button
        type="button"
        variant="ghost"
        size="sm"
        disabled={busy}
        title={pinTooltip}
        aria-label={pinTooltip}
        onClick={() => void togglePin(acc, true)}
        className="h-6 w-6 shrink-0 p-0 text-muted-foreground/75 hover:text-foreground"
      >
        {isUpdating ? (
          <Loader2 aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />
        ) : (
          <Lock aria-hidden="true" className="h-3.5 w-3.5" />
        )}
      </Button>
    );

    return (
      <li
        key={acc.id}
        className="space-y-1.5 rounded-md border bg-surface-subtle/50 px-2.5 py-2"
      >
        {/* Row 1: Single-line identity + tier badge + pinned lock action */}
        <div className="flex min-w-0 items-center justify-between gap-2">
          <div className="flex min-w-0 flex-1 items-center gap-1.5">
            {indexBadge !== null && (
              <span className="w-3.5 shrink-0 font-mono text-[11px] text-muted-foreground tabular-nums">
                {indexBadge}.
              </span>
            )}
            <span
              title={acc.email}
              className="min-w-0 truncate font-mono text-xs font-medium text-foreground"
            >
              {acc.email}
            </span>
            {tierBadge && (
              <Badge variant={tierBadge.variant} className="h-[18px] shrink-0 px-1.5 text-[10px]">
                {tierBadge.label}
              </Badge>
            )}
          </div>
          {lockButton}
        </div>

        {/* Row 2: Read-only status/diff text & warnings aligned cleanly under email (no fake button pills) */}
        {hasMetaRow && (
          <div className={cn("flex flex-wrap items-center gap-x-2 gap-y-1", metaOffsetClass)}>
            {stateLabel && (
              <span className={cn("text-[11px]", stateToneClass)}>
                {stateLabel}
              </span>
            )}
            {unavailableBadge}
            {acc.isCliDefault && (
              <Badge variant="outline" className="h-[18px] shrink-0 px-1.5 text-[10px]">
                {t.t3Apply.badgeCliDefault}
              </Badge>
            )}
          </div>
        )}

        {/* Row 3: Quota summary sharing the exact same left axis */}
        {quotaNode && <div className={metaOffsetClass}>{quotaNode}</div>}
      </li>
    );
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent className="max-w-[580px] max-h-[min(680px,88dvh)]" busy={busy}>
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <TargetMark targetId="t3" />
            {appliedOutcome ? t.t3Apply.appliedTitle : t.t3Apply.title}
          </DialogTitle>
        </DialogHeader>

        <DialogBody className="space-y-3.5">
          {appliedOutcome ? (
            <div className="space-y-3">
              <Notice>
                <div className="flex items-start gap-2.5">
                  <CheckCircle2
                    aria-hidden="true"
                    className="mt-0.5 h-4 w-4 shrink-0 text-status-success"
                  />
                  <div className="min-w-0 space-y-1.5">
                    <p className="font-medium text-foreground">
                      {appliedOutcome.deactivatedCount > 0
                        ? interpolate(t.t3Apply.appliedSummary, {
                            enabled: appliedOutcome.result.enabledCount,
                            removed: appliedOutcome.deactivatedCount,
                          })
                        : interpolate(t.t3Apply.appliedActiveOnlySummary, {
                            enabled: appliedOutcome.result.enabledCount,
                          })}
                    </p>
                    {appliedOutcome.activatedEmails.length > 0 && (
                      <div className="flex flex-wrap gap-1.5">
                        {appliedOutcome.activatedEmails.map((mail) => (
                          <span
                            key={mail}
                            className="rounded border border-border/80 bg-background/80 px-1.5 py-0.5 font-mono text-[11px] text-foreground"
                          >
                            {mail}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
              </Notice>

              <div className="space-y-2.5 rounded-lg border bg-surface-subtle/40 px-3.5 py-3">
                <h4 className="text-xs font-medium text-foreground">{t.t3Apply.appliedNextStepsTitle}</h4>
                <div className="flex flex-wrap items-center gap-1.5 text-xs">
                  <span className="inline-flex items-center gap-1.5 rounded-md border border-border/80 bg-background px-2.5 py-1 font-medium text-foreground">
                    <span className="font-mono text-[10.5px] text-muted-foreground">1</span>
                    {t.t3Apply.appliedFlowStep1}
                  </span>
                  <ArrowRight aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-muted-foreground/70" />
                  <span className="inline-flex items-center gap-1.5 rounded-md border border-border/80 bg-background px-2.5 py-1 font-medium text-foreground">
                    <span className="font-mono text-[10.5px] text-muted-foreground">2</span>
                    {t.t3Apply.appliedFlowStep2}
                  </span>
                  <ArrowRight aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-muted-foreground/70" />
                  <span className="inline-flex items-center gap-1.5 rounded-md border border-border/80 bg-background px-2.5 py-1 font-medium text-foreground">
                    <RefreshCw aria-hidden="true" className="h-3 w-3 shrink-0 text-foreground/80" />
                    {t.t3Apply.appliedFlowStep3}
                  </span>
                </div>
                <p className="text-[11px] leading-relaxed text-muted-foreground">{t.t3Apply.appliedStepHint}</p>
              </div>
            </div>
          ) : (
            <>
              {/* Compact inline policy selectors cleanly kept on one strip */}
              <div className="flex flex-wrap items-center gap-1.5 rounded-lg border bg-surface-subtle/40 px-2.5 py-2">
                <Select
                  aria-label={t.t3Apply.limitSelectAria}
                  value={String(policy.limit)}
                  disabled={busy}
                  onChange={(e) =>
                    void savePolicyUpdate({
                      ...policy,
                      limit: Number(e.target.value),
                    })
                  }
                  className="h-7 w-auto min-w-[4.25rem] max-w-full pr-7 pl-2 text-[11px] tabular-nums"
                >
                  {limitOptions.map((n) => (
                    <option key={n} value={n}>
                      {interpolate(t.t3Apply.presetCount, { count: n })}
                    </option>
                  ))}
                </Select>

                <Select
                  aria-label={t.t3Apply.strategy}
                  value={policy.strategy}
                  disabled={busy}
                  onChange={(e) =>
                    void savePolicyUpdate({
                      ...policy,
                      strategy: e.target.value as T3ApplyStrategy,
                    })
                  }
                  className="h-7 w-auto min-w-[7.5rem] max-w-full pr-7 pl-2 text-[11px] sm:min-w-[8.5rem]"
                >
                  {(Object.keys(t.t3Apply.strategies) as T3ApplyStrategy[]).map((strat) => (
                    <option key={strat} value={strat}>
                      {t.t3Apply.strategies[strat]}
                    </option>
                  ))}
                </Select>

                <Select
                  aria-label={t.t3Apply.minQuotaSelectAria}
                  value={String(effectiveMinQuota)}
                  disabled={busy}
                  onChange={(e) =>
                    void savePolicyUpdate({
                      ...policy,
                      minQuotaPercent: Number(e.target.value),
                    })
                  }
                  className="h-7 w-auto min-w-[6.75rem] max-w-full pr-7 pl-2 text-[11px] tabular-nums"
                >
                  {minQuotaOptions.map((pct) => (
                    <option key={pct} value={pct}>
                      {pct === 0
                        ? t.t3Apply.minQuotaAny
                        : interpolate(t.t3Apply.minQuotaOption, { percent: pct })}
                    </option>
                  ))}
                </Select>
              </div>

              {quotaRunning && (
                <Notice variant="info">{t.t3Apply.blockedWhileRefreshing}</Notice>
              )}

              {loading && !plan && (
                <p role="status" className="text-muted-foreground">
                  {t.loading}
                </p>
              )}
              {error && (
                <Notice role="alert" variant="error" className="wrap-anywhere">
                  {error}
                </Notice>
              )}

              {plan && (
                <>
                  {staleResetCount > 0 && (
                    <Notice variant="info">
                      {interpolate(t.t3Apply.staleResetNotice, { count: staleResetCount })}
                    </Notice>
                  )}

                  {plan.selected.length > 0 && (
                    <section className="space-y-1.5">
                      <div className="flex items-center justify-between gap-2">
                        <h4 className="text-xs font-medium text-foreground">{t.t3Apply.selected}</h4>
                        <span className="font-mono text-[11px] text-muted-foreground tabular-nums">
                          {plan.selected.length}
                        </span>
                      </div>
                      <ol className="space-y-1.5">
                        {plan.selected.map((acc, index) => renderAccountRow(acc, index + 1, "selected"))}
                      </ol>
                      {hasFallbackLowOrPartial && (
                        <p className="text-[11px] leading-relaxed text-muted-foreground">
                          {interpolate(t.t3Apply.lowFallbackNotice, { percent: planMinQuota })}
                        </p>
                      )}
                    </section>
                  )}

                  {activeToDeactivate.length > 0 && (
                    <section className="space-y-1.5">
                      <div className="flex items-center justify-between gap-2">
                        <h4 className="text-xs font-medium text-foreground">
                          {t.t3Apply.remove}
                        </h4>
                        <span className="font-mono text-[11px] text-muted-foreground tabular-nums">
                          {activeToDeactivate.length}
                        </span>
                      </div>
                      <ul className="space-y-1.5">
                        {activeToDeactivate.map((acc) => renderAccountRow(acc, null, "remove"))}
                      </ul>
                      <p className="text-[11px] leading-relaxed text-muted-foreground">
                        {t.t3Apply.removeHint}
                      </p>
                    </section>
                  )}

                  {pausedToCleanup.length > 0 && (
                    <p className="text-[11px] leading-relaxed text-muted-foreground">
                      {interpolate(t.t3Apply.removePausedNote, { count: pausedToCleanup.length })}
                    </p>
                  )}

                  {moreAccounts.length > 0 && (
                    <details className="group rounded-md border bg-surface-subtle/30">
                      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-3 py-2 text-xs font-medium text-muted-foreground hover:text-foreground [&::-webkit-details-marker]:hidden">
                        <span>{interpolate(t.t3Apply.standbyHeading, { count: moreAccounts.length })}</span>
                        <ChevronDown
                          aria-hidden="true"
                          className="size-3.5 shrink-0 transition-transform group-open:rotate-180"
                        />
                      </summary>
                      <ul className="space-y-1.5 border-t p-2.5">
                        {moreAccounts.map(({ acc, kind }) => renderAccountRow(acc, null, kind))}
                      </ul>
                    </details>
                  )}

                  {!changes && (
                    <Notice>
                      {plan.selected.length > 0 ? t.t3Apply.unchanged : t.t3Apply.noEligible}
                    </Notice>
                  )}
                </>
              )}
            </>
          )}
        </DialogBody>

        <DialogFooter>
          {appliedOutcome ? (
            <Button type="button" variant="brand" onClick={onClose}>
              {t.t3Apply.appliedDone}
            </Button>
          ) : (
            <>
              <Button type="button" variant="outline" disabled={busy} onClick={onClose}>
                {t.close}
              </Button>
              {error && (
                <Button
                  type="button"
                  variant="outline"
                  disabled={busy}
                  onClick={() => {
                    setError(null);
                    setLoading(true);
                    loadPreview();
                  }}
                >
                  {t.retry}
                </Button>
              )}
              {plan && changes && (
                <Button
                  type="button"
                  variant="brand"
                  disabled={busy}
                  onClick={() => void apply()}
                >
                  {applying && <Loader2 aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />}
                  {t.t3Apply.apply}
                </Button>
              )}
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
