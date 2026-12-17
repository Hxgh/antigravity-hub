import { useSyncExternalStore } from "react";
import type { UpdateState } from "@shared/types";
import {
  cancelUpdateDownload as apiCancelUpdateDownload,
  checkForUpdate as apiCheckForUpdate,
  downloadUpdate as apiDownloadUpdate,
  getUpdateState as apiGetUpdateState,
  installUpdate as apiInstallUpdate,
  openReleaseUrl as apiOpenReleaseUrl,
  pauseUpdateDownload as apiPauseUpdateDownload,
  subscribeUpdateState,
} from "../api";
import {
  formatBytes,
  formatShortDate,
  getUpdatePercent as kitGetUpdatePercent,
  isActionableUpdateState as kitIsActionableUpdateState,
  shouldRecheckUpdate,
  startUpdateLifecycle,
} from "../kit/panel";

export const RELEASES_PAGE_URL = "https://github.com/Hxgh/antigravity-hub/releases";
export const STARTUP_CHECK_DELAY_MS = 2_000;
export const PERIODIC_CHECK_MS = 6 * 60 * 60 * 1_000;
export const RESUME_RECHECK_INTERVAL_MS = 30 * 60 * 1_000;
export const RESUME_IDLE_DELAY_MS = 10_000;

let currentState: UpdateState = { status: "idle" };
const listeners = new Set<() => void>();

function notifyListeners() {
  for (const fn of listeners) {
    fn();
  }
}

export function setUpdaterSnapshot(next: UpdateState) {
  currentState = next;
  notifyListeners();
}

export function getUpdaterSnapshot(): UpdateState {
  return currentState;
}

export function subscribeUpdaterSnapshot(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useUpdaterState(): UpdateState {
  return useSyncExternalStore(
    subscribeUpdaterSnapshot,
    getUpdaterSnapshot,
    getUpdaterSnapshot
  );
}

export function isActionableUpdateState(u: UpdateState): boolean {
  return kitIsActionableUpdateState(u);
}

export function getUpdateProgressFraction(u: UpdateState): number {
  if (u.status === "ready" || u.status === "installing") return 1;
  if (u.status === "downloading" || u.status === "paused") {
    if (u.totalBytes > 0) {
      return Math.min(1, Math.max(0.03, u.downloadedBytes / u.totalBytes));
    }
    return 0.08;
  }
  return 0;
}

export function getUpdatePercent(u: UpdateState): number {
  const pct = kitGetUpdatePercent(u);
  if (pct === null) return 0;
  if (u.status === "downloading" || u.status === "paused") {
    return Math.min(99, pct);
  }
  return pct;
}

export function formatUpdateBytes(bytes?: number | null): string {
  return formatBytes(bytes);
}

export function formatUpdateDate(iso?: string | null): string {
  return formatShortDate(iso);
}

export function shouldRecheckOnVisible(
  state: UpdateState,
  lastCheckAtMs: number,
  nowMs: number
): boolean {
  if (state.status === "idle") {
    return shouldRecheckUpdate(lastCheckAtMs, nowMs, RESUME_IDLE_DELAY_MS);
  }
  if (state.status === "up_to_date") {
    return shouldRecheckUpdate(lastCheckAtMs, nowMs, RESUME_RECHECK_INTERVAL_MS);
  }
  if (state.status === "error" && state.stage === "check") {
    return shouldRecheckUpdate(lastCheckAtMs, nowMs, RESUME_RECHECK_INTERVAL_MS);
  }
  return false;
}

export async function triggerUpdateCheck(silent = false): Promise<UpdateState> {
  const next = await apiCheckForUpdate(silent);
  setUpdaterSnapshot(next);
  return next;
}

export async function startUpdateDownload(): Promise<UpdateState> {
  const next = await apiDownloadUpdate();
  setUpdaterSnapshot(next);
  return next;
}

export async function pauseUpdateDownload(): Promise<UpdateState> {
  const next = await apiPauseUpdateDownload();
  setUpdaterSnapshot(next);
  return next;
}

export async function cancelUpdateDownload(): Promise<UpdateState> {
  const next = await apiCancelUpdateDownload();
  setUpdaterSnapshot(next);
  return next;
}

export async function confirmInstallUpdate(): Promise<UpdateState> {
  const next = await apiInstallUpdate();
  setUpdaterSnapshot(next);
  return next;
}

export async function openUpdateReleaseUrl(url?: string | null): Promise<void> {
  const target =
    url && url.startsWith(RELEASES_PAGE_URL) ? url : RELEASES_PAGE_URL;
  await apiOpenReleaseUrl(target);
}

export interface UpdaterLifecycleCallbacks {
  onAvailable?: (version: string) => void;
  onReady?: (version: string) => void;
}

export function startUpdaterLifecycle(
  isDesktop: boolean,
  callbacks: UpdaterLifecycleCallbacks = {}
): () => void {
  if (!isDesktop || typeof window === "undefined" || typeof document === "undefined") {
    return () => {};
  }

  let announcedAvailableVersion: string | null = null;
  let announcedReadyVersion: string | null = null;

  return startUpdateLifecycle<UpdateState>({
    getState: async () => {
      const initial = await apiGetUpdateState();
      setUpdaterSnapshot(initial);
      return initial;
    },
    check: (silent) => triggerUpdateCheck(silent),
    subscribe: (cb) => subscribeUpdateState(cb),
    onState: (next) => {
      setUpdaterSnapshot(next);
      if (next.status === "available" && announcedAvailableVersion !== next.version) {
        announcedAvailableVersion = next.version;
        callbacks.onAvailable?.(next.version);
      }
      if (next.status === "ready" && announcedReadyVersion !== next.version) {
        announcedReadyVersion = next.version;
        callbacks.onReady?.(next.version);
      }
    },
    startupDelayMs: STARTUP_CHECK_DELAY_MS,
    periodicIntervalMs: PERIODIC_CHECK_MS,
    resumeIdleDelayMs: RESUME_IDLE_DELAY_MS,
    resumeIntervalMs: RESUME_RECHECK_INTERVAL_MS,
  });
}