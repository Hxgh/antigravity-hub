import { useCallback, useEffect } from "react";
import {
  formatUpdateProgress,
  formatUpdateTrustLine,
  formatVersionTransition,
  renderReleaseNotes,
  shouldAutoCloseUpdateModal,
} from "../kit/panel";
import { Download, ExternalLink, Loader2, Pause, Play, RefreshCw, RotateCw, X } from "lucide-react";
import type { UpdateState } from "@shared/types";
import { interpolate, useI18n } from "../lib/i18n";
import {
  cancelUpdateDownload,
  confirmInstallUpdate,
  formatUpdateBytes,
  formatUpdateDate,
  openUpdateReleaseUrl,
  pauseUpdateDownload,
  startAutoUpdateDownload,
  startUpdateDownload,
  triggerUpdateCheck,
} from "../lib/updater";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Notice } from "./ui/notice";

interface UpdateDialogProps {
  state: UpdateState;
  appVersion?: string;
  onClose: () => void;
}

export function UpdateDialog({ state, appVersion, onClose }: UpdateDialogProps) {
  const { t } = useI18n();
  const u = state;
  const shouldClose = shouldAutoCloseUpdateModal(u);

  useEffect(() => {
    if (shouldClose) onClose();
  }, [shouldClose, onClose]);

  const targetVersion =
    "version" in u && u.version ? u.version : undefined;
  const currentVersion =
    ("current" in u && u.current ? u.current : undefined) ?? (appVersion || undefined);
  const versionBadge = formatVersionTransition(currentVersion, targetVersion);
  const publishedDate =
    "pub_date" in u ? formatUpdateDate(u.pub_date) : "";
  const releaseUrl =
    "release_url" in u ? u.release_url : undefined;
  const notes =
    "notes" in u ? u.notes : undefined;

  const notesRef = useCallback((node: HTMLDivElement | null) => {
    if (node) renderReleaseNotes(node, notes, t.modals.updateEmptyNotes);
  }, [notes, t.modals.updateEmptyNotes]);

  if (shouldClose) return null;

  let title = t.modals.settingsNavAbout;
  if (u.status === "available") {
    title = t.modals.updateAvailableHead;
  } else if (u.status === "downloading") {
    title = t.modals.updateDownloadingHead;
  } else if (u.status === "paused") {
    title = t.modals.updatePausedHead;
  } else if (u.status === "ready") {
    title = t.modals.updateReadyHead;
  } else if (u.status === "installing") {
    title = t.modals.updateInstallingHead;
  } else if (u.status === "restart_required") {
    title = t.modals.updateRestartRequired;
  } else if (u.status === "error") {
    title = t.modals.updateErrorTitle;
  } else if (u.status === "checking") {
    title = t.modals.updateChecking;
  }

  const prog = formatUpdateProgress(u);
  const pct = prog.percent;
  const totalSizeStr = formatUpdateBytes("total" in u ? u.total : null);
  const trustLine = formatUpdateTrustLine({
    license: "MIT",
    minisign: "required",
    locale: t.modals.updateInstall === "安装并重启" ? "zh-CN" : "en",
  });
  const showMeta = u.status === "available" || u.status === "ready";

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && u.status !== "installing") onClose();
      }}
    >
      <DialogContent busy={u.status === "installing"} className="w-[min(500px,calc(100vw-32px))] max-w-none overflow-hidden">
        <DialogHeader className="bg-card px-5 py-4">
          <div className="flex flex-wrap items-center gap-2 pr-6">
            <DialogTitle className="text-sm font-semibold">{title}</DialogTitle>
            {versionBadge && (
              <Badge variant="secondary" className="font-mono text-[11px] tabular-nums">
                {versionBadge}
              </Badge>
            )}
          </div>
          {showMeta && (
            <p className="mt-1 flex flex-wrap items-center gap-2 text-[11px] text-muted-foreground">
              {publishedDate && (
                <span>{interpolate(t.modals.updateReleaseDate, { date: publishedDate })}</span>
              )}
              {publishedDate && totalSizeStr && <span aria-hidden="true">·</span>}
              {totalSizeStr && <span className="font-mono tabular-nums">{totalSizeStr}</span>}
              {(publishedDate || totalSizeStr) && <span aria-hidden="true">·</span>}
              <span>{trustLine}</span>
            </p>
          )}
        </DialogHeader>

        <div className="min-h-0 space-y-3 overflow-y-auto px-5 py-4">
          {u.status === "ready" && (
            <Notice variant="warn" className="text-xs">{t.modals.updateReadyInstallWarning}</Notice>
          )}
          {u.status === "restart_required" && (
            <Notice variant="warn" className="text-xs">{t.modals.updateRestartHint}</Notice>
          )}
          {u.status === "error" && (
            <Notice role="alert" variant="error" className="wrap-anywhere text-xs">
              {u.message}
            </Notice>
          )}

          {(u.status === "downloading" || u.status === "paused") && (
            <div className="space-y-1.5 rounded-lg border border-border bg-surface-subtle p-3">
              <div className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
                <span className="font-mono tabular-nums">
                  {[pct !== null ? `${pct}%` : "", prog.transferred].filter(Boolean).join(" · ")}
                </span>
                {prog.speed && (
                  <span className="font-mono tabular-nums">{prog.speed}</span>
                )}
              </div>
              <div
                role="progressbar"
                aria-label={title}
                aria-valuenow={pct ?? undefined}
                className="h-1.5 w-full overflow-hidden rounded-full bg-track"
              >
                <div
                  className={`h-full rounded-full bg-foreground ${pct === null
                    ? `ah-update-slider ${u.status === "downloading" ? "is-moving" : ""}`
                    : "transition-[width] duration-150 ease-out"}`}
                  style={pct === null ? undefined : { width: `${pct}%` }}
                />
              </div>
            </div>
          )}

          {u.status === "installing" && (
            <Notice variant="info" className="text-xs">
              <div className="flex items-center gap-2">
                <Loader2 className="h-3.5 w-3.5 shrink-0 motion-safe:animate-spin" />
                <span>{t.modals.updateInstallingHint}</span>
              </div>
            </Notice>
          )}

          {(u.status === "available" || u.status === "ready") && (
            <div className="max-h-64 overflow-y-auto overscroll-contain rounded-lg border border-border bg-surface-subtle/70 p-3.5">
              <div ref={notesRef} className="space-y-2 text-xs leading-relaxed wrap-anywhere [&_h3]:font-semibold [&_ul]:list-disc [&_ul]:pl-4 [&_code]:font-mono" />
            </div>
          )}
        </div>

        <DialogFooter className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-card px-5 py-3">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="gap-1.5 text-xs text-muted-foreground hover:text-foreground"
            onClick={() => void openUpdateReleaseUrl(releaseUrl)}
          >
            <ExternalLink className="h-3.5 w-3.5" />
            <span>{t.modals.aboutOpenGithub}</span>
          </Button>

          <div className="flex flex-wrap items-center gap-2">
            {u.status === "available" && (
              <>
                <Button type="button" variant="outline" size="sm" onClick={onClose}>
                  {t.modals.updateLater}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  className="gap-1.5"
                  onClick={() => void startAutoUpdateDownload()}
                >
                  <Download className="h-3.5 w-3.5" />
                  <span>{t.modals.updateDownload}</span>
                </Button>
              </>
            )}

            {u.status === "downloading" && (
              <>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="gap-1.5"
                  onClick={() => void cancelUpdateDownload()}
                >
                  <X className="h-3.5 w-3.5" />
                  <span>{t.modals.updateCancelDownload}</span>
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="gap-1.5"
                  onClick={() => void pauseUpdateDownload()}
                >
                  <Pause className="h-3.5 w-3.5" />
                  <span>{t.modals.updatePause}</span>
                </Button>
              </>
            )}

            {u.status === "paused" && (
              <>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="gap-1.5"
                  onClick={() => void cancelUpdateDownload()}
                >
                  <X className="h-3.5 w-3.5" />
                  <span>{t.modals.updateCancelDownload}</span>
                </Button>
                <Button
                  type="button"
                  size="sm"
                  className="gap-1.5"
                  onClick={() => void startUpdateDownload()}
                >
                  <Play className="h-3.5 w-3.5" />
                  <span>{t.modals.updateResume}</span>
                </Button>
              </>
            )}

            {u.status === "ready" && (
              <>
                <Button type="button" variant="outline" size="sm" onClick={onClose}>
                  {t.modals.updateLater}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  className="gap-1.5"
                  onClick={() => void confirmInstallUpdate()}
                >
                  <RotateCw className="h-3.5 w-3.5" />
                  <span>{t.modals.updateInstall}</span>
                </Button>
              </>
            )}

            {u.status === "installing" && (
              <Button type="button" size="sm" disabled className="gap-1.5">
                <Loader2 className="h-3.5 w-3.5 motion-safe:animate-spin" />
                <span>{t.modals.updateInstallingHead}</span>
              </Button>
            )}

            {u.status === "error" && (
              <>
                <Button type="button" variant="outline" size="sm" onClick={onClose}>
                  {t.close}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  className="gap-1.5"
                  onClick={() => {
                    if (u.stage === "check") {
                      void triggerUpdateCheck(false);
                    } else if (u.stage === "install") {
                      void confirmInstallUpdate();
                    } else {
                      void startUpdateDownload();
                    }
                  }}
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                  <span>{t.modals.updateRetry}</span>
                </Button>
              </>
            )}

            {u.status === "restart_required" && (
              <Button type="button" size="sm" onClick={onClose}>
                {t.close}
              </Button>
            )}

            {u.status === "checking" && (
              <Button type="button" variant="outline" size="sm" onClick={onClose}>
                {t.close}
              </Button>
            )}
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
