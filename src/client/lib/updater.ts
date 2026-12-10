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

export const RELEASES_PAGE_URL = "https://github.com/Hxgh/antigravity-hub/releases";
export const STARTUP_CHECK_DELAY_MS = 2_000;
export const PERIODIC_CHECK_MS = 6 * 60 * 60 * 1_000;
export const RESUME_RECHECK_INTERVAL_MS = 30 * 60 * 1_000;
export const RESUME_IDLE_DELAY_MS = 10_000;

let currentState: UpdateState = { status: "idle" };
let lastCheckStartedAtMs = 0;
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
  return (
    u.status === "available" ||
    u.status === "downloading" ||
    u.status === "paused" ||
    u.status === "ready" ||
    u.status === "installing" ||
    (u.status === "error" && u.stage !== "check")
  );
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
  if (u.status === "ready" || u.status === "installing") return 100;
  if (
    (u.status === "downloading" || u.status === "paused") &&
    u.totalBytes > 0
  ) {
    return Math.min(99, Math.max(0, Math.round((u.downloadedBytes / u.totalBytes) * 100)));
  }
  return 0;
}

export function formatUpdateBytes(bytes?: number | null): string {
  if (bytes === undefined || bytes === null || !Number.isFinite(bytes) || bytes <= 0) {
    return "";
  }
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function formatUpdateDate(iso?: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return d.toISOString().slice(0, 10);
}

export function shouldRecheckOnVisible(
  state: UpdateState,
  lastCheckAtMs: number,
  nowMs: number
): boolean {
  if (state.status === "idle") {
    return nowMs - lastCheckAtMs >= RESUME_IDLE_DELAY_MS;
  }
  if (state.status === "up_to_date") {
    return nowMs - lastCheckAtMs >= RESUME_RECHECK_INTERVAL_MS;
  }
  if (state.status === "error" && state.stage === "check") {
    return nowMs - lastCheckAtMs >= RESUME_RECHECK_INTERVAL_MS;
  }
  return false;
}

export async function triggerUpdateCheck(silent = false): Promise<UpdateState> {
  lastCheckStartedAtMs = Date.now();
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

  let disposed = false;
  let announcedAvailableVersion: string | null = null;
  let announcedReadyVersion: string | null = null;

  const applyAndNotify = (next: UpdateState) => {
    if (disposed) return;
    setUpdaterSnapshot(next);
    if (next.status === "available" && announcedAvailableVersion !== next.version) {
      announcedAvailableVersion = next.version;
      callbacks.onAvailable?.(next.version);
    }
    if (next.status === "ready" && announcedReadyVersion !== next.version) {
      announcedReadyVersion = next.version;
      callbacks.onReady?.(next.version);
    }
  };

  const unlisten = subscribeUpdateState(applyAndNotify);

  void apiGetUpdateState()
    .then((initial) => {
      if (disposed) return;
      setUpdaterSnapshot(initial);
    })
    .catch(() => {
      // Ignore transient startup state read failures.
    });

  const runSilentCheck = () => {
    if (disposed) return;
    void triggerUpdateCheck(true)
      .then(applyAndNotify)
      .catch(() => {
        // Silent checks stay unobtrusive when offline.
      });
  };

  const startupTimer = window.setTimeout(runSilentCheck, STARTUP_CHECK_DELAY_MS);
  const intervalTimer = window.setInterval(runSilentCheck, PERIODIC_CHECK_MS);

  const onVisibilityChange = () => {
    if (disposed || document.visibilityState !== "visible") return;
    void apiGetUpdateState()
      .then((synced) => {
        if (disposed) return;
        applyAndNotify(synced);
        if (shouldRecheckOnVisible(synced, lastCheckStartedAtMs, Date.now())) {
          runSilentCheck();
        }
      })
      .catch(() => {
        // Ignore transient sync errors on foreground switch.
      });
  };

  document.addEventListener?.("visibilitychange", onVisibilityChange);

  return () => {
    disposed = true;
    unlisten();
    window.clearTimeout(startupTimer);
    window.clearInterval(intervalTimer);
    document.removeEventListener?.("visibilitychange", onVisibilityChange);
  };
}