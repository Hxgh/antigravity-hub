import { useEffect, useRef, useState } from "react";
import { Loader2 } from "lucide-react";
import type { ExportResult } from "@shared/types";
import { exportPool, saveExportJsonFile } from "../api";
import { copyTextToClipboard } from "../lib/clipboard";
import { interpolate, useI18n } from "../lib/i18n";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Notice } from "./ui/notice";

interface ExportModalProps {
  accountIds: string[];
  accountEmail?: string;
  onClose: () => void;
  onNotice: (msg: string) => void;
}

export function ExportModal({
  accountIds,
  accountEmail,
  onClose,
  onNotice,
}: ExportModalProps) {
  const { t } = useI18n();
  const [result, setResult] = useState<ExportResult | null>(null);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"load" | "save" | "copy" | null>(null);
  const busyRef = useRef(false);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(() => () => clearTimeout(copyTimerRef.current), []);

  async function handleAction(action: NonNullable<typeof busy>, perform: () => Promise<void>) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(action);
    setError(null);
    try {
      await perform();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      busyRef.current = false;
      setBusy(null);
    }
  }

  async function handleLoadExport() {
    await handleAction("load", async () => {
      setResult(await exportPool({
        accountIds,
        format: "cockpit",
        includeSecrets: true,
        confirmedSecretExport: true,
      }));
    });
  }

  async function handleSaveFile() {
    if (!result) return;
    await handleAction("save", async () => {
      const saved = await saveExportJsonFile(result.suggestedFilename, result.json);
      if (saved) {
        onNotice(interpolate(t.toasts.exportedCount, { count: result.accountCount }));
        onClose();
      }
    });
  }

  async function handleCopy() {
    if (!result) return;
    await handleAction("copy", async () => {
      if (!(await copyTextToClipboard(result.json))) {
        setError(t.modals.exportCopyFailed);
        return;
      }
      setCopied(true);
      onNotice(t.copied);
      clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => setCopied(false), 1500);
    });
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !busyRef.current && onClose()}>
      <DialogContent className="max-w-[640px] max-h-[min(640px,88dvh)]" busy={busy !== null}>
        <DialogHeader>
          <div className="flex flex-wrap items-center gap-2">
            <DialogTitle>{t.modals.exportTitle}</DialogTitle>
            <Badge variant="outline">{t.unifiedJsonBadge}</Badge>
          </div>
          <span className="wrap-anywhere font-mono text-[11px] text-muted-foreground">
            {accountEmail ?? interpolate(t.modals.accountCount, { count: accountIds.length })}
          </span>
        </DialogHeader>

        <DialogBody>
          {!result && <Notice variant="warn">{t.modals.exportCredentialsHint}</Notice>}
          {error && <Notice role="alert" variant="error">{error}</Notice>}
          {result && (
            <pre
              tabIndex={0}
              aria-label={t.unifiedJsonBadge}
              className="max-h-[380px] overflow-auto rounded-lg border bg-surface-subtle p-3 font-mono text-[11px] leading-relaxed text-foreground focus-visible:outline-2 focus-visible:outline-ring"
            >
              {result.json}
            </pre>
          )}
        </DialogBody>

        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            className="min-w-[76px]"
            disabled={busy !== null}
            onClick={onClose}
          >
            {t.close}
          </Button>
          {result ? (
            <>
              <Button
                type="button"
                variant="outline"
                className="min-w-[76px]"
                disabled={busy !== null}
                aria-busy={busy === "copy"}
                onClick={handleCopy}
              >
                {busy === "copy" && <Loader2 aria-hidden="true" className="motion-safe:animate-spin" />}
                {copied ? t.copied : t.copy}
              </Button>
              <Button
                type="button"
                variant="default"
                className="min-w-[76px]"
                disabled={busy !== null}
                aria-busy={busy === "save"}
                onClick={handleSaveFile}
              >
                {busy === "save" && <Loader2 aria-hidden="true" className="motion-safe:animate-spin" />}
                {t.save}
              </Button>
            </>
          ) : (
            <Button
              type="button"
              variant="default"
              disabled={busy !== null}
              aria-busy={busy === "load"}
              onClick={handleLoadExport}
            >
              {busy === "load" && <Loader2 aria-hidden="true" className="motion-safe:animate-spin" />}
              {busy === "load" ? t.loading : t.modals.exportReveal}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
