import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  Activity,
  ArrowDown,
  ArrowDownWideNarrow,
  ArrowUp,
  ArrowUpDown,
  ArrowUpNarrowWide,
  CheckSquare,
  Download,
  Ellipsis,
  Loader2,
  ListFilter,
  PauseCircle,
  RotateCcw,
  Trash2,
} from "lucide-react";
import type {
  AuthStatusResult,
  DashboardSnapshot,
  HubEvent,
  OfficialLoginCompleteResult,
  ProbeAccountProgressStatus,
  ProbeJobSnapshot,
  PublicAccount,
  QuotaJobScope,
  QuotaJobSnapshot,
} from "@shared/types";
import {
  WEB_UNAUTHORIZED_EVENT,
  batchAccountAction,
  clearWebPairingTicket,
  deleteAccount,
  getAppVersion,
  getAuthStatus,
  getDashboard,
  getProbeBatchStatus,
  getQuotaRefreshStatus,
  isTauriRuntime,
  probeAccountManual,
  refreshSingleQuota,
  removeFromT3,
  restoreWebAuth,
  setAccountAsCliDefault,
  startProbeBatch,
  startQuotaRefresh,
  subscribeHubEvents,
  toggleT3Enabled,
  updateAccount,
} from "./api";
import {
  AccountCard,
  AccountGridCard,
  isIssueHealthStatus,
  type AccountItemProps,
  type QuotaRefreshStatus,
} from "./components/AccountCard";
import { AccountFormModal } from "./components/AccountFormModal";
import { AppTopBar } from "./components/AppTopBar";
import { ConfirmModal } from "./components/ConfirmModal";
import { ExportModal } from "./components/ExportModal";
import { ReloginModal } from "./components/ReloginModal";
import {
  AntigravityMark,
  IconCards,
  IconClearX,
  IconList,
  IconPlus,
  IconRefresh,
  IconSearch,
} from "./components/Icons";
import { BatchProbeModal, ProbeModal } from "./components/ProbeModal";
import { SettingsModal, type SettingsSection } from "./components/SettingsModal";
import { StatusBar, type StatusBarItem } from "./components/StatusBar";
import { T3ApplyDialog } from "./components/T3ApplyDialog";
import { UpdateDialog } from "./components/UpdateDialog";
import { WebAuthGate } from "./components/WebAuthGate";
import { Button } from "./components/ui/button";
import { Card } from "./components/ui/card";
import { Checkbox } from "./components/ui/checkbox";
import { Notice } from "./components/ui/notice";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./components/ui/dropdown-menu";
import { Table, TableBody, TableHead, TableHeader, TableRow } from "./components/ui/table";
import {
  ToastViewport,
  type ToastElapsedClock,
  type ToastItem,
  type ToastProgressItem,
} from "./components/ui/toast";
import { Tooltip, TooltipContent, TooltipTrigger } from "./components/ui/tooltip";
import { countAccountStatuses, filterAccounts } from "./lib/account-filters";
import {
  clearTerminalQuotaStatus,
  isQuotaStatusActive,
  mergeConcurrentQuotaStatuses,
  mergeProbeStatuses,
  summarizeProbeProgress,
  summarizeQuotaProgress,
} from "./lib/batch-progress";
import {
  ACCOUNT_SORT_KEYS,
  DEFAULT_SORT_DIRECTION,
  nextSortState,
  sortAccounts,
  type AccountSortKey,
  type SortDirection,
} from "./lib/account-sort";
import { installDesktopHardening } from "./lib/desktop-hardening";
import { interpolate, useI18n } from "./lib/i18n";
import { detectHostPlatform } from "./lib/platform";
import {
  TargetLabel,
  TargetMark,
  accountMatchesTarget,
  resolveTargetSummaries,
  type TargetId,
} from "./lib/targets";
import { startUpdaterLifecycle, useUpdaterState } from "./lib/updater";
import { useUiPrefs } from "./lib/ui-prefs";
import { cn } from "./lib/utils";
import { maskUrlCredentials } from "./lib/format";

type FilterStatus = "all" | "available" | "issues" | "disabled";
type QuotaRefreshScope = QuotaJobScope;

type PendingConfirm =
  | { kind: "delete_single"; account: PublicAccount }
  | { kind: "delete_batch"; ids: string[]; anyInT3: boolean }
  | { kind: "remove_t3"; instanceId: string };

function syncElapsedClock(
  prev: ToastElapsedClock | null,
  incomingMs: number | null | undefined,
  sameJob: boolean
): ToastElapsedClock {
  const now = Date.now();
  if (!sameJob || !prev) {
    return { baseMs: Math.max(0, incomingMs ?? 0), syncedAtMs: now };
  }
  if (incomingMs == null) return prev;
  const liveMs = prev.baseMs + Math.max(0, now - prev.syncedAtMs);
  return incomingMs > liveMs + 150
    ? { baseMs: incomingMs, syncedAtMs: now }
    : prev;
}

