import { useId, useRef, useState } from "react";
import { AlertTriangle, Loader2 } from "lucide-react";
import { useI18n } from "../lib/i18n";
import { Button } from "./ui/button";
import { Checkbox } from "./ui/checkbox";
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Notice } from "./ui/notice";

interface ConfirmModalProps {
  title: string;
  description: string;
  confirmLabel: string;
  danger?: boolean;
  checkboxLabel?: string;
  defaultChecked?: boolean;
  onCancel: () => void;
  onConfirm: (checked: boolean) => void | Promise<void>;
  onCloseAutoFocus?: (event: Event) => void;
}

export function ConfirmModal({
  title,
  description,
  confirmLabel,
  danger = true,
  checkboxLabel,
  defaultChecked = false,
  onCancel,
  onConfirm,
  onCloseAutoFocus,
}: ConfirmModalProps) {
  const { t } = useI18n();
  const descriptionId = useId();
  const cancelRef = useRef<HTMLButtonElement>(null);
  const busyRef = useRef(false);
  const [checked, setChecked] = useState(defaultChecked);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function handleConfirm() {
    if (busyRef.current) return;
    busyRef.current = true;
    setError(null);
    setBusy(true);
    try {
      await onConfirm(checked);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !busyRef.current && onCancel()}>
      <DialogContent
        className="max-w-[420px]"
        aria-describedby={descriptionId}
        busy={busy}
        onCloseAutoFocus={onCloseAutoFocus}
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          cancelRef.current?.focus();
        }}
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <AlertTriangle
              aria-hidden="true"
              className={`h-4 w-4 ${danger ? "text-destructive" : "text-status-warning"}`}
            />
            {title}
          </DialogTitle>
        </DialogHeader>

        <DialogBody>
          <p id={descriptionId} className="wrap-anywhere leading-relaxed text-muted-foreground">{description}</p>
          {checkboxLabel && (
            <label className="flex cursor-pointer items-center gap-2 rounded-md border bg-muted/40 px-3 py-2 text-foreground">
              <Checkbox
                checked={checked}
                disabled={busy}
                onCheckedChange={(v) => setChecked(v === true)}
              />
              <span>{checkboxLabel}</span>
            </label>
          )}
          {error && <Notice role="alert" variant="error">{error}</Notice>}
        </DialogBody>

        <DialogFooter>
          <Button
            ref={cancelRef}
            type="button"
            variant="outline"
            className="min-w-[76px]"
            disabled={busy}
            onClick={onCancel}
          >
            {t.cancel}
          </Button>
          <Button
            type="button"
            variant={danger ? "destructive" : "brand"}
            className="min-w-[76px]"
            disabled={busy}
            aria-busy={busy}
            onClick={handleConfirm}
          >
            {busy && <Loader2 aria-hidden="true" className="motion-safe:animate-spin" />}
            {busy ? t.modals.processing : confirmLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
