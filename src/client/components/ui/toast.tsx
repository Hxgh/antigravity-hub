import { useEffect, useState } from "react";
import { AlertCircle, CheckCircle2, Loader2, X } from "lucide-react";
import { createPortal } from "react-dom";
import { cn } from "../../lib/utils";

export interface ToastItem {
  id: string;
  kind: "info" | "error";
  text: string;
}

export interface ToastElapsedClock {
  baseMs: number;
  syncedAtMs: number;
}

export interface ToastProgressItem {
  id: string;
  label: string;
  detail?: string;
  detailSuffix?: string;
  detailTitle?: string;
  trailing?: string;
  elapsed?: ToastElapsedClock;
}

function LiveElapsedText({ baseMs, syncedAtMs }: ToastElapsedClock) {
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 100);
    return () => window.clearInterval(id);
  }, [baseMs, syncedAtMs]);

  const totalMs = Math.max(0, baseMs + Math.max(0, nowMs - syncedAtMs));
  return <>{`${(totalMs / 1000).toFixed(1)}s`}</>;
}

interface ToastViewportProps {
  toasts: ToastItem[];
  progressText?: string | null;
  progressItems?: ToastProgressItem[];
  closeLabel: string;
  onDismiss: (id: string) => void;
}

export function ProgressToastBanner({ item }: { item: ToastProgressItem }) {
  return (
    <div
      aria-hidden="true"
      className="ah-toast-in flex w-full items-center gap-2 rounded-lg border border-border bg-popover px-3 py-2 text-xs text-popover-foreground shadow-lg"
    >
      <Loader2 className="h-3.5 w-3.5 shrink-0 text-muted-foreground motion-safe:animate-spin" />
      <div className="flex min-w-0 flex-1 items-center gap-1.5 whitespace-nowrap">
        <span className={cn("tabular-nums", item.detail ? "shrink-0 truncate max-w-[56%]" : "min-w-0 truncate")}>
          {item.label}
        </span>
        {item.detail && (
          <>
            <span aria-hidden="true" className="shrink-0 text-muted-foreground">·</span>
            <span
              className="flex min-w-0 flex-1 items-center gap-1 text-muted-foreground"
              title={item.detailTitle ?? (item.detailSuffix ? `${item.detail} ${item.detailSuffix}` : item.detail)}
            >
              <span className="min-w-0 truncate">{item.detail}</span>
              {item.detailSuffix && (
                <span className="shrink-0 whitespace-nowrap">{item.detailSuffix}</span>
              )}
            </span>
          </>
        )}
      </div>
      {(item.elapsed || item.trailing) && (
        <span className="shrink-0 font-mono text-[11px] tabular-nums text-muted-foreground">
          {item.elapsed ? (
            <LiveElapsedText baseMs={item.elapsed.baseMs} syncedAtMs={item.elapsed.syncedAtMs} />
          ) : (
            item.trailing
          )}
        </span>
      )}
    </div>
  );
}

export function ToastViewport({
  toasts,
  progressText,
  progressItems,
  closeLabel,
  onDismiss,
}: ToastViewportProps) {
  if (typeof document === "undefined") return null;

  const visualProgress =
    progressItems && progressItems.length > 0
      ? progressItems
      : progressText
        ? [{ id: "legacy-progress", label: progressText }]
        : [];

  return createPortal(
    <div
      data-ah-toast-viewport=""
      className="pointer-events-none fixed right-[var(--gutter)] bottom-[calc(2.75rem+env(safe-area-inset-bottom))] z-[60] flex w-[min(400px,calc(100vw-2*var(--gutter)))] flex-col items-end gap-2"
    >
      <span role="status" aria-live="polite" className="sr-only">{progressText}</span>
      {visualProgress.map((item) => (
        <ProgressToastBanner key={item.id} item={item} />
      ))}

      <span role="status" aria-live="polite" className="sr-only">
        {toasts.findLast((item) => item.kind === "info")?.text}
      </span>
      <span aria-live="assertive" aria-atomic="true" className="sr-only">
        {toasts.findLast((item) => item.kind === "error")?.text}
      </span>
      {toasts.map((item) => {
        const isError = item.kind === "error";
        return (
          <div
            key={item.id}
            className={cn(
              "ah-toast-in pointer-events-auto flex w-full items-start gap-2 rounded-lg border bg-popover px-3 py-2 text-xs shadow-lg",
              isError
                ? "border-rose-500/35 text-rose-700 dark:text-rose-300"
                : "border-border text-popover-foreground"
            )}
          >
            {isError ? (
              <AlertCircle aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-status-danger" />
            ) : (
              <CheckCircle2 aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-status-success" />
            )}
            <span className="min-w-0 flex-1 leading-relaxed [overflow-wrap:anywhere]">{item.text}</span>
            <button
              type="button"
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => onDismiss(item.id)}
              aria-label={closeLabel}
              className="inline-flex size-6 shrink-0 items-center justify-center rounded text-muted-foreground transition-colors hover:bg-soft hover:text-foreground"
            >
              <X aria-hidden="true" className="h-3 w-3" />
            </button>
          </div>
        );
      })}
    </div>,
    document.body
  );
}