export function App() {
  const { t } = useI18n();
  const { viewMode, setViewMode, sortBy, sortDir, setSort } = useUiPrefs();
  const hostPlatform = useMemo(() => detectHostPlatform(), []);
  const isDesktop = hostPlatform !== "web";
  const [isFullscreen, setIsFullscreen] = useState(false);

  const [authState, setAuthState] = useState<AuthStatusResult>(() => ({
    authenticated: isDesktop,
    requiresAuth: !isDesktop,
  }));
  const [authError, setAuthError] = useState<string | null>(null);
  const [authChecking, setAuthChecking] = useState(!isDesktop);

  const [snapshot, setSnapshot] = useState<DashboardSnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const dashboardRequestRef = useRef(0);

  const [search, setSearch] = useState("");
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [filterStatus, setFilterStatus] = useState<FilterStatus>("all");
  const [targetFilter, setTargetFilter] = useState<TargetId | null>(null);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [clockNow, setClockNow] = useState(() => Date.now());
  const [busyByAccount, setBusyByAccount] = useState<Record<string, string>>({});
  const [quotaScope, setQuotaScope] = useState<QuotaRefreshScope | null>(null);
  const [quotaStatuses, setQuotaStatuses] = useState<Partial<Record<string, QuotaRefreshStatus>>>({});
  const [quotaElapsedClock, setQuotaElapsedClock] = useState<ToastElapsedClock | null>(null);
  const [batchProgress, setBatchProgress] = useState<{
    current: number;
    total: number;
    accountId?: string;
    phase?: "usage" | "models";
  } | null>(null);
  const [probeJob, setProbeJob] = useState<ProbeJobSnapshot | null>(null);
  const [probeElapsedClock, setProbeElapsedClock] = useState<ToastElapsedClock | null>(null);
  const [singleProbeStatuses, setSingleProbeStatuses] = useState<
    Record<string, ProbeAccountProgressStatus>
  >({});
  const [manualProbeErrors, setManualProbeErrors] = useState<Record<string, string | null>>({});
  const [batchActionBusy, setBatchActionBusy] = useState(false);
  const [quotaRevision, setQuotaRevision] = useState(0);
  const activeJobIdRef = useRef<number | null>(null);
  const initiatedJobIdRef = useRef<number | null>(null);
  const quotaStartPendingRef = useRef(false);
  const singleQuotaPendingRef = useRef<Set<string>>(new Set());
  const singleProbePendingRef = useRef<Set<string>>(new Set());
  const activeProbeJobIdRef = useRef<number | null>(null);
  const initiatedProbeJobIdRef = useRef<number | null>(null);
  const probeStartPendingRef = useRef(false);
  const quotaFeedbackTimersRef = useRef<Map<string, number>>(new Map());
  const jobWatchdogTimerRef = useRef<number | undefined>(undefined);
  const stateSyncTimerRef = useRef<number | undefined>(undefined);
  const latestMessagesRef = useRef(t);
  latestMessagesRef.current = t;
  const quotaRunning = quotaScope !== null && quotaScope !== "single";
  const probeRunning = Boolean(probeJob?.running);

  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastTimersRef = useRef<Map<string, number>>(new Map());
  const toastSeqRef = useRef(0);
  const [showImport, setShowImport] = useState(false);
  const [showT3Apply, setShowT3Apply] = useState(false);
  const [showUpdateDialog, setShowUpdateDialog] = useState(false);
  const [appVersion, setAppVersion] = useState("");
  const [exportTarget, setExportTarget] = useState<{ ids: string[]; email?: string } | null>(null);
  const [settingsTab, setSettingsTab] = useState<SettingsSection | null>(null);
  const updateState = useUpdaterState();
  const [accountModal, setAccountModal] = useState<{
    section: "base" | "t3";
    account: PublicAccount;
  } | null>(null);
  const [accountReloginSeq, setAccountReloginSeq] = useState<{
    accountId: string;
    seq: number;
  } | null>(null);
  const [reloginAccount, setReloginAccount] = useState<PublicAccount | null>(null);
  const [probeAccount, setProbeAccount] = useState<PublicAccount | null>(null);
  const [batchProbeTarget, setBatchProbeTarget] = useState<{
    ids: string[];
    disabledCount: number;
  } | null>(null);
  const [pendingConfirm, setPendingConfirm] = useState<PendingConfirm | null>(null);
  const didAutoRefreshRef = useRef(false);

  const dismissToast = useCallback((id: string) => {
    const timer = toastTimersRef.current.get(id);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      toastTimersRef.current.delete(id);
    }
    setToasts((prev) => prev.filter((item) => item.id !== id));
  }, []);

  const showToast = useCallback(
    (text: string, kind: "info" | "error" = "info") => {
      const id = `toast_${++toastSeqRef.current}`;
      setToasts((prev) => {
        const next = [...prev, { id, kind, text }];
        if (next.length > 3) {
          const evicted = next.slice(0, next.length - 3);
          for (const old of evicted) {
            const oldTimer = toastTimersRef.current.get(old.id);
            if (oldTimer !== undefined) {
              window.clearTimeout(oldTimer);
              toastTimersRef.current.delete(old.id);
            }
          }
          return next.slice(-3);
        }
        return next;
      });
      const timer = window.setTimeout(
        () => dismissToast(id),
        kind === "error" ? 5000 : 3200
      );
      toastTimersRef.current.set(id, timer);
    },
    [dismissToast]
  );

  useEffect(() => {
    const timers = toastTimersRef.current;
    return () => {
      for (const timer of timers.values()) {
        window.clearTimeout(timer);
      }
      timers.clear();
    };
  }, []);

  useEffect(() => installDesktopHardening(isDesktop), [isDesktop]);

  useEffect(() => {
    if (!isDesktop) return;
    let active = true;
    void getAppVersion()
      .then((v) => { if (active) setAppVersion(v); })
      .catch(() => {});
    return () => { active = false; };
  }, [isDesktop]);

  useEffect(() => {
    return startUpdaterLifecycle(isDesktop, {
      onAvailable: (version) => {
        showToast(
          interpolate(latestMessagesRef.current.toasts.updateAvailableToast, { version })
        );
      },
      onReady: (version) => {
        showToast(
          interpolate(latestMessagesRef.current.toasts.updateReadyToast, { version })
        );
      },
    });
  }, [isDesktop, showToast]);

  const clearQuotaFeedbackTimer = useCallback((accountId: string) => {
    const timer = quotaFeedbackTimersRef.current.get(accountId);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      quotaFeedbackTimersRef.current.delete(accountId);
    }
  }, []);

  const clearAllQuotaFeedbackTimers = useCallback(() => {
    for (const timer of quotaFeedbackTimersRef.current.values()) {
      window.clearTimeout(timer);
    }
    quotaFeedbackTimersRef.current.clear();
  }, []);

  const scheduleClearQuotaFeedback = useCallback(
    (accountId: string) => {
      clearQuotaFeedbackTimer(accountId);
      const timer = window.setTimeout(() => {
        quotaFeedbackTimersRef.current.delete(accountId);
        setQuotaStatuses((prev) => clearTerminalQuotaStatus(prev, accountId));
      }, 12_000);
      quotaFeedbackTimersRef.current.set(accountId, timer);
    },
    [clearQuotaFeedbackTimer]
  );

  const applyQuotaJobSnapshot = useCallback(
    (job: QuotaJobSnapshot | null | undefined) => {
      if (!job || !job.running || job.scope === "single") return;
      const sameJob = activeJobIdRef.current === job.jobId;
      for (const accountId of Object.keys(job.statuses)) {
        clearQuotaFeedbackTimer(accountId);
      }
      activeJobIdRef.current = job.jobId;
      setQuotaScope(job.scope ?? "all");
      setQuotaStatuses((prev) => mergeConcurrentQuotaStatuses(prev, job.statuses, sameJob));
      setQuotaElapsedClock((prev) => syncElapsedClock(prev, job.elapsedMs, sameJob));
      setBatchProgress((prev) =>
        sameJob && prev && prev.current > job.current
          ? prev
          : {
              current: job.current,
              total: job.total,
              accountId: job.activeAccountId ?? undefined,
              phase: job.activePhase ?? undefined,
            }
      );
    },
    [clearQuotaFeedbackTimer]
  );

  const applyProbeJobSnapshot = useCallback((job: ProbeJobSnapshot | null | undefined) => {
    if (!job || !job.running) return;
    const sameJob = activeProbeJobIdRef.current === job.jobId;
    activeProbeJobIdRef.current = job.jobId;
    setProbeElapsedClock((prev) => syncElapsedClock(prev, job.elapsedMs, sameJob));
    setProbeJob((prev) =>
      sameJob && prev && prev.jobId === job.jobId
        ? {
            ...job,
            current: Math.max(prev.current, job.current),
            elapsedMs: Math.max(prev.elapsedMs ?? 0, job.elapsedMs ?? 0),
            statuses: mergeProbeStatuses(prev.statuses, job.statuses),
          }
        : job
    );
  }, []);

  const reloadDashboard = useCallback(async () => {
    window.clearTimeout(stateSyncTimerRef.current);
    const request = ++dashboardRequestRef.current;
    setLoading(true);
    setLoadError(null);
    try {
      const data = await getDashboard();
      if (request !== dashboardRequestRef.current) return;
      setSnapshot(data);
      const batchQuotaActive = Boolean(data.quotaJob?.running && data.quotaJob.scope !== "single");
      if (batchQuotaActive) {
        applyQuotaJobSnapshot(data.quotaJob);
      } else if (activeJobIdRef.current !== null) {
        activeJobIdRef.current = null;
        setQuotaScope(null);
        setBatchProgress(null);
        setQuotaElapsedClock(null);
      }
      const batchActiveStatuses = batchQuotaActive ? (data.quotaJob?.statuses ?? {}) : {};
      const nextSingleQuotas: Partial<Record<string, QuotaRefreshStatus>> = {
        ...(data.activeSingleQuotas ?? {}),
      };
      for (const pendingId of singleQuotaPendingRef.current) {
        if (!nextSingleQuotas[pendingId]) {
          nextSingleQuotas[pendingId] = "usage";
        }
      }
      setQuotaStatuses((prev) => {
        const next: Partial<Record<string, QuotaRefreshStatus>> = {};
        for (const [accId, st] of Object.entries(prev)) {
          if (!st) continue;
          if (
            !isQuotaStatusActive(st) ||
            accId in batchActiveStatuses ||
            accId in nextSingleQuotas
          ) {
            next[accId] = st;
          }
        }
        for (const [accId, st] of Object.entries(nextSingleQuotas)) {
          if (st) {
            clearQuotaFeedbackTimer(accId);
            next[accId] = st;
          }
        }
        return next;
      });
      const nextSingleProbes: Record<string, ProbeAccountProgressStatus> = {
        ...(data.activeSingleProbes ?? {}),
      };
      for (const pendingId of singleProbePendingRef.current) {
        if (!nextSingleProbes[pendingId]) {
          nextSingleProbes[pendingId] = "probing";
        }
      }
      setSingleProbeStatuses(nextSingleProbes);
      if (data.probeJob?.running) {
        applyProbeJobSnapshot(data.probeJob);
      } else if (activeProbeJobIdRef.current !== null) {
        activeProbeJobIdRef.current = null;
        setProbeJob(null);
        setProbeElapsedClock(null);
      }
      if (!batchQuotaActive && !data.probeJob?.running) {
        window.clearTimeout(jobWatchdogTimerRef.current);
      }
    } catch (e) {
      if (request === dashboardRequestRef.current) {
        setLoadError(e instanceof Error ? e.message : String(e));
      }
    } finally {
      if (request === dashboardRequestRef.current) setLoading(false);
    }
  }, [applyProbeJobSnapshot, applyQuotaJobSnapshot, clearQuotaFeedbackTimer]);

  const hasSnapshot = snapshot !== null;
  useEffect(() => {
    if (hasSnapshot && loadError) {
      showToast(interpolate(t.toasts.dashboardReloadFailed, { error: loadError }), "error");
    }
  }, [hasSnapshot, loadError, showToast, t.toasts.dashboardReloadFailed]);

  const runQuotaRefresh = useCallback(async (ids: string[], scope: QuotaRefreshScope) => {
    const allowsEmpty = scope === "enter" || scope === "keep_alive";
    if (quotaStartPendingRef.current || activeJobIdRef.current !== null || (!allowsEmpty && ids.length === 0)) {
      return;
    }
    quotaStartPendingRef.current = true;
    try {
      const res = await startQuotaRefresh(ids, scope as QuotaJobScope);
      if (!res.started && !res.attached) {
        if (scope !== "enter" && ids.length > 0) {
          showToast(latestMessagesRef.current.toasts.quotaAlreadyRefreshing);
        }
        return;
      }
      if (res.started) {
        initiatedJobIdRef.current = res.job.jobId;
      }
      if (res.job.running) {
        applyQuotaJobSnapshot(res.job);
      } else {
        void reloadDashboard();
      }
    } catch (error) {
      if (scope !== "enter") {
        showToast(error instanceof Error ? error.message : String(error), "error");
      }
    } finally {
      quotaStartPendingRef.current = false;
    }
  }, [applyQuotaJobSnapshot, reloadDashboard, showToast]);

  const runBatchProbe = useCallback(async (ids: string[], model?: string, prompt?: string) => {
    if (probeStartPendingRef.current || activeProbeJobIdRef.current !== null || ids.length === 0) {
      return;
    }
    probeStartPendingRef.current = true;
    try {
      const res = await startProbeBatch(ids, model, prompt);
      if (!res.started && !res.attached) return;
      if (res.started) {
        initiatedProbeJobIdRef.current = res.job.jobId;
        showToast(
          interpolate(latestMessagesRef.current.toasts.batchProbeStarted, {
            model: res.job.model,
            count: res.job.total,
          })
        );
      } else if (res.attached) {
        showToast(latestMessagesRef.current.toasts.batchProbeAttached);
      }
      if (res.job.running) {
        applyProbeJobSnapshot(res.job);
      } else {
        void reloadDashboard();
      }
    } finally {
      probeStartPendingRef.current = false;
    }
  }, [applyProbeJobSnapshot, reloadDashboard, showToast]);

  useEffect(() => () => {
    activeJobIdRef.current = null;
    initiatedJobIdRef.current = null;
    activeProbeJobIdRef.current = null;
    initiatedProbeJobIdRef.current = null;
    singleQuotaPendingRef.current.clear();
    singleProbePendingRef.current.clear();
    clearAllQuotaFeedbackTimers();
    window.clearTimeout(jobWatchdogTimerRef.current);
    window.clearTimeout(stateSyncTimerRef.current);
  }, [clearAllQuotaFeedbackTimers]);

  useEffect(() => {
    if (!isDesktop && !authState.authenticated) return;

    function scheduleStateReload() {
      window.clearTimeout(stateSyncTimerRef.current);
      stateSyncTimerRef.current = window.setTimeout(() => {
        void reloadDashboard();
      }, 120);
    }

    function armWebJobWatchdog() {
      if (isDesktop || (activeJobIdRef.current === null && activeProbeJobIdRef.current === null)) {
        return;
      }
      window.clearTimeout(jobWatchdogTimerRef.current);
      jobWatchdogTimerRef.current = window.setTimeout(() => {
        const checkQuota = activeJobIdRef.current !== null;
        const checkProbe = activeProbeJobIdRef.current !== null;
        if (!checkQuota && !checkProbe) return;
        void Promise.all([
          checkQuota ? getQuotaRefreshStatus() : Promise.resolve(null),
          checkProbe ? getProbeBatchStatus() : Promise.resolve(null),
        ])
          .then(([qJob, pJob]) => {
            let stillRunning = false;
            if (qJob) {
              if (qJob.running) {
                applyQuotaJobSnapshot(qJob);
                stillRunning = true;
              } else {
                activeJobIdRef.current = null;
                setQuotaScope(null);
                setBatchProgress(null);
                setQuotaElapsedClock(null);
              }
            }
            if (pJob) {
              if (pJob.running) {
                applyProbeJobSnapshot(pJob);
                stillRunning = true;
              } else {
                activeProbeJobIdRef.current = null;
                setProbeJob(null);
                setProbeElapsedClock(null);
              }
            }
            if (stillRunning) {
              armWebJobWatchdog();
            }
            if ((qJob && !qJob.running) || (pJob && !pJob.running)) {
              void reloadDashboard();
            }
          })
          .catch(() => {
            // Reconnect / visibility change will resynchronize when reachable.
          });
      }, 8_000);
    }

    const handleHubEvent = (event: HubEvent) => {
      if (event.type === "quota_started") {
        applyQuotaJobSnapshot(event.data);
        armWebJobWatchdog();
        return;
      }
      if (event.type === "quota_progress") {
        const progress = event.data;
        if (progress.scope === "single") {
          if (progress.status === "running") {
            clearQuotaFeedbackTimer(progress.accountId);
            setQuotaStatuses((prev) => ({
              ...prev,
              [progress.accountId]: progress.phase,
            }));
          } else if (progress.status === "done" || progress.status === "error") {
            setQuotaStatuses((prev) => ({
              ...prev,
              [progress.accountId]: progress.status,
            }));
            scheduleClearQuotaFeedback(progress.accountId);
            setQuotaRevision((v) => v + 1);
            if (progress.account) {
              const update = progress.account;
              setSnapshot((prev) =>
                prev && {
                  ...prev,
                  accounts: prev.accounts.map((item) =>
                    item.id === progress.accountId ? { ...item, ...update } : item
                  ),
                }
              );
            }
          }
          return;
        }
        const isNewJob = activeJobIdRef.current !== progress.jobId;
        activeJobIdRef.current = progress.jobId;
        clearQuotaFeedbackTimer(progress.accountId);
        setQuotaScope(progress.scope);
        setQuotaElapsedClock((prev) => syncElapsedClock(prev, progress.elapsedMs, !isNewJob));
        if (progress.status === "queued") {
          setQuotaStatuses((prev) => ({
            ...prev,
            [progress.accountId]: "queued",
          }));
        } else if (progress.status === "running") {
          setQuotaStatuses((prev) => ({
            ...prev,
            [progress.accountId]: progress.phase,
          }));
          setBatchProgress({
            current: progress.current,
            total: progress.total,
            accountId: progress.accountId,
            phase: progress.phase,
          });
        } else {
          setQuotaStatuses((prev) => ({
            ...prev,
            [progress.accountId]: progress.status,
          }));
          setBatchProgress({ current: progress.current, total: progress.total });
          if (progress.account) {
            const update = progress.account;
            setSnapshot((prev) =>
              prev && {
                ...prev,
                accounts: prev.accounts.map((item) =>
                  item.id === progress.accountId ? { ...item, ...update } : item
                ),
              }
            );
          }
        }
        armWebJobWatchdog();
        return;
      }
      if (event.type === "quota_completed") {
        const { jobId, scope, result } = event.data;
        window.clearTimeout(jobWatchdogTimerRef.current);
        if (activeJobIdRef.current === jobId || activeJobIdRef.current !== null) {
          activeJobIdRef.current = null;
          const outcomes = new Map(result.results.map((item) => [item.accountId, item.success]));
          setQuotaStatuses((prev) => {
            const next = { ...prev };
            for (const [id, ok] of outcomes) {
              next[id] = ok ? "done" : "error";
            }
            return next;
          });
          for (const id of outcomes.keys()) {
            scheduleClearQuotaFeedback(id);
          }
          setQuotaScope(null);
          setBatchProgress(null);
          setQuotaElapsedClock(null);
          setQuotaRevision((v) => v + 1);
        }
        if (initiatedJobIdRef.current === jobId) {
          initiatedJobIdRef.current = null;
          const messages = latestMessagesRef.current;
          if (scope === "single") {
            const item = result.results[0];
            if (item?.success) showToast(messages.toasts.quotaUpdated);
            else showToast(item ? messages.quotaRefresh.error : messages.quotaRefresh.incomplete, "error");
          } else if (scope !== "enter" && result.total > 0) {
            const template =
              scope === "keep_alive" ? messages.toasts.keepAliveDone : messages.toasts.batchDone;
            showToast(
              interpolate(template, {
                succeeded: result.succeeded,
                failed: result.failed,
              }),
              result.failed > 0 ? "error" : "info"
            );
          }
        }
        armWebJobWatchdog();
        scheduleStateReload();
        return;
      }
      if (event.type === "quota_failed") {
        window.clearTimeout(jobWatchdogTimerRef.current);
        activeJobIdRef.current = null;
        setQuotaScope(null);
        setBatchProgress(null);
        setQuotaElapsedClock(null);
        setQuotaStatuses((prev) => {
          const next = { ...prev };
          for (const [id, st] of Object.entries(next)) {
            if (st && isQuotaStatusActive(st) && !singleQuotaPendingRef.current.has(id)) {
              delete next[id];
            } else if (st && !isQuotaStatusActive(st)) {
              scheduleClearQuotaFeedback(id);
            }
          }
          return next;
        });
        if (initiatedJobIdRef.current === event.data.jobId) {
          initiatedJobIdRef.current = null;
          showToast(event.data.error, "error");
        }
        armWebJobWatchdog();
        scheduleStateReload();
        return;
      }
      if (event.type === "probe_started") {
        applyProbeJobSnapshot(event.data);
        armWebJobWatchdog();
        return;
      }
      if (event.type === "probe_progress") {
        const progress = event.data;
        if (progress.jobId === 0) {
          setSingleProbeStatuses((prev) => {
            if (progress.status === "probing" || progress.status === "queued") {
              return { ...prev, [progress.accountId]: progress.status };
            }
            if (!(progress.accountId in prev)) return prev;
            const next = { ...prev };
            delete next[progress.accountId];
            return next;
          });
          if (progress.account) {
            const updated = progress.account;
            setSnapshot((prev) =>
              prev && {
                ...prev,
                accounts: prev.accounts.map((item) =>
                  item.id === updated.id ? updated : item
                ),
              }
            );
            setProbeAccount((prev) => (prev && prev.id === updated.id ? updated : prev));
          }
          return;
        }
        const isNewJob = activeProbeJobIdRef.current !== progress.jobId;
        activeProbeJobIdRef.current = progress.jobId;
        setProbeElapsedClock((prev) => syncElapsedClock(prev, progress.elapsedMs, !isNewJob));
        setProbeJob((prev) => ({
          jobId: progress.jobId,
          running: true,
          model: progress.model,
          current: progress.current,
          total: progress.total,
          activeAccountId: progress.status === "probing" ? progress.accountId : null,
          startedAtMs: isNewJob ? null : (prev?.startedAtMs ?? null),
          finishedAtMs: null,
          elapsedMs: progress.elapsedMs ?? (isNewJob ? 0 : (prev?.elapsedMs ?? 0)),
          statuses: {
            ...(isNewJob ? {} : (prev?.statuses ?? {})),
            [progress.accountId]: progress.status,
          },
        }));
        if (progress.account) {
          const updated = progress.account;
          setSnapshot((prev) =>
            prev && {
              ...prev,
              accounts: prev.accounts.map((item) =>
                item.id === updated.id ? updated : item
              ),
            }
          );
          setProbeAccount((prev) => (prev && prev.id === updated.id ? updated : prev));
        }
        armWebJobWatchdog();
        return;
      }
      if (event.type === "probe_completed") {
        const { jobId, result } = event.data;
        window.clearTimeout(jobWatchdogTimerRef.current);
        if (activeProbeJobIdRef.current === jobId || activeProbeJobIdRef.current !== null) {
          activeProbeJobIdRef.current = null;
          setProbeJob(null);
          setProbeElapsedClock(null);
        }
        if (initiatedProbeJobIdRef.current === jobId) {
          initiatedProbeJobIdRef.current = null;
          const elapsed = ((result.elapsedMs ?? 0) / 1000).toFixed(1);
          showToast(
            interpolate(latestMessagesRef.current.toasts.batchProbeDone, {
              succeeded: result.succeeded,
              failed: result.failed,
              model: result.model,
              elapsed,
            }),
            result.failed > 0 ? "error" : "info"
          );
        }
        armWebJobWatchdog();
        scheduleStateReload();
        return;
      }
      if (event.type === "probe_failed") {
        window.clearTimeout(jobWatchdogTimerRef.current);
        activeProbeJobIdRef.current = null;
        setProbeJob(null);
        setProbeElapsedClock(null);
        if (initiatedProbeJobIdRef.current === event.data.jobId) {
          initiatedProbeJobIdRef.current = null;
          showToast(event.data.error, "error");
        }
        armWebJobWatchdog();
        scheduleStateReload();
        return;
      }
      if (event.type === "state_changed") {
        scheduleStateReload();
      }
    };

    const unsubscribe = subscribeHubEvents(handleHubEvent, () => {
      void reloadDashboard();
    });
    armWebJobWatchdog();
    return () => {
      unsubscribe();
      window.clearTimeout(jobWatchdogTimerRef.current);
      window.clearTimeout(stateSyncTimerRef.current);
    };
  }, [
    isDesktop,
    authState.authenticated,
    applyProbeJobSnapshot,
    applyQuotaJobSnapshot,
    clearQuotaFeedbackTimer,
    reloadDashboard,
    scheduleClearQuotaFeedback,
    showToast,
  ]);

  useEffect(() => {
    if (isDesktop) {
      void reloadDashboard();
      return;
    }

    let cancelled = false;
    async function bootstrapWebAuth() {
      setAuthChecking(true);
      setAuthError(null);
      try {
        const status = await restoreWebAuth();
        if (cancelled) return;
        setAuthState(status);
        if (status.authenticated) {
          clearWebPairingTicket();
          await reloadDashboard();
        } else {
          setLoading(false);
        }
      } catch (e) {
        if (cancelled) return;
        setAuthState({ authenticated: false, requiresAuth: true });
        setAuthError(e instanceof Error ? e.message : String(e));
        setLoading(false);
      } finally {
        if (!cancelled) setAuthChecking(false);
      }
    }

    void bootstrapWebAuth();
    return () => {
      cancelled = true;
    };
  }, [isDesktop, reloadDashboard]);

  useEffect(() => {
    if (isDesktop) return;
    const onUnauthorized = () => {
      dashboardRequestRef.current += 1;
      setLoading(false);
      setLoadError(null);
      didAutoRefreshRef.current = false;
      activeJobIdRef.current = null;
      initiatedJobIdRef.current = null;
      quotaStartPendingRef.current = false;
      activeProbeJobIdRef.current = null;
      initiatedProbeJobIdRef.current = null;
      probeStartPendingRef.current = false;
      singleQuotaPendingRef.current.clear();
      singleProbePendingRef.current.clear();
      clearAllQuotaFeedbackTimers();
      window.clearTimeout(jobWatchdogTimerRef.current);
      window.clearTimeout(stateSyncTimerRef.current);
      setQuotaScope(null);
      setQuotaStatuses({});
      setQuotaElapsedClock(null);
      setBatchProgress(null);
      setProbeJob(null);
      setProbeElapsedClock(null);
      setSingleProbeStatuses({});
      setManualProbeErrors({});
      setSnapshot(null);
      setShowT3Apply(false);
      setAuthState({ authenticated: false, requiresAuth: true });
    };
    window.addEventListener(WEB_UNAUTHORIZED_EVENT, onUnauthorized);
    return () => window.removeEventListener(WEB_UNAUTHORIZED_EVENT, onUnauthorized);
  }, [clearAllQuotaFeedbackTimers, isDesktop]);

  useEffect(() => {
    if (!snapshot || didAutoRefreshRef.current || activeJobIdRef.current !== null) return;
    didAutoRefreshRef.current = true;
    if (!snapshot.settings.autoRefreshOnEnter || !snapshot.environment.agyDetected) {
      return;
    }

    if (snapshot.accounts.some((acc) => !acc.disabled)) {
      void runQuotaRefresh([], "enter");
    }
  }, [snapshot, runQuotaRefresh]);

  // Apply OS platform class & track macOS fullscreen / focus state on <html>.
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.classList.toggle("os-macos", hostPlatform === "macos");
    root.classList.toggle("os-windows", hostPlatform === "windows");
    root.classList.toggle("os-desktop", hostPlatform !== "web");
    root.classList.toggle("os-web", hostPlatform === "web");
    return () => {
      root.classList.remove(
        "os-macos",
        "os-windows",
        "os-desktop",
        "os-web",
        "is-fullscreen",
        "is-unfocused"
      );
    };
  }, [hostPlatform]);

  useEffect(() => {
    document.documentElement.classList.toggle("is-fullscreen", isFullscreen);
  }, [isFullscreen]);

  useEffect(() => {
    if (!isDesktop) return;
    let active = true;
    let unlistenResize: (() => void) | undefined;
    let unlistenFocus: (() => void) | undefined;
    const root = document.documentElement;

    async function bindWindowListeners() {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      if (!active) return;
      const win = getCurrentWindow();
      root.classList.toggle("is-unfocused", !document.hasFocus());
      const syncWindowFlags = async () => {
        const fs = await win.isFullscreen().catch(() => false);
        if (!active) return;
        setIsFullscreen(fs);
      };
      await syncWindowFlags();
      if (!active) return;
      const resizeListener = await win.onResized(() => void syncWindowFlags());
      if (!active) {
        resizeListener();
        return;
      }
      unlistenResize = resizeListener;
      const focusListener = await win.onFocusChanged(({ payload }) => {
        if (active) root.classList.toggle("is-unfocused", !payload);
      });
      if (!active) focusListener();
      else unlistenFocus = focusListener;
    }

    void bindWindowListeners();
    return () => {
      active = false;
      unlistenResize?.();
      unlistenFocus?.();
    };
  }, [isDesktop]);

  // Local 1-minute clock tick so quota reset countdowns stay current without network traffic.
  useEffect(() => {
    const timer = window.setInterval(() => setClockNow(Date.now()), 60_000);
    return () => window.clearInterval(timer);
  }, []);

  const accounts = snapshot?.accounts ?? [];
  const agyCliActiveEmail = snapshot?.environment.agyCliActiveEmail ?? null;

  // Prune stale selection IDs if accounts disappear after reload.
  useEffect(() => {
    setSelectedIds((prev) => {
      if (prev.length === 0) return prev;
      const existing = new Set(accounts.map((acc) => acc.id));
      const next = prev.filter((id) => existing.has(id));
      return next.length === prev.length ? prev : next;
    });
  }, [accounts]);

  const orderedAccounts = useMemo(
    () => sortAccounts(accounts, { sortBy, sortDir, nowMs: clockNow }),
    [accounts, sortBy, sortDir, clockNow]
  );

  const activeAccountIds = useMemo(
    () => orderedAccounts.filter((acc) => !acc.disabled).map((acc) => acc.id),
    [orderedAccounts]
  );
  // Unified target runtime summaries driving both Top Target Legend and Bottom StatusBar.
  const targetSummaries = useMemo(
    () =>
      snapshot
        ? resolveTargetSummaries(accounts, snapshot.environment)
        : [],
    [accounts, snapshot]
  );

  const targetLegends = useMemo(
    () =>
      targetSummaries
        .filter((item) => item.id !== "cli" && item.linkedCount > 0)
        .map((item) => ({
          ...item,
          filterHint: interpolate(t.targetLegendT3Hint, {
            total: item.linkedCount,
            active: item.activeCount,
          }),
        })),
    [targetSummaries, t.targetLegendT3Hint]
  );

  useEffect(() => {
    if (targetFilter && !targetLegends.some((item) => item.id === targetFilter)) {
      setTargetFilter(null);
    }
  }, [targetFilter, targetLegends]);

  const targetFilteredAccounts = useMemo(() => {
    if (!targetFilter) return accounts;
    return accounts.filter((acc) =>
      accountMatchesTarget(acc, targetFilter, agyCliActiveEmail)
    );
  }, [accounts, targetFilter, agyCliActiveEmail]);

  const statusCounts = useMemo(
    () => countAccountStatuses(targetFilteredAccounts, isIssueHealthStatus),
    [targetFilteredAccounts]
  );

  useEffect(() => {
    if ((filterStatus === "available" || filterStatus === "issues") && statusCounts.issues === 0) {
      setFilterStatus("all");
    } else if (filterStatus === "disabled" && statusCounts.disabled === 0) {
      setFilterStatus("all");
    }
  }, [filterStatus, statusCounts.issues, statusCounts.disabled]);

  const filteredAccounts = useMemo(
    () =>
      sortAccounts(
        filterAccounts(targetFilteredAccounts, search, filterStatus, isIssueHealthStatus),
        { sortBy, sortDir, nowMs: clockNow }
      ),
    [targetFilteredAccounts, search, filterStatus, sortBy, sortDir, clockNow]
  );

  const selectedIdSet = new Set(selectedIds);
  const visibleSelection = filteredAccounts.filter((acc) => selectedIdSet.has(acc.id));
  const allVisibleSelected = filteredAccounts.length > 0 &&
    filteredAccounts.length === visibleSelection.length;

  function toggleSelect(id: string) {
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id]
    );
  }

  function toggleSelectAllVisible() {
    const visibleIds = new Set(filteredAccounts.map((account) => account.id));
    setSelectedIds((prev) =>
      allVisibleSelected
        ? prev.filter((id) => !visibleIds.has(id))
        : Array.from(new Set([...prev, ...visibleIds]))
    );
  }

  function clearSearch() {
    setSearch("");
    searchInputRef.current?.focus();
  }

  async function handleRefreshSingle(id: string) {
    const activeProbe = Boolean(
      singleProbePendingRef.current.has(id) ||
        singleProbeStatuses[id] === "probing" ||
        (probeJob?.running &&
          (probeJob.statuses[id] === "probing" || probeJob.statuses[id] === "queued"))
    );
    if (
      busyByAccount[id] ||
      activeProbe ||
      singleQuotaPendingRef.current.has(id) ||
      isQuotaStatusActive(quotaStatuses[id])
    ) {
      return;
    }
    singleQuotaPendingRef.current.add(id);
    clearQuotaFeedbackTimer(id);
    setQuotaStatuses((prev) => ({ ...prev, [id]: "usage" }));
    try {
      const updated = await refreshSingleQuota(id);
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              accounts: prev.accounts.map((acc) => (acc.id === updated.id ? updated : acc)),
            }
          : prev
      );
      setQuotaStatuses((prev) => ({ ...prev, [id]: "done" }));
      scheduleClearQuotaFeedback(id);
      setQuotaRevision((v) => v + 1);
      showToast(
        interpolate(latestMessagesRef.current.toasts.quotaUpdatedAccount, {
          email: updated.email,
        })
      );
    } catch (error) {
      const accEmail = snapshot?.accounts.find((acc) => acc.id === id)?.email;
      setQuotaStatuses((prev) => ({ ...prev, [id]: "error" }));
      scheduleClearQuotaFeedback(id);
      setQuotaRevision((v) => v + 1);
      void reloadDashboard();
      const rawMsg = error instanceof Error ? error.message : String(error);
      const firstLine = rawMsg.split(/\r?\n/)[0]?.trim() || rawMsg;
      const shortErr = firstLine.length > 90 ? `${firstLine.slice(0, 87)}...` : firstLine;
      showToast(
        accEmail
          ? interpolate(latestMessagesRef.current.toasts.quotaFailedAccount, {
              email: accEmail,
              error: shortErr,
            })
          : shortErr,
        "error"
      );
    } finally {
      singleQuotaPendingRef.current.delete(id);
    }
  }

  async function handleToggleT3(accountId: string, instanceId: string, enabled: boolean) {
    if (busyByAccount[accountId]) return;
    setBusyByAccount((prev) => ({ ...prev, [accountId]: "t3" }));
    try {
      await toggleT3Enabled(instanceId, enabled);
      await reloadDashboard();
      showToast(
        interpolate(t.toasts.t3Toggled, {
          state: enabled ? t.t3Enabled : t.t3Disabled,
        })
      );
    } catch (e) {
      showToast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setBusyByAccount((prev) => {
        const next = { ...prev };
        delete next[accountId];
        return next;
      });
    }
  }

  async function handleToggleDisabled(acc: PublicAccount, disabled: boolean) {
    if (busyByAccount[acc.id]) return;
    setBusyByAccount((prev) => ({ ...prev, [acc.id]: "disabled" }));
    try {
      await updateAccount({ id: acc.id, disabled });
      setSelectedIds((prev) => prev.filter((id) => id !== acc.id));
      await reloadDashboard();
      showToast(
        interpolate(disabled ? t.toasts.accountPaused : t.toasts.accountRestored, {
          email: acc.email,
        })
      );
    } catch (e) {
      showToast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setBusyByAccount((prev) => {
        const next = { ...prev };
        delete next[acc.id];
        return next;
      });
    }
  }

  async function handleBatchDisabled(ids: string[], disabled: boolean) {
    if (ids.length === 0 || batchActionBusy) return;
    setBatchActionBusy(true);
    try {
      const res = await batchAccountAction(ids, disabled ? "disable" : "enable", false);
      const idSet = new Set(ids);
      setSelectedIds((prev) => prev.filter((id) => !idSet.has(id)));
      await reloadDashboard();
      showToast(
        interpolate(disabled ? t.toasts.batchDisabled : t.toasts.batchEnabled, {
          count: res.affected,
        })
      );
    } catch (e) {
      showToast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setBatchActionBusy(false);
    }
  }

  async function handleSetCliDefault(acc: PublicAccount) {
    if (busyByAccount[acc.id]) return;
    setBusyByAccount((prev) => ({ ...prev, [acc.id]: "cli" }));
    try {
      const res = await setAccountAsCliDefault(acc.id);
      await reloadDashboard();
      showToast(interpolate(t.toasts.cliDefaultSet, { email: res.email }));
    } catch (e) {
      showToast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setBusyByAccount((prev) => {
        const next = { ...prev };
        delete next[acc.id];
        return next;
      });
    }
  }

  function handleReloginCompleted(result: OfficialLoginCompleteResult) {
    const updated = result.account;
    setSnapshot((prev) =>
      prev
        ? {
            ...prev,
            accounts: prev.accounts.map((acc) => (acc.id === updated.id ? updated : acc)),
          }
        : prev
    );
    setAccountModal((prev) =>
      prev && prev.account.id === updated.id ? { ...prev, account: updated } : prev
    );
    setAccountReloginSeq((prev) => ({
      accountId: updated.id,
      seq: prev && prev.accountId === updated.id ? prev.seq + 1 : 1,
    }));
    void reloadDashboard();
    let message = interpolate(t.toasts.reloginUpdated, { email: updated.email });
    if (result.t3Resynced) message += t.toasts.reloginT3SyncedSuffix;
    if (result.cliDefaultUpdated) message += t.toasts.reloginCliSyncedSuffix;
    showToast(message);
  }

  async function executePendingConfirm(checked: boolean) {
    if (!pendingConfirm) return;
    if (pendingConfirm.kind === "remove_t3") {
      await removeFromT3(pendingConfirm.instanceId, checked);
      setAccountModal(null);
      await reloadDashboard();
      showToast(interpolate(t.toasts.t3Removed, { id: pendingConfirm.instanceId }));
    } else if (pendingConfirm.kind === "delete_single") {
      const acc = pendingConfirm.account;
      await deleteAccount(acc.id, checked);
      setSelectedIds((prev) => prev.filter((id) => id !== acc.id));
      await reloadDashboard();
      showToast(interpolate(t.toasts.deletedSingle, { email: acc.email }));
    } else {
      const res = await batchAccountAction(pendingConfirm.ids, "delete", checked);
      const deletedIds = new Set(pendingConfirm.ids);
      setSelectedIds((prev) => prev.filter((id) => !deletedIds.has(id)));
      await reloadDashboard();
      showToast(interpolate(t.toasts.deletedBatch, { count: res.affected }));
    }
    setPendingConfirm(null);
  }

  async function handleRunSingleProbe(accountId: string, model: string, prompt: string) {
    if (
      singleProbePendingRef.current.has(accountId) ||
      singleQuotaPendingRef.current.has(accountId) ||
      isQuotaStatusActive(quotaStatuses[accountId]) ||
      (probeJob?.running &&
        (probeJob.statuses[accountId] === "probing" || probeJob.statuses[accountId] === "queued"))
    ) {
      return;
    }
    singleProbePendingRef.current.add(accountId);
    setManualProbeErrors((prev) => ({ ...prev, [accountId]: null }));
    setSingleProbeStatuses((prev) => ({ ...prev, [accountId]: "probing" }));
    try {
      const { account: updated, probe } = await probeAccountManual(accountId, model, prompt);
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              accounts: prev.accounts.map((acc) => (acc.id === updated.id ? updated : acc)),
            }
          : prev
      );
      setProbeAccount((prev) => (prev && prev.id === updated.id ? updated : prev));
      void reloadDashboard();
      showToast(
        interpolate(latestMessagesRef.current.toasts.probeResultAccount, {
          email: updated.email,
          ms: probe.latencyMs,
          msg:
            probe.status === "healthy"
              ? probe.message
              : latestMessagesRef.current.health[probe.status],
        }),
        probe.status === "healthy" ? "info" : "error"
      );
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setManualProbeErrors((prev) => ({ ...prev, [accountId]: msg }));
      const accEmail = snapshot?.accounts.find((acc) => acc.id === accountId)?.email;
      showToast(
        accEmail
          ? interpolate(latestMessagesRef.current.toasts.probeFailedAccount, {
              email: accEmail,
              error: msg,
            })
          : msg,
        "error"
      );
    } finally {
      singleProbePendingRef.current.delete(accountId);
      setSingleProbeStatuses((prev) => {
        if (!(accountId in prev)) return prev;
        const next = { ...prev };
        delete next[accountId];
        return next;
      });
    }
  }

  async function handleWebUnlocked() {
    const status = await getAuthStatus();
    if (!status.authenticated) throw new Error(t.modals.webAuthSessionUnavailable);
    setLoading(true);
    setAuthError(null);
    setAuthState(status);
    await reloadDashboard();
  }

  if (authChecking || (loading && !snapshot && authState.authenticated)) {
    return (
      <div className="flex min-h-screen items-center justify-center bg-background text-xs text-muted-foreground">
        <Loader2 className="mr-2 h-4 w-4 animate-spin" />
        {t.loading}
      </div>
    );
  }

  if (!isDesktop && authState.requiresAuth && !authState.authenticated) {
    return <WebAuthGate initialError={authError} onUnlocked={handleWebUnlocked} />;
  }

  if (loadError && !snapshot) {
    return (
      <div className="flex min-h-screen flex-col items-center justify-center gap-3 bg-background p-6 text-center">
        <div className="text-sm font-medium text-destructive">{loadError}</div>
        <Button type="button" variant="brand" onClick={reloadDashboard}>
          {t.retry}
        </Button>
      </div>
    );
  }

  const env = snapshot!.environment;
  const settings = snapshot!.settings;
  const webServer = snapshot!.webServer;
  const statusFilters: { id: FilterStatus; label: string; issueAccent?: boolean }[] = [
    { id: "all", label: statusCounts.disabled > 0 ? t.filterActive : t.filterAll },
    ...(statusCounts.issues > 0
      ? [
          { id: "available" as const, label: t.filterAvailable },
          { id: "issues" as const, label: t.filterIssues, issueAccent: true },
        ]
      : []),
    ...(statusCounts.disabled > 0
      ? [{ id: "disabled" as const, label: t.filterDisabled }]
      : []),
  ];
  const selectedVisibleIds = visibleSelection.map((account) => account.id);
  const selectedActiveIds = visibleSelection.filter((account) => !account.disabled).map((account) => account.id);
  const selectedDisabledIds = visibleSelection.filter((account) => account.disabled).map((account) => account.id);
  const selectionHasLockedAccount = visibleSelection.some((account) => account.locked);
  const selectionActions = [
    {
      id: "refresh",
      label: t.refreshSelected,
      tooltip: quotaRunning ? t.quotaBatchRunningHint : t.refreshSelected,
      Icon: IconRefresh,
      busy: quotaScope === "selected",
      disabled: quotaRunning || selectedVisibleIds.length === 0,
      onSelect: () => void runQuotaRefresh(selectedVisibleIds, "selected"),
    },
    {
      id: "probe",
      label: t.batchProbe,
      tooltip: probeRunning
        ? t.probeBatchRunningHint
        : !env.agyDetected
          ? t.agyMissing
          : t.batchProbe,
      Icon: Activity,
      busy: probeRunning,
      disabled: probeRunning || selectedActiveIds.length === 0 || !env.agyDetected,
      onSelect: () =>
        setBatchProbeTarget({
          ids: selectedActiveIds,
          disabledCount: selectedDisabledIds.length,
        }),
    },
    ...(selectedActiveIds.length > 0
      ? [
          {
            id: "disable",
            label: t.disable,
            tooltip: t.disable,
            Icon: PauseCircle,
            busy: batchActionBusy,
            disabled: batchActionBusy,
            onSelect: () => void handleBatchDisabled(selectedActiveIds, true),
          },
        ]
      : []),
    ...(selectedDisabledIds.length > 0
      ? [
          {
            id: "enable",
            label: t.enable,
            tooltip: t.enable,
            Icon: RotateCcw,
            busy: batchActionBusy,
            disabled: batchActionBusy,
            onSelect: () => void handleBatchDisabled(selectedDisabledIds, false),
          },
        ]
      : []),
    {
      id: "export",
      label: t.exportSelected,
      tooltip: t.exportSelected,
      Icon: Download,
      disabled: false,
      busy: false,
      onSelect: () => setExportTarget({ ids: selectedVisibleIds }),
    },
    {
      id: "delete",
      label: selectionHasLockedAccount ? t.modals.unlockToDelete : t.delete,
      tooltip: selectionHasLockedAccount ? t.modals.unlockToDelete : t.delete,
      Icon: Trash2,
      busy: false,
      disabled: selectionHasLockedAccount,
      onSelect: () => setPendingConfirm({
        kind: "delete_batch",
        ids: selectedVisibleIds,
        anyInT3: visibleSelection.some((account) => account.t3LiveStatus.injected),
      }),
    },
  ];
  const activeQuotaAccount = batchProgress?.accountId
    ? accounts.find((account) => account.id === batchProgress.accountId)
    : undefined;
  const formatElapsed = (ms?: number | null) =>
    ms && ms >= 100 ? ` · ${(ms / 1000).toFixed(1)}s` : "";
  const formatElapsedShort = (ms?: number | null) =>
    ms && ms >= 100 ? `${(ms / 1000).toFixed(1)}s` : undefined;
  const quotaDisplay =
    batchProgress && quotaScope !== "single"
      ? summarizeQuotaProgress({
          accounts: orderedAccounts,
          statuses: quotaStatuses,
          total: batchProgress.total,
          fallbackCurrent: batchProgress.current,
          fallbackAccount: activeQuotaAccount,
          fallbackPhase: batchProgress.phase,
          messages: t,
        })
      : null;
  const probeDisplay = probeJob?.running
    ? summarizeProbeProgress({
        accounts: orderedAccounts,
        probeJob,
        messages: t,
      })
    : null;
  const quotaProgressText = quotaDisplay
    ? quotaDisplay.srText + formatElapsed(quotaElapsedClock?.baseMs)
    : null;
  const probeProgressText = probeDisplay
    ? probeDisplay.srText + formatElapsed(probeElapsedClock?.baseMs ?? probeJob?.elapsedMs)
    : null;
  const batchProgressText =
    [quotaProgressText, probeProgressText].filter(Boolean).join(" | ") || null;
  const batchProgressItems: ToastProgressItem[] = [
    ...(quotaDisplay
      ? [
          {
            id: "quota",
            label: quotaDisplay.label,
            detail: quotaDisplay.detail,
            detailSuffix: quotaDisplay.detailSuffix,
            detailTitle: quotaDisplay.detailTitle,
            elapsed: quotaElapsedClock ?? undefined,
          },
        ]
      : []),
    ...(probeDisplay
      ? [
          {
            id: "probe",
            label: probeDisplay.label,
            detail: probeDisplay.detail,
            detailSuffix: probeDisplay.detailSuffix,
            detailTitle: probeDisplay.detailTitle,
            elapsed: probeElapsedClock ?? undefined,
            trailing: probeElapsedClock ? undefined : formatElapsedShort(probeJob?.elapsedMs),
          },
        ]
      : []),
  ];

  const hasActiveFilter =
    filterStatus !== "all" || targetFilter !== null || search.trim().length > 0;
  const topbarRefreshIds = hasActiveFilter
    ? filteredAccounts.filter((account) => !account.disabled).map((account) => account.id)
    : activeAccountIds;
  const topbarRefreshScope: QuotaRefreshScope = hasActiveFilter ? "selected" : "all";
  const topbarRefreshLabel = hasActiveFilter
    ? interpolate(t.refreshFiltered, { count: topbarRefreshIds.length })
    : t.refreshAll;
  const topbarRefreshTooltip = quotaRunning ? t.quotaBatchRunningHint : topbarRefreshLabel;
  const dormantKeepAliveCount = accounts.filter((account) => account.needsTokenKeepAlive).length;
  const t3ApplyLabel = t.t3Apply.title;

  // Bottom StatusBar strictly shows global runtime environment info (filtering stays in the top bar).
  const cliTargetSummary = targetSummaries.find((item) => item.id === "cli");

  const statusItems: StatusBarItem[] = [
    {
      id: "agy",
      dot: env.agyDetected ? "ok" : "error",
      menuLabel: "agy CLI",
      value: `agy ${env.agyDetected ? (env.agyVersion ?? t.agyReady) : t.agyMissing}`,
      mobileValue: env.agyDetected
        ? env.agyVersion
          ? `agy ${env.agyVersion.split(/\s+/)[0]}`
          : "agy"
        : t.agyMissing,
      mobilePrimary: true,
      mono: true,
    },
    ...(cliTargetSummary
      ? [
          {
            id: "cli-active",
            icon: <TargetMark targetId="cli" />,
            menuLabel: cliTargetSummary.name,
            value: cliTargetSummary.statusValue,
            mono: true,
            title: cliTargetSummary.statusTitle,
          } satisfies StatusBarItem,
        ]
      : []),
    {
      id: "proxy",
      label: `${t.proxyLabel}:`,
      menuLabel: t.proxyLabel,
      value: settings.globalProxy.proxyUrl
        ? maskUrlCredentials(settings.globalProxy.proxyUrl)
        : t.proxyMode.direct,
      mobileValue: settings.globalProxy.proxyUrl
        ? maskUrlCredentials(settings.globalProxy.proxyUrl).replace(/^https?:\/\//i, "")
        : t.proxyMode.direct,
      mobilePrimary: true,
      mono: Boolean(settings.globalProxy.proxyUrl),
      title: t.proxyStatusHint,
      onClick: () => setSettingsTab("integrations"),
    },
    {
      id: "web",
      dot: webServer.running ? "ok" : "muted",
      menuLabel: "Web",
      value: webServer.running
        ? `Web ${
            webServer.lanIp && webServer.allowLan && (webServer.bindHost === "0.0.0.0" || webServer.bindHost === "::")
              ? `${webServer.lanIp}:${webServer.port}`
              : webServer.bindHost.includes(":")
                ? `[${webServer.bindHost}]:${webServer.port}`
                : `${webServer.bindHost}:${webServer.port}`
          }`
        : t.webServiceOff,
      mono: webServer.running,
      title: t.manageWebService,
      onClick: () => setSettingsTab("web"),
    },
  ];

  const activeSortLabel = t.sortOptions[sortBy];
  const activeSortTooltip =
    sortBy === "smart"
      ? `${t.sortOptions.smart} · ${t.sortDescriptions.smart}`
      : `${t.sortOptions[sortBy]} (${t.sortDirections[sortBy][sortDir]})`;
  const SortTriggerIcon =
    sortBy === "smart"
      ? ArrowUpDown
      : sortDir === "asc"
        ? ArrowUpNarrowWide
        : ArrowDownWideNarrow;

  function renderSortableColumnHead(
    key: AccountSortKey,
    label: ReactNode,
    ariaText: string,
    headClassName?: string
  ) {
    const isActive = sortBy === key;
    const ariaSort: "ascending" | "descending" | "none" = isActive
      ? sortDir === "asc"
        ? "ascending"
        : "descending"
      : "none";
    const SortArrow = isActive ? (sortDir === "asc" ? ArrowUp : ArrowDown) : ArrowUpDown;

    return (
      <TableHead className={headClassName} aria-sort={ariaSort}>
        <button
          type="button"
          className="ah-table-sort-btn"
          data-active={isActive ? "true" : undefined}
          aria-label={interpolate(t.sortColumnHint, { column: ariaText })}
          onClick={() => {
            const next = nextSortState(sortBy, sortDir, key);
            setSort(next.sortBy, next.sortDir);
          }}
        >
          {label}
          <SortArrow
            aria-hidden="true"
            className={cn(!isActive && "opacity-40")}
          />
        </button>
      </TableHead>
    );
  }

  const buildAccountItemProps = (acc: PublicAccount): AccountItemProps => {
    const batchProbeStatus = probeJob?.running ? probeJob.statuses[acc.id] : undefined;
    const activeProbeStatus =
      batchProbeStatus === "probing" || batchProbeStatus === "queued"
        ? batchProbeStatus
        : singleProbeStatuses[acc.id];
    return {
      account: acc,
      agyCliActiveEmail: env.agyCliActiveEmail,
      nowMs: clockNow,
      selected: selectedIdSet.has(acc.id),
      busyAction:
        busyByAccount[acc.id] ??
        (activeProbeStatus === "probing" ? "probe" : null),
      quotaStatus: quotaStatuses[acc.id],
      probeStatus: activeProbeStatus,
      quotaRefreshLocked: false,
      onToggleSelect: toggleSelect,
      onRefreshQuota: (id) => void handleRefreshSingle(id),
      onOpenProbe: (account) => {
        setManualProbeErrors((prev) => ({ ...prev, [account.id]: null }));
        setProbeAccount(account);
      },
      onOpenConfig: (account, section = "base") => {
        setAccountReloginSeq(null);
        setAccountModal({ section, account });
      },
      onExportSingle: (account) => setExportTarget({ ids: [account.id], email: account.email }),
      onToggleT3Enabled: handleToggleT3,
      onToggleDisabled: handleToggleDisabled,
      onSetCliDefault: handleSetCliDefault,
      onRelogin: setReloginAccount,
      onDelete: (account) => setPendingConfirm({ kind: "delete_single", account }),
    };
  };

  return (
    <div className="flex h-dvh flex-col overflow-clip bg-background text-foreground">
      {/* 1. Unified 52px Topbar: Brand Left | App-level Actions (left of sep) + System Tools (right of sep) */}
      <AppTopBar
        isDesktop={isDesktop}
        refreshLabel={topbarRefreshLabel}
        refreshTooltip={topbarRefreshTooltip}
        refreshDisabled={topbarRefreshIds.length === 0 || quotaRunning}
        refreshSpinning={quotaRunning}
        t3ApplyLabel={t3ApplyLabel}
        t3ApplyDisabled={false}
        updateState={updateState}
        onOpenUpdate={() => setShowUpdateDialog(true)}
        onOpenImport={() => setShowImport(true)}
        onRefresh={() => void runQuotaRefresh(topbarRefreshIds, topbarRefreshScope)}
        onOpenT3Apply={() => setShowT3Apply(true)}
        onOpenSettings={() => setSettingsTab("general")}
      />

      {/* 2. Unified Single-Row Filter + Dynamic Target Legend + Search + View Bar */}
      <div className="ah-controls-bar">
        <div className="ah-controls-left">
          <div className="ah-filter-seg" role="group" aria-label={t.accountFilterLabel}>
            {statusFilters.map(({ id, label, issueAccent }) => (
              <button
                key={id}
                type="button"
                className="ah-filter-tab"
                aria-pressed={filterStatus === id}
                aria-controls="account-results"
                onClick={() => setFilterStatus(id)}
              >
                {issueAccent && (
                  <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-status-danger" />
                )}
                <span>{label}</span>
                <span className="ah-count">{statusCounts[id]}</span>
              </button>
            ))}
          </div>

          {targetLegends.length > 0 && (
            <>
              <span className="ah-controls-sep" aria-hidden="true" />
              <div
                className="ah-target-filters"
                role="group"
                aria-label={t.targetLegendLabel}
              >
                {targetLegends.map((item) => {
                  const isActive = targetFilter === item.id;
                  const isDimmed = targetFilter !== null && !isActive;
                  return (
                    <Tooltip key={item.id}>
                      <TooltipTrigger asChild>
                        <button
                          type="button"
                          className="ah-filter-tab ah-target-filter-tab"
                          aria-label={item.name}
                          aria-pressed={isActive}
                          aria-controls="account-results"
                          data-dimmed={isDimmed ? "true" : undefined}
                          onClick={() =>
                            setTargetFilter((prev) =>
                              prev === item.id ? null : item.id
                            )
                          }
                        >
                          <TargetLabel targetId={item.id} />
                          <span className="ah-count">{item.linkedCount}</span>
                        </button>
                      </TooltipTrigger>
                      <TooltipContent>
                        {isActive
                          ? interpolate(t.targetLegendClearHint, { name: item.name })
                          : item.filterHint}
                      </TooltipContent>
                    </Tooltip>
                  );
                })}
              </div>
            </>
          )}
        </div>

        <div className="ah-compact-filters">
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                className={cn("ah-icon-btn solid", (filterStatus !== "all" || targetFilter) && "is-active")}
                aria-label={t.accountFilterLabel}
              >
                <ListFilter />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start">
              <DropdownMenuLabel>{t.accountFilterLabel}</DropdownMenuLabel>
              <DropdownMenuRadioGroup
                value={filterStatus}
                onValueChange={(value) => setFilterStatus(value as FilterStatus)}
              >
                {statusFilters.map(({ id, label, issueAccent }) => (
                  <DropdownMenuRadioItem key={id} value={id} className="gap-2">
                    {issueAccent && (
                      <span
                        aria-hidden="true"
                        className="h-1.5 w-1.5 shrink-0 rounded-full bg-status-danger"
                      />
                    )}
                    <span>{label}</span>
                    <span className="ah-count ml-auto">{statusCounts[id]}</span>
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
              {targetLegends.length > 0 && (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuRadioGroup
                    value={targetFilter ?? "all"}
                    onValueChange={(value) => setTargetFilter(value === "all" ? null : value as TargetId)}
                    aria-label={t.targetLegendLabel}
                  >
                    <DropdownMenuRadioItem value="all">{t.targetFilterAll}</DropdownMenuRadioItem>
                    {targetLegends.map((item) => (
                      <DropdownMenuRadioItem
                        key={item.id}
                        value={item.id}
                        textValue={item.name}
                        aria-label={item.name}
                        title={item.name}
                        className="gap-2"
                      >
                        <TargetLabel targetId={item.id} />
                        <span className="ah-count ml-auto">{item.linkedCount}</span>
                      </DropdownMenuRadioItem>
                    ))}
                  </DropdownMenuRadioGroup>
                </>
              )}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>

        <div className="ah-controls-right">
          {visibleSelection.length > 0 && (
            <div
              className="ah-selection-bar"
              role="group"
              aria-label={t.selectionBarLabel}
            >
              <Tooltip>
                <TooltipTrigger asChild>
                  <button
                    type="button"
                    className="ah-selection-toggle"
                    aria-pressed={allVisibleSelected}
                    aria-label={allVisibleSelected ? t.deselectAll : t.selectAll}
                    onClick={toggleSelectAllVisible}
                  >
                    <CheckSquare strokeWidth={1.9} />
                    <span>
                      {interpolate(t.selectedCountRatio, {
                        selected: visibleSelection.length,
                        total: filteredAccounts.length,
                      })}
                    </span>
                  </button>
                </TooltipTrigger>
                <TooltipContent>
                  {allVisibleSelected ? t.deselectAll : t.selectAll}
                </TooltipContent>
              </Tooltip>

              <span className="ah-selection-sep" aria-hidden="true" />

              <div className="ah-selection-inline">
                {selectionActions.map(({ id, label, tooltip, Icon, busy, disabled, onSelect }) => (
                  <Tooltip key={id}>
                    <TooltipTrigger asChild>
                      <span className="inline-flex">
                        <button
                          type="button"
                          className={cn("ah-selection-btn", id === "delete" && "danger")}
                          aria-label={label}
                          aria-busy={busy}
                          disabled={disabled}
                          onClick={onSelect}
                        >
                          <Icon strokeWidth={1.8} className={cn(busy && "motion-safe:animate-spin")} />
                        </button>
                      </span>
                    </TooltipTrigger>
                    <TooltipContent>{tooltip ?? label}</TooltipContent>
                  </Tooltip>
                ))}
              </div>
              <div className="ah-selection-compact">
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <button
                      type="button"
                      className="ah-selection-btn"
                      aria-label={t.selectionBarLabel}
                      aria-busy={quotaScope === "selected"}
                    >
                      {quotaScope === "selected" ? (
                        <Loader2 className="motion-safe:animate-spin" />
                      ) : (
                        <Ellipsis />
                      )}
                    </button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    {selectionActions.map(({ id, label, Icon, busy, disabled, onSelect }) => (
                      <DropdownMenuItem
                        key={id}
                        className={cn(id === "delete" && "text-destructive focus:text-destructive")}
                        disabled={disabled}
                        onSelect={onSelect}
                      >
                        <Icon className={cn("h-3.5 w-3.5", busy && "motion-safe:animate-spin")} />
                        {label}
                      </DropdownMenuItem>
                    ))}
                  </DropdownMenuContent>
                </DropdownMenu>
              </div>
            </div>
          )}

          <div className={cn("ah-search-inline", search.trim().length > 0 && "has-query")}>
            <IconSearch />
            <input
              ref={searchInputRef}
              type="text"
              className="ah-search-input"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape" && search) {
                  event.preventDefault();
                  clearSearch();
                }
              }}
              placeholder={t.searchPlaceholder}
              aria-label={t.searchPlaceholder}
            />
            {(search.trim().length > 0 || filterStatus !== "all" || targetFilter !== null) && (
              <span className="ah-search-count">
                {filteredAccounts.length}/{accounts.length}
              </span>
            )}
            {search.length > 0 && (
              <button
                type="button"
                className="ah-search-clear"
                aria-label={t.clearAccountSearch}
                onClick={clearSearch}
              >
                <IconClearX />
              </button>
            )}
          </div>

          <DropdownMenu>
            <Tooltip>
              <TooltipTrigger asChild>
                <DropdownMenuTrigger asChild>
                  <button
                    type="button"
                    className={cn("ah-sort-btn", sortBy !== "smart" && "is-custom")}
                    aria-label={`${t.sortLabel}: ${activeSortTooltip}`}
                  >
                    <SortTriggerIcon aria-hidden="true" />
                    <span className="ah-sort-label">{activeSortLabel}</span>
                  </button>
                </DropdownMenuTrigger>
              </TooltipTrigger>
              <TooltipContent>{activeSortTooltip}</TooltipContent>
            </Tooltip>
            <DropdownMenuContent align="end" className="min-w-48">
              <DropdownMenuLabel>{t.sortByLabel}</DropdownMenuLabel>
              <DropdownMenuRadioGroup
                value={sortBy}
                onValueChange={(value) => setSort(value as AccountSortKey)}
              >
                {ACCOUNT_SORT_KEYS.map((key) => {
                  const previewDir = sortBy === key ? sortDir : DEFAULT_SORT_DIRECTION[key];
                  return (
                    <DropdownMenuRadioItem key={key} value={key} className="gap-3">
                      <span className="flex-1">{t.sortOptions[key]}</span>
                      {key !== "smart" && (
                        <span className="text-[10.5px] text-muted-foreground tabular-nums">
                          {t.sortDirections[key][previewDir]}
                        </span>
                      )}
                    </DropdownMenuRadioItem>
                  );
                })}
              </DropdownMenuRadioGroup>
              {sortBy === "smart" ? (
                <>
                  <DropdownMenuSeparator />
                  <div className="px-2 py-1 text-[10.5px] leading-snug text-muted-foreground">
                    {t.sortDescriptions.smart}
                  </div>
                </>
              ) : (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuLabel>{t.sortDirectionLabel}</DropdownMenuLabel>
                  <DropdownMenuRadioGroup
                    value={sortDir}
                    onValueChange={(value) => setSort(sortBy, value as SortDirection)}
                  >
                    <DropdownMenuRadioItem value="desc">
                      {t.sortDirections[sortBy].desc}
                    </DropdownMenuRadioItem>
                    <DropdownMenuRadioItem value="asc">
                      {t.sortDirections[sortBy].asc}
                    </DropdownMenuRadioItem>
                  </DropdownMenuRadioGroup>
                </>
              )}
            </DropdownMenuContent>
          </DropdownMenu>

          <div className="ah-view-seg" role="group" aria-label={t.accountsHeading}>
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  aria-pressed={viewMode === "grid"}
                  aria-label={t.viewGrid}
                  onClick={() => setViewMode("grid")}
                >
                  <IconCards />
                </button>
              </TooltipTrigger>
              <TooltipContent>{t.viewGrid}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  aria-pressed={viewMode === "table"}
                  aria-label={t.viewTable}
                  onClick={() => setViewMode("table")}
                >
                  <IconList />
                </button>
              </TooltipTrigger>
              <TooltipContent>{t.viewTable}</TooltipContent>
            </Tooltip>
          </div>
        </div>
      </div>

      <main
        id="account-results"
        className="min-h-0 flex-1 space-y-2.5 overflow-y-auto overscroll-y-contain px-[var(--gutter)] pt-[var(--gutter)] pb-4"
      >
        {dormantKeepAliveCount > 0 && (
          <Notice variant="warn" className="flex flex-wrap items-center justify-between gap-2">
            <span className="min-w-0 flex-1">
              {interpolate(t.keepAliveBanner, { count: dormantKeepAliveCount })}
            </span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 shrink-0 px-2.5 text-[11px]"
              disabled={quotaRunning}
              onClick={() => void runQuotaRefresh([], "keep_alive")}
            >
              <IconRefresh className={cn("h-3.5 w-3.5", quotaScope === "keep_alive" && "motion-safe:animate-spin")} />
              <span>{interpolate(t.keepAliveAction, { count: dormantKeepAliveCount })}</span>
            </Button>
          </Notice>
        )}
        {/* Account Cards (Default) or Table View */}
        {filteredAccounts.length === 0 ? (
          <Card className="border-dashed px-6 py-14 text-center">
            <div className="mx-auto mb-2.5 flex h-8 w-8 items-center justify-center text-muted-foreground/60">
              <AntigravityMark className="h-6 w-6" />
            </div>
            <div className="text-xs text-muted-foreground">
              {accounts.length === 0
                ? t.emptyPool
                : filterStatus === "all" && !search.trim() && !targetFilter && statusCounts.disabled > 0
                  ? interpolate(t.emptyActiveWithDisabled, { count: statusCounts.disabled })
                  : t.emptyFilter}
            </div>
            {accounts.length === 0 && (
              <div className="mt-4 flex justify-center">
                <Button type="button" variant="default" onClick={() => setShowImport(true)}>
                  <IconPlus className="h-3.5 w-3.5" />
                  {t.importing}
                </Button>
              </div>
            )}
          </Card>
        ) : viewMode === "grid" ? (
          <div className="ah-account-grid">
            {filteredAccounts.map((acc) => (
              <AccountGridCard key={acc.id} {...buildAccountItemProps(acc)} />
            ))}
          </div>
        ) : (
          <Card className="overflow-hidden">
            <Table>
              <TableHeader>
                <TableRow className="hover:bg-transparent">
                  <TableHead className="w-10 pr-1">
                    <div className="flex items-center justify-center">
                      <Checkbox
                        checked={allVisibleSelected ? true : visibleSelection.length > 0 ? "indeterminate" : false}
                        onCheckedChange={toggleSelectAllVisible}
                        aria-label={allVisibleSelected ? t.deselectAll : t.selectAll}
                      />
                    </div>
                  </TableHead>
                  {renderSortableColumnHead("email", t.colAccount, t.colAccount)}
                  {renderSortableColumnHead("quota", t.colQuota, t.colQuota)}
                  {renderSortableColumnHead(
                    "t3",
                    <TargetLabel targetId="t3" />,
                    t.colT3,
                    "w-[96px]"
                  )}
                  <TableHead className="w-[132px] text-right">{t.colActions}</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {filteredAccounts.map((acc) => (
                  <AccountCard key={acc.id} {...buildAccountItemProps(acc)} />
                ))}
              </TableBody>
            </Table>
          </Card>
        )}
      </main>

      {/* 4. Unified Left-Aligned Status Bar with Crisp Vertical Dividers */}
      <StatusBar
        items={statusItems}
        mobileMenuTitle={t.statusBarDetails}
        mobileTriggerLabel={webServer.running ? `:${webServer.port}` : "Web"}
      />

      {/* Global Floating Notification Viewport (never alters page flow or height) */}
      <ToastViewport
        toasts={toasts}
        progressText={batchProgressText}
        progressItems={batchProgressItems}
        closeLabel={t.close}
        onDismiss={dismissToast}
      />

      {(showImport || accountModal) && (
        <AccountFormModal
          key={accountModal ? `${accountModal.account.id}-${accountModal.section}` : "create"}
          account={
            accountModal
              ? (accounts.find((a) => a.id === accountModal.account.id) ?? accountModal.account)
              : null
          }
          initialSection={accountModal?.section ?? "base"}
          reloginNoticeRevision={
            accountModal && accountReloginSeq?.accountId === accountModal.account.id
              ? accountReloginSeq.seq
              : 0
          }
          suspended={Boolean(settingsTab || pendingConfirm?.kind === "remove_t3" || reloginAccount)}
          globalProxyUrl={settings.globalProxy.proxyUrl}
          agyCliActiveEmail={env.agyCliActiveEmail}
          palette={env.accentPalette}
          existingInstances={env.t3Instances}
          existingAccounts={accounts}
          onRemoveFromT3={(instanceId) =>
            setPendingConfirm({ kind: "remove_t3", instanceId })
          }
          onRequestRelogin={setReloginAccount}
          onOpenGlobalProxySettings={() => setSettingsTab("integrations")}
          onAccountChanged={(updated) => setSnapshot((prev) => {
            if (!prev) return prev;
            const exists = prev.accounts.some((account) => account.id === updated.id);
            return {
              ...prev,
              accounts: exists
                ? prev.accounts.map((account) => account.id === updated.id ? updated : account)
                : [...prev.accounts, updated],
            };
          })}
          onClose={() => {
            setShowImport(false);
            setAccountModal(null);
            setAccountReloginSeq(null);
          }}
          onSaved={(msg) => {
            void reloadDashboard();
            showToast(msg);
          }}
        />
      )}

      {exportTarget && (
        <ExportModal
          accountIds={exportTarget.ids}
          accountEmail={exportTarget.email}
          onClose={() => setExportTarget(null)}
          onNotice={(msg) => showToast(msg)}
        />
      )}

      {settingsTab && (
        <SettingsModal
          settings={settings}
          environment={env}
          webServer={webServer}
          updateState={updateState}
          initialTab={settingsTab}
          onClose={() => setSettingsTab(null)}
          onSaved={(msg) => {
            void reloadDashboard();
            showToast(msg);
          }}
          onUpdated={() => {
            void reloadDashboard();
          }}
          onNotice={(msg) => showToast(msg)}
          onOpenUpdate={() => {
            setSettingsTab(null);
            setShowUpdateDialog(true);
          }}
        />
      )}

      {showUpdateDialog && (
        <UpdateDialog
          state={updateState}
          appVersion={appVersion}
          onClose={() => setShowUpdateDialog(false)}
        />
      )}

      {showT3Apply && (
        <T3ApplyDialog
          t3ApplySettings={settings.t3Apply}
          quotaRunning={quotaRunning}
          quotaRevision={quotaRevision}
          onUpdated={() => {
            void reloadDashboard();
          }}
          onClose={() => setShowT3Apply(false)}
          onApplied={() => {
            void reloadDashboard();
          }}
        />
      )}

      {reloginAccount && (
        <ReloginModal
          account={accounts.find((a) => a.id === reloginAccount.id) ?? reloginAccount}
          suspended={Boolean(settingsTab)}
          onCompleted={handleReloginCompleted}
          onClose={() => setReloginAccount(null)}
        />
      )}

      {probeAccount && (
        <ProbeModal
          key={probeAccount.id}
          account={accounts.find((a) => a.id === probeAccount.id) ?? probeAccount}
          globalProxyUrl={settings.globalProxy.proxyUrl}
          commonProbeModel={snapshot?.commonProbeModel}
          probing={Boolean(
            singleProbeStatuses[probeAccount.id] ||
              (probeJob?.running &&
                (probeJob.statuses[probeAccount.id] === "probing" ||
                  probeJob.statuses[probeAccount.id] === "queued"))
          )}
          quotaBusy={isQuotaStatusActive(quotaStatuses[probeAccount.id])}
          probeError={manualProbeErrors[probeAccount.id] ?? null}
          onClose={() => setProbeAccount(null)}
          onRunProbe={(accountId, model, prompt) => void handleRunSingleProbe(accountId, model, prompt)}
        />
      )}

      {batchProbeTarget && (
        <BatchProbeModal
          key={batchProbeTarget.ids.join(",")}
          accounts={accounts.filter((account) => batchProbeTarget.ids.includes(account.id))}
          disabledSkippedCount={batchProbeTarget.disabledCount}
          commonProbeModel={snapshot?.commonProbeModel}
          onClose={() => setBatchProbeTarget(null)}
          onConfirm={runBatchProbe}
        />
      )}

      {pendingConfirm && (
        <ConfirmModal
          title={
            pendingConfirm.kind === "remove_t3"
              ? t.modals.confirmRemoveT3Title
              : pendingConfirm.kind === "delete_batch"
                ? interpolate(t.modals.confirmDeleteBatchTitle, {
                    count: pendingConfirm.ids.length,
                  })
                : t.modals.confirmDeleteSingleTitle
          }
          description={
            pendingConfirm.kind === "remove_t3"
              ? interpolate(t.modals.confirmRemoveT3Desc, {
                  id: pendingConfirm.instanceId,
                })
              : pendingConfirm.kind === "delete_batch"
                ? interpolate(t.modals.confirmDeleteBatchDesc, {
                    count: pendingConfirm.ids.length,
                  })
                : interpolate(t.modals.confirmDeleteSingleDesc, {
                    email: pendingConfirm.account.email,
                  })
          }
          confirmLabel={pendingConfirm.kind === "remove_t3" ? t.removeShort : t.delete}
          checkboxLabel={
            pendingConfirm.kind === "remove_t3"
              ? t.modals.confirmRemoveT3Check
              : pendingConfirm.kind === "delete_batch"
                ? pendingConfirm.anyInT3
                  ? t.modals.confirmDeleteBatchCheck
                  : undefined
                : pendingConfirm.account.t3LiveStatus.injected
                  ? t.modals.confirmDeleteSingleCheck
                  : undefined
          }
          defaultChecked={pendingConfirm.kind === "remove_t3"}
          onCancel={() => setPendingConfirm(null)}
          onConfirm={executePendingConfirm}
        />
      )}
    </div>
  );
}

export default App;
