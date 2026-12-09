import type { MouseEvent } from "react";
import { Check, Copy, Link2, Loader2, Play, Square } from "lucide-react";
import type { WebServerStatus } from "@shared/types";
import { useI18n } from "../../lib/i18n";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import { Notice } from "../ui/notice";
import { Switch } from "../ui/switch";
import { SettingGroup, SettingHeader, SettingRow } from "../SettingPrimitives";

export interface WebAddressOption {
  address: string;
  title: string;
  field: string;
}

interface WebAccessSectionProps {
  sectionRef: (el: HTMLElement | null) => void;
  isDesktop: boolean;
  ws: WebServerStatus;
  busyAction: string | null;
  wsAutoStart: boolean;
  onWsAutoStartChange: (checked: boolean) => void;
  wsAllowLan: boolean;
  onAllowLanToggle: (checked: boolean) => void;
  wsBindHost: string;
  onWsBindHostChange: (value: string) => void;
  bindHostError: string | null;
  validBindHost: boolean;
  wsPort: string;
  onWsPortChange: (value: string) => void;
  webAddresses: WebAddressOption[];
  currentOrigin: string | null;
  copiedField: string | null;
  onToggleWebServer: (e: MouseEvent<HTMLButtonElement>) => void;
  onPairWebAddress: (address: string) => void;
  onMarkCopied: (field: string, value: string) => void;
  onSignOutWeb: () => void;
}

export function WebAccessSection({
  sectionRef,
  isDesktop,
  ws,
  busyAction,
  wsAutoStart,
  onWsAutoStartChange,
  wsAllowLan,
  onAllowLanToggle,
  wsBindHost,
  onWsBindHostChange,
  bindHostError,
  validBindHost,
  wsPort,
  onWsPortChange,
  webAddresses,
  currentOrigin,
  copiedField,
  onToggleWebServer,
  onPairWebAddress,
  onMarkCopied,
  onSignOutWeb,
}: WebAccessSectionProps) {
  const { t } = useI18n();

  return (
    <section ref={sectionRef} className="space-y-3">
      <SettingHeader title={t.modals.settingsNavWeb} />

      <SettingGroup>
        <SettingRow
          title={t.modals.webServerEnableLabel}
          description={
            wsAllowLan ? t.modals.webServerLanSecurityHint : t.modals.webServerLocalOnlyHint
          }
          badge={
            <Badge variant={ws.running ? "success" : "secondary"}>
              {ws.running ? t.modals.webServerRunning : t.modals.webServerStopped}
            </Badge>
          }
        >
          {isDesktop && (
            <Button
              type="button"
              size="sm"
              variant={ws.running ? "outline" : "default"}
              disabled={Boolean(busyAction)}
              onClick={onToggleWebServer}
            >
              {busyAction === "toggleWs" ? (
                <Loader2 className="h-3.5 w-3.5 motion-safe:animate-spin" />
              ) : ws.running ? (
                <Square className="h-3 w-3" />
              ) : (
                <Play className="h-3 w-3" />
              )}
              {ws.running ? t.modals.webServerStop : t.modals.webServerStart}
            </Button>
          )}
        </SettingRow>

        <SettingRow
          title={t.modals.webServerAutoStart}
          titleControl={
            <Switch
              aria-label={t.modals.webServerAutoStart}
              checked={wsAutoStart}
              disabled={Boolean(busyAction)}
              onCheckedChange={onWsAutoStartChange}
            />
          }
        />

        <SettingRow
          title={t.modals.webServerAllowLan}
          description={!isDesktop ? t.modals.webServerBindDesktopOnly : undefined}
          titleControl={
            <Switch
              aria-label={t.modals.webServerAllowLan}
              checked={wsAllowLan}
              disabled={!isDesktop || Boolean(busyAction)}
              onCheckedChange={onAllowLanToggle}
            />
          }
        />

        <SettingRow
          title={t.modals.webServerBindHost}
          description={
            !isDesktop
              ? t.modals.webServerBindDesktopOnly
              : (bindHostError ??
                (wsAllowLan
                  ? t.modals.webServerBindHostHintLan
                  : t.modals.webServerBindHostHintLocal))
          }
          titleControl={
            <Input
              type="text"
              required
              spellCheck={false}
              autoCapitalize="none"
              aria-label={t.modals.webServerBindHost}
              aria-invalid={isDesktop && !validBindHost}
              value={wsBindHost}
              disabled={!isDesktop || Boolean(busyAction)}
              placeholder={wsAllowLan ? "0.0.0.0" : "127.0.0.1"}
              onChange={(e) => onWsBindHostChange(e.target.value)}
              className="w-36 shrink-0 font-mono"
            />
          }
        />

        <SettingRow
          title={t.modals.webServerPort}
          titleControl={
            <Input
              type="number"
              min={1}
              max={65535}
              step={1}
              required
              aria-label={t.modals.webServerPort}
              value={wsPort}
              disabled={!isDesktop || Boolean(busyAction)}
              onChange={(e) => onWsPortChange(e.target.value)}
              className="w-24 shrink-0 font-mono tabular-nums"
            />
          }
        />
      </SettingGroup>

      {((ws.running && webAddresses.length > 0) || !isDesktop) && (
        <SettingGroup title={t.modals.webConnectionTitle}>
          {ws.running &&
            webAddresses.map(({ address, title, field }) => (
              <SettingRow key={field} title={title} description={address} monoDescription>
                {!isDesktop &&
                  currentOrigin !== new URL(address).origin &&
                  window.location.protocol !== "https:" && (
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={Boolean(busyAction)}
                      title={t.modals.webPairActionHint}
                      onClick={() => onPairWebAddress(address)}
                    >
                      <Link2 className="h-3.5 w-3.5" />
                      {t.modals.webPairSwitch}
                    </Button>
                  )}
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="min-w-[74px]"
                  onClick={() => onMarkCopied(field, address)}
                >
                  {copiedField === field ? (
                    <Check className="h-3.5 w-3.5 text-status-success" />
                  ) : (
                    <Copy className="h-3.5 w-3.5" />
                  )}
                  {copiedField === field ? t.copied : t.copy}
                </Button>
              </SettingRow>
            ))}
          {!isDesktop && (
            <SettingRow title={t.modals.webAuthCurrentSession}>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={Boolean(busyAction)}
                onClick={onSignOutWeb}
              >
                {t.modals.webAuthSignOut}
              </Button>
            </SettingRow>
          )}
        </SettingGroup>
      )}

      {ws.lastError && (
        <Notice role="alert" variant="error" className="wrap-anywhere">
          {ws.lastError}
        </Notice>
      )}
    </section>
  );
}
