import { useRef, useState } from "react";
import { Loader2 } from "lucide-react";
import type {
  OfficialLoginCompleteResult,
  PublicAccount,
} from "@shared/types";
import { useI18n } from "../lib/i18n";
import { formatHealthBadge } from "../lib/format";
import {
  OfficialLoginFlow,
  type OfficialLoginFlowHandle,
  type OfficialLoginFlowState,
} from "./OfficialLoginFlow";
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

interface ReloginModalProps {
  account: PublicAccount;
  suspended?: boolean;
  onCompleted: (result: OfficialLoginCompleteResult) => void;
  onClose: () => void;
}

export function ReloginModal({
  account,
  suspended = false,
  onCompleted,
  onClose,
}: ReloginModalProps) {
  const { t } = useI18n();
  const [flowState, setFlowState] = useState<OfficialLoginFlowState>({
    hasSession: false,
    canComplete: false,
    busy: null,
  });
  const flowRef = useRef<OfficialLoginFlowHandle | null>(null);

  const busy = flowState.busy !== null;
  const healthBadge =
    account.healthStatus !== "healthy" && account.healthStatus !== "unchecked"
      ? formatHealthBadge(account.healthStatus)
      : null;

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    void flowRef.current?.submit();
  }

  return (
    <Dialog
      open={!suspended}
      onOpenChange={(open) => !open && !suspended && !busy && onClose()}
    >
      <DialogContent className="max-w-[540px] max-h-[min(640px,88dvh)]" busy={busy}>
        <form onSubmit={handleSubmit} className="flex min-h-0 flex-col">
          <DialogHeader>
            <div className="flex flex-wrap items-center gap-2">
              <DialogTitle>{t.modals.reloginTitle}</DialogTitle>
              {healthBadge && (
                <Badge variant={healthBadge.variant} className="h-[18px] px-1.5 text-[10px]">
                  {t.health[account.healthStatus]}
                </Badge>
              )}
            </div>
            <span className="wrap-anywhere font-mono text-[11px] text-muted-foreground">
              {account.email}
            </span>
          </DialogHeader>

          <DialogBody>
            <OfficialLoginFlow
              mode="relogin"
              account={account}
              proxyOverride={account.proxy}
              flowRef={flowRef}
              onStateChange={setFlowState}
              onCompleted={(result) => {
                onCompleted(result);
                onClose();
              }}
            />
          </DialogBody>

          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              className="min-w-[76px]"
              disabled={busy}
              onClick={onClose}
            >
              {t.cancel}
            </Button>
            <Button
              type="submit"
              variant="default"
              className="min-w-[96px]"
              disabled={busy || (flowState.hasSession && !flowState.canComplete)}
              aria-busy={busy}
            >
              {busy && <Loader2 aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />}
              {flowState.busy === "starting"
                ? t.modals.officialLoginGenerating
                : flowState.busy === "completing"
                  ? t.modals.officialLoginCompleting
                  : flowState.hasSession
                    ? t.modals.officialLoginSubmitRelogin
                    : t.modals.officialLoginGenerateLink}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
