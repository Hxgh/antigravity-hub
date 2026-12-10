import type { ReactNode } from "react";
import { Download, ExternalLink, Loader2, Pause, Play, RefreshCw, RotateCw, X } from "lucide-react";
import type { UpdateState } from "@shared/types";
import { interpolate, useI18n } from "../lib/i18n";
import {
  cancelUpdateDownload,
  confirmInstallUpdate,
  formatUpdateBytes,
  formatUpdateDate,
  getUpdatePercent,
  openUpdateReleaseUrl,
  pauseUpdateDownload,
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
  onClose: () => void;
}

function renderInlineCode(text: string): ReactNode[] {
  const parts = text.split(/(`[^`]+`)/g);
  return parts.map((part, idx) => {
    if (part.startsWith("`") && part.endsWith("`") && part.length >= 2) {
      return (
        <code
          key={idx}
          className="rounded border border-border/70 bg-soft px-1 py-0.5 font-mono text-[11px] text-foreground"
        >
          {part.slice(1, -1)}
        </code>
      );
    }
    return <span key={idx}>{part}</span>;
  });
}

export function ReleaseNotesBody({ notes }: { notes?: string | null }) {
  const { t } = useI18n();
  const clean = (notes ?? "").trim();
  if (!clean) {
    return <p className="text-xs text-muted-foreground">{t.modals.updateEmptyNotes}</p>;
  }

  const blocks: ReactNode[] = [];
  let listItems: string[] = [];
  const flushList = (keyPrefix: number) => {
    if (listItems.length === 0) return;
    const captured = listItems;
    listItems = [];
    blocks.push(
      <ul key={`ul-${keyPrefix}`} className="list-disc space-y-1 pl-4 text-xs text-foreground/90">
        {captured.map((item, idx) => (
          <li key={idx} className="leading-relaxed">
            {renderInlineCode(item)}
          </li>
        ))}
      </ul>
    );
  };

  clean.split("\n").forEach((rawLine, lineIdx) => {
    const trimmed = rawLine.trim();
    if (!trimmed) {
      flushList(lineIdx);
      return;
    }
    const heading = trimmed.match(/^#{1,4}\s+(.+)$/);
    if (heading?.[1]) {
      flushList(lineIdx);
      blocks.push(
        <div
          key={`h-${lineIdx}`}
          className="pt-1.5 text-xs font-semibold tracking-tight text-foreground first:pt-0"
        >
          {heading[1]}
        </div>
      );
      return;
    }
    const bullet = trimmed.match(/^[-*]\s+(.+)$/);
    if (bullet?.[1]) {
      listItems.push(bullet[1]);
      return;
    }
    flushList(lineIdx);
    blocks.push(
      <p key={`p-${lineIdx}`} className="text-xs leading-relaxed text-foreground/90">
        {renderInlineCode(trimmed)}
      </p>
    );
  });
  flushList(9999);

  return <div className="space-y-2">{blocks}</div>;
}

export function UpdateDialog({ state, onClose }: UpdateDialogProps) {
  const { t } = useI18n();
  const u = state;

  const targetVersion =
    "version" in u && u.version ? u.version : undefined;
  const currentVersion =
    "current" in u && u.current ? u.current : undefined;
  const publishedDate =
    "publishedAt" in u ? formatUpdateDate(u.publishedAt) : "";
  const releaseUrl =
    "releaseUrl" in u ? u.releaseUrl : undefined;
  const notes =
    "notes" in u ? u.notes : undefined;

  let title = t.modals.settingsNavAbout;
  if (u.status === "available") {
    title = interpolate(t.modals.updateAvailableTitle, { version: u.version });
  } else if (u.status === "downloading") {
    title = interpolate(t.modals.updateDownloadingTitle, { version: u.version });
  } else if (u.status === "paused") {
    title = interpolate(t.modals.updatePausedTitle, { version: u.version });
  } else if (u.status === "ready") {
    title = interpolate(t.modals.updateReadyTitle, { version: u.version });
  } else if (u.status === "installing") {
    title = interpolate(t.modals.updateInstallingTitle, { version: u.version });
  } else if (u.status === "error") {
    title = t.modals.updateErrorTitle;
  } else if (u.status === "checking") {
    title = t.modals.updateChecking;
  }

  const totalBytes =
    "totalBytes" in u && typeof u.totalBytes === "number" ? u.totalBytes : undefined;
  const downloadedBytes =
    "downloadedBytes" in u && typeof u.downloadedBytes === "number"
      ? u.downloadedBytes
      : undefined;
  const pct = getUpdatePercent(u);
  const totalSizeStr = formatUpdateBytes(totalBytes);
  const downloadedStr = formatUpdateBytes(downloadedBytes);

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && u.status !== "installing") onClose();
      }}
    >
      <DialogContent className="w-[min(520px,calc(100vw-2rem))] max-w-none overflow-hidden">
        <DialogHeader className="bg-card px-5 py-4">
          <div className="flex flex-wrap items-center gap-2 pr-6">
            <DialogTitle className="text-sm font-semibold">{title}</DialogTitle>
            {currentVersion && targetVersion && (
              <Badge variant="secondary" className="font-mono text-[11px] tabular-nums">
                {interpolate(t.modals.updateCurrentToTarget, {
                  current: currentVersion,
                  version: targetVersion,
                })}
              </Badge>
            )}
          </div>
          {(publishedDate || totalSizeStr) && (
            <p className="mt-1 flex flex-wrap items-center gap-2 text-[11px] text-muted-foreground">
              {publishedDate && (
                <span>{interpolate(t.modals.updateReleaseDate, { date: publishedDate })}</span>
              )}
              {publishedDate && totalSizeStr && <span aria-hidden="true">·</span>}
              {totalSizeStr && <span className="font-mono tabular-nums">{totalSizeStr}</span>}
            </p>
          )}
        </DialogHeader>

        <div className="space-y-3 px-5 py-4">
          {u.status === "error" && (
            <Notice role="alert" variant="error" className="wrap-anywhere text-xs">
              {u.message}
            </Notice>
          )}

          {(u.status === "downloading" || u.status === "paused") && (
            <div className="space-y-1.5 rounded-lg border border-border bg-surface-subtle p-3">
              <div className="flex items-center justify-between text-[11px] text-muted-foreground">
                <span className="font-mono tabular-nums">
                  {downloadedStr || "0 KB"}
                  {totalSizeStr ? ` / ${totalSizeStr}` : ""}
                </span>
                {u.totalBytes > 0 && (
                  <span className="font-mono font-medium tabular-nums text-foreground">
                    {pct}%
                  </span>
                )}
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-track">
                <div
                  className="h-full rounded-full bg-foreground transition-[width] duration-150 ease-out"
                  style={{ width: `${Math.max(4, pct)}%` }}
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

          {(notes !== undefined || u.status === "available" || u.status === "ready") && (
            <div className="max-h-64 overflow-y-auto overscroll-contain rounded-lg border border-border bg-surface-subtle/70 p-3.5">
              <ReleaseNotesBody notes={notes} />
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
            <span>{t.modals.updateOpenRelease}</span>
          </Button>

          <div className="flex flex-wrap items-center gap-2">
            {u.status === "available" && (
              <>
                <Button type="button" variant="outline" size="sm" onClick={onClose}>
                  {t.close}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  className="gap-1.5"
                  onClick={() => void startUpdateDownload()}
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
                  variant="outline"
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
                  variant="outline"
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
                <Button
                  type="button"
                  variant="outline"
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
                <span>
                  {interpolate(t.modals.updateInstallingTitle, { version: u.version })}
                </span>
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

            {(u.status === "idle" || u.status === "checking" || u.status === "up_to_date") && (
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