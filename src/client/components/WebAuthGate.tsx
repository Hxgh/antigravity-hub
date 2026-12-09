import { useId, useRef, useState } from "react";
import { Eye, EyeOff, KeyRound, Loader2, ShieldCheck } from "lucide-react";
import { clearWebPairingTicket, getWebPairingTicket, loginWithDeviceKey, redeemWebPairing } from "../api";
import { useI18n } from "../lib/i18n";
import { Button } from "./ui/button";
import { Card } from "./ui/card";
import { Input } from "./ui/input";
import { Label } from "./ui/label";
import { Notice } from "./ui/notice";

interface WebAuthGateProps {
  initialError?: string | null;
  onUnlocked: () => void | Promise<void>;
}

export function WebAuthGate({ initialError = null, onUnlocked }: WebAuthGateProps) {
  const { t } = useI18n();
  const [deviceKey, setDeviceKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [pairingTicket, setPairingTicket] = useState(getWebPairingTicket);
  const [busy, setBusy] = useState(false);
  const [submitError, setSubmitError] = useState<string | null | undefined>(undefined);
  const error = submitError === undefined ? initialError : submitError;
  const fieldId = useId();
  const deviceKeyRef = useRef<HTMLInputElement>(null);

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (busy || (!pairingTicket && !deviceKey.trim())) return;
    setSubmitError(null);
    setBusy(true);
    try {
      if (pairingTicket) {
        await redeemWebPairing(pairingTicket);
        setPairingTicket(null);
      } else {
        await loginWithDeviceKey(deviceKey.trim());
        setDeviceKey("");
      }
      await onUnlocked();
    } catch (err) {
      setSubmitError(err instanceof Error ? err.message : String(err));
      requestAnimationFrame(() => deviceKeyRef.current?.focus());
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex min-h-dvh items-center justify-center bg-background p-4">
      <Card className="w-full max-w-sm p-5 shadow-sm sm:p-6">
        <div className="mb-5 flex items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border bg-muted text-foreground">
            <KeyRound className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <h1 className="text-sm font-semibold text-foreground">
              {pairingTicket ? t.modals.webPairConfirm : t.modals.webAuthTitle}
            </h1>
            <p className="text-[11px] text-muted-foreground">
              {pairingTicket ? t.modals.webPairConfirmHint : t.modals.webAuthSubtitle}
            </p>
          </div>
        </div>

        <form onSubmit={handleSubmit} aria-busy={busy} className="space-y-3.5">
          {!pairingTicket && (
            <div className="space-y-1.5">
              <Label htmlFor={`${fieldId}-key`}>{t.modals.webDeviceKeyLabel}</Label>
              <div className="relative">
                <Input
                  ref={deviceKeyRef}
                  id={`${fieldId}-key`}
                  type={showKey ? "text" : "password"}
                  required
                  autoFocus
                  autoComplete="current-password"
                  autoCapitalize="none"
                  spellCheck={false}
                  aria-describedby={error ? `${fieldId}-error` : undefined}
                  disabled={busy}
                  value={deviceKey}
                  onChange={(e) => setDeviceKey(e.target.value)}
                  placeholder={t.modals.webAuthPlaceholder}
                  className="pr-9 font-mono"
                />
                <button
                  type="button"
                  disabled={busy}
                  aria-label={t.modals.webAuthShowKey}
                  aria-pressed={showKey}
                  onClick={() => setShowKey((prev) => !prev)}
                  className="absolute inset-y-0 right-0.5 my-auto grid size-7 place-items-center rounded text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                >
                  {showKey ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                </button>
              </div>
            </div>
          )}

          {error && <Notice id={`${fieldId}-error`} role="alert" variant="error" className="wrap-anywhere">{error}</Notice>}

          <Button
            type="submit"
            variant="brand"
            disabled={busy || (!pairingTicket && !deviceKey.trim())}
            className="w-full"
          >
            {busy ? (
              <Loader2 className="h-3.5 w-3.5 motion-safe:animate-spin" />
            ) : (
              <ShieldCheck className="h-3.5 w-3.5" />
            )}
            {busy ? t.modals.webAuthUnlocking : pairingTicket ? t.modals.webPairAccept : t.modals.webAuthUnlock}
          </Button>
          {pairingTicket && (
            <Button
              type="button"
              variant="ghost"
              disabled={busy}
              className="w-full"
              onClick={() => {
                clearWebPairingTicket();
                setPairingTicket(null);
                setSubmitError(null);
              }}
            >
              {t.modals.webPairUseKey}
            </Button>
          )}
        </form>
      </Card>
    </div>
  );
}
