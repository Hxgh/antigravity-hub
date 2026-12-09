import type { ProbeAccountProgressStatus, ProbeJobSnapshot, PublicAccount } from "@shared/types";
import type { QuotaRefreshStatus } from "../components/AccountCard";
import { interpolate, type Messages } from "./i18n";

const QUOTA_STATUS_RANK: Record<QuotaRefreshStatus, number> = {
  queued: 0,
  usage: 1,
  models: 2,
  done: 3,
  error: 3,
  incomplete: 3,
};

const PROBE_STATUS_RANK: Record<ProbeAccountProgressStatus, number> = {
  queued: 0,
  probing: 1,
  done: 2,
  error: 2,
};

/** Merge incoming job statuses without reverting an account that already advanced via SSE. */
export function mergeQuotaStatuses(
  prev: Partial<Record<string, QuotaRefreshStatus>>,
  incoming: Partial<Record<string, QuotaRefreshStatus>>
): Partial<Record<string, QuotaRefreshStatus>> {
  const next: Partial<Record<string, QuotaRefreshStatus>> = { ...incoming };
  for (const [id, prevStatus] of Object.entries(prev)) {
    if (!prevStatus) continue;
    const nextStatus = next[id];
    if (!nextStatus || QUOTA_STATUS_RANK[prevStatus] > QUOTA_STATUS_RANK[nextStatus]) {
      next[id] = prevStatus;
    }
  }
  return next;
}

/** Merge incoming probe statuses without reverting an account that already advanced via SSE. */
export function mergeProbeStatuses(
  prev: Record<string, ProbeAccountProgressStatus>,
  incoming: Record<string, ProbeAccountProgressStatus>
): Record<string, ProbeAccountProgressStatus> {
  const next: Record<string, ProbeAccountProgressStatus> = { ...incoming };
  for (const [id, prevStatus] of Object.entries(prev)) {
    const nextStatus = next[id];
    if (!nextStatus || PROBE_STATUS_RANK[prevStatus] > PROBE_STATUS_RANK[nextStatus]) {
      next[id] = prevStatus;
    }
  }
  return next;
}

export interface BatchBannerDisplay {
  label: string;
  detail?: string;
  detailSuffix?: string;
  detailTitle?: string;
  srText: string;
}

function isQuotaFinished(status?: QuotaRefreshStatus): boolean {
  return status === "done" || status === "error" || status === "incomplete";
}

function isQuotaActive(status?: QuotaRefreshStatus): status is "usage" | "models" {
  return status === "usage" || status === "models";
}

/**
 * Derive the quota progress banner from the exact same `quotaStatuses` map rendered on cards/rows
 * so completed counts and concurrent active accounts never disagree with the main list.
 */
export function summarizeQuotaProgress(params: {
  accounts: readonly PublicAccount[];
  statuses: Partial<Record<string, QuotaRefreshStatus>>;
  total: number;
  fallbackCurrent: number;
  fallbackAccount?: PublicAccount;
  fallbackPhase?: "usage" | "models";
  messages: Messages;
}): BatchBannerDisplay {
  const { accounts, statuses, total, fallbackCurrent, fallbackAccount, fallbackPhase, messages: t } =
    params;
  const entries = Object.entries(statuses);
  const doneFromStatuses = entries.filter(([, status]) => isQuotaFinished(status)).length;
  const effectiveTotal = Math.max(total, entries.length);
  const current =
    entries.length > 0
      ? Math.min(doneFromStatuses, effectiveTotal)
      : Math.min(fallbackCurrent, effectiveTotal);

  const activeAccounts = accounts.filter((acc) => isQuotaActive(statuses[acc.id]));
  const activeEmails = activeAccounts.map((acc) => acc.email);

  if (activeAccounts.length === 1) {
    const active = activeAccounts[0]!;
    const phase = statuses[active.id] as "usage" | "models";
    const phaseText = t.quotaRefresh[phase];
    return {
      label: interpolate(t.batchQuotaActive, {
        current,
        total: effectiveTotal,
        phase: phaseText,
      }),
      detail: active.email,
      detailTitle: active.email,
      srText: interpolate(t.batchProgress, {
        current,
        total: effectiveTotal,
        phase: phaseText,
        email: active.email,
      }),
    };
  }

  if (activeAccounts.length > 1) {
    const label = interpolate(t.batchQuotaConcurrent, {
      current,
      total: effectiveTotal,
      active: activeAccounts.length,
    });
    const detail = activeAccounts[0]!.email;
    const detailSuffix = interpolate(t.batchConcurrentSuffix, {
      count: activeAccounts.length,
    });
    const detailTitle = activeEmails.join(", ");
    return {
      label,
      detail,
      detailSuffix,
      detailTitle,
      srText: `${label} · ${detailTitle}`,
    };
  }

  if (entries.length === 0 && fallbackAccount && fallbackPhase) {
    const phaseText = t.quotaRefresh[fallbackPhase];
    return {
      label: interpolate(t.batchQuotaActive, {
        current,
        total: effectiveTotal,
        phase: phaseText,
      }),
      detail: fallbackAccount.email,
      detailTitle: fallbackAccount.email,
      srText: interpolate(t.batchProgress, {
        current,
        total: effectiveTotal,
        phase: phaseText,
        email: fallbackAccount.email,
      }),
    };
  }

  const label = interpolate(t.batchProgressCompleted, {
    current,
    total: effectiveTotal,
  });
  return { label, srText: label };
}

/**
 * Derive the batch probe progress banner from `probeJob.statuses` so completed counts
 * and concurrent active accounts match the busy state shown on cards/rows.
 */
export function summarizeProbeProgress(params: {
  accounts: readonly PublicAccount[];
  probeJob: ProbeJobSnapshot;
  messages: Messages;
}): BatchBannerDisplay {
  const { accounts, probeJob, messages: t } = params;
  const entries = Object.entries(probeJob.statuses);
  const doneFromStatuses = entries.filter(
    ([, status]) => status === "done" || status === "error"
  ).length;
  const total = Math.max(probeJob.total, entries.length);
  const current =
    entries.length > 0 ? Math.min(doneFromStatuses, total) : Math.min(probeJob.current, total);

  const activeAccounts = accounts.filter((acc) => probeJob.statuses[acc.id] === "probing");
  const activeEmails = activeAccounts.map((acc) => acc.email);

  if (activeAccounts.length === 1) {
    const active = activeAccounts[0]!;
    return {
      label: interpolate(t.batchProbeActive, {
        current,
        total,
        model: probeJob.model,
      }),
      detail: active.email,
      detailTitle: active.email,
      srText: interpolate(t.batchProbeProgress, {
        current,
        total,
        model: probeJob.model,
        email: active.email,
      }),
    };
  }

  if (activeAccounts.length > 1) {
    const label = interpolate(t.batchProbeConcurrent, {
      current,
      total,
      active: activeAccounts.length,
      model: probeJob.model,
    });
    const detail = activeAccounts[0]!.email;
    const detailSuffix = interpolate(t.batchConcurrentSuffix, {
      count: activeAccounts.length,
    });
    const detailTitle = activeEmails.join(", ");
    return {
      label,
      detail,
      detailSuffix,
      detailTitle,
      srText: `${label} · ${detailTitle}`,
    };
  }

  const label = interpolate(t.batchProbeCompleted, {
    current,
    total,
    model: probeJob.model,
  });
  return { label, srText: label };
}
