import type { RefObject } from "react";
import {
  Check,
  Copy,
  KeyRound,
  Laptop,
  Link2,
  Loader2,
  Plus,
  RotateCw,
  ShieldAlert,
  Smartphone,
  Trash2,
} from "lucide-react";
import type { AuthorizedDeviceInfo, WebServerStatus } from "@shared/types";
import { formatShortTime } from "../../lib/format";
import { interpolate, useI18n } from "../../lib/i18n";
import { cn } from "../../lib/utils";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import { SettingGroup, SettingHeader, SettingRow } from "../SettingPrimitives";
import type { WebAddressOption } from "./WebAccessSection";

export interface RevealedDeviceKey {
  deviceId: string;
  deviceName: string;
  deviceKey: string;
}

interface AuthorizedDevicesSectionProps {
  sectionRef: (el: HTMLElement | null) => void;
  isDesktop: boolean;
  ws: WebServerStatus;
  busyAction: string | null;
  addingDevice: boolean;
  onToggleAddingDevice: () => void;
  onCancelAddingDevice: () => void;
  newDeviceName: string;
  onNewDeviceNameChange: (value: string) => void;
  newDeviceInputRef: RefObject<HTMLInputElement | null>;
  onCreateDevice: () => void;
  revealedKey: RevealedDeviceKey | null;
  onDismissRevealedKey: () => void;
  webAddresses: WebAddressOption[];
  copiedField: string | null;
  onMarkCopied: (field: string, value: string) => void;
  onPairWebAddress: (address: string, deviceId: string) => void;
  onRequestRevokeAll: (trigger: HTMLButtonElement) => void;
  onRequestRotateDeviceKey: (device: AuthorizedDeviceInfo, trigger: HTMLButtonElement) => void;
  onRequestRevokeDevice: (device: AuthorizedDeviceInfo, trigger: HTMLButtonElement) => void;
  onSignOutWeb: () => void;
}

/** Responsive authorized-device row that avoids squeezing metadata beside actions at narrow widths. */
function AuthorizedDeviceRow({
  dev,
  isDesktop,
  busyAction,
  onRequestRotateDeviceKey,
  onRequestRevokeDevice,
  onSignOutWeb,
}: {
  dev: AuthorizedDeviceInfo;
  isDesktop: boolean;
  busyAction: string | null;
  onRequestRotateDeviceKey: (device: AuthorizedDeviceInfo, trigger: HTMLButtonElement) => void;
  onRequestRevokeDevice: (device: AuthorizedDeviceInfo, trigger: HTMLButtonElement) => void;
  onSignOutWeb: () => void;
}) {
  const { t, locale } = useI18n();
  const isMobile = /iphone|ipad|android/i.test(dev.userAgent);
  const hasActions = isDesktop || dev.isCurrent;
  const endpoint = dev.remoteIp || "local";

  return (
    <div className="@container px-3.5 py-2.5 text-xs">
      {/* Narrow (<350px) stacks title/meta/actions; mid (350-459px) pairs title+actions above full-width metadata; wide (>=460px) centers actions on the right. */}
      <div
        className={cn(
          "grid grid-cols-1 gap-y-1.5",
          hasActions &&
            "@[350px]:grid-cols-[minmax(0,1fr)_auto] @[350px]:items-center @[350px]:gap-x-3 @[460px]:grid-rows-[auto_auto] @[460px]:gap-y-0.5"
        )}
      >
        <div
          className={cn(
            "flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1",
            hasActions && "@[350px]:col-start-1 @[350px]:row-start-1"
          )}
        >
          <span className="min-w-0 wrap-anywhere font-medium text-foreground">
            {dev.deviceName}
          </span>
          <span className="inline-flex flex-wrap items-center gap-1.5">
            {isMobile ? (
              <Smartphone className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
            ) : (
              <Laptop className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
            )}
            {dev.isCurrent && (
              <Badge variant="success">{t.modals.webServerCurrentDevice}</Badge>
            )}
            {!dev.lastSeenAt && (
              <Badge variant="secondary">{t.modals.webDevicePendingConnect}</Badge>
            )}
          </span>
        </div>

        <div
          className={cn(
            "flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[11px] leading-snug text-muted-foreground",
            hasActions &&
              "@[350px]:col-span-2 @[350px]:col-start-1 @[350px]:row-start-2 @[460px]:col-span-1"
          )}
        >
          {dev.hasKey ? (
            <code className="max-w-full wrap-anywhere rounded bg-muted/70 px-1.5 py-px font-mono text-[10.5px] text-foreground/85">
              {dev.keyPreview}
            </code>
          ) : (
            <span className="shrink-0">{t.modals.webDeviceLegacySession}</span>
          )}
          {dev.lastSeenAt ? (
            <>
              <span className="min-w-0 wrap-anywhere font-mono tabular-nums">
                {endpoint}
              </span>
              <span className="shrink-0 whitespace-nowrap tabular-nums">
                {formatShortTime(dev.lastSeenAt, locale)}
              </span>
            </>
          ) : (
            <span className="shrink-0">{t.modals.webDeviceNeverConnected}</span>
          )}
          {dev.activeSessions > 1 && (
            <span className="shrink-0 whitespace-nowrap">
              {interpolate(t.modals.webDeviceSessionCount, { count: dev.activeSessions })}
            </span>
          )}
        </div>

        {hasActions && (
          <div className="flex flex-wrap items-center justify-end gap-1 @[350px]:col-start-2 @[350px]:row-start-1 @[350px]:flex-nowrap @[460px]:row-span-2">
            {isDesktop ? (
              <>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={Boolean(busyAction)}
                  title={t.modals.webServerRotateKey}
                  onClick={(e) => onRequestRotateDeviceKey(dev, e.currentTarget)}
                  className="h-7 px-2"
                >
                  {busyAction === `rotate-${dev.deviceId}` ? (
                    <Loader2 className="h-3 w-3 motion-safe:animate-spin" />
                  ) : (
                    <RotateCw className="h-3 w-3" />
                  )}
                  {t.modals.webServerRotateShort}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={Boolean(busyAction)}
                  onClick={(e) => onRequestRevokeDevice(dev, e.currentTarget)}
                  className="h-7 px-2 text-destructive hover:text-destructive"
                >
                  <Trash2 className="h-3 w-3" />
                  {t.modals.webServerRevokeDevice}
                </Button>
              </>
            ) : (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={Boolean(busyAction)}
                onClick={onSignOutWeb}
              >
                {t.modals.webAuthSignOut}
              </Button>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

export function AuthorizedDevicesSection({
  sectionRef,
  isDesktop,
  ws,
  busyAction,
  addingDevice,
  onToggleAddingDevice,
  onCancelAddingDevice,
  newDeviceName,
  onNewDeviceNameChange,
  newDeviceInputRef,
  onCreateDevice,
  revealedKey,
  onDismissRevealedKey,
  webAddresses,
  copiedField,
  onMarkCopied,
  onPairWebAddress,
  onRequestRevokeAll,
  onRequestRotateDeviceKey,
  onRequestRevokeDevice,
  onSignOutWeb,
}: AuthorizedDevicesSectionProps) {
  const { t } = useI18n();

  return (
    <section ref={sectionRef} className="space-y-3">
      <SettingHeader
        title={`${t.modals.webServerConnectedDevices} (${ws.devices.length + 1})`}
        action={
          isDesktop ? (
            <div className="flex max-w-full flex-wrap items-center gap-1.5">
              {!addingDevice && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={Boolean(busyAction)}
                  onClick={onToggleAddingDevice}
                >
                  <Plus className="h-3.5 w-3.5" />
                  {t.modals.webDeviceAdd}
                </Button>
              )}
              {ws.devices.length > 0 && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="text-destructive hover:text-destructive"
                  disabled={Boolean(busyAction)}
                  onClick={(e) => onRequestRevokeAll(e.currentTarget)}
                >
                  <ShieldAlert className="h-3 w-3" />
                  {t.modals.webServerRevokeAll}
                </Button>
              )}
            </div>
          ) : null
        }
      />

      {isDesktop && addingDevice && (
        <div className="flex flex-wrap items-center gap-2 rounded-lg border bg-card p-3">
          <Input
            ref={newDeviceInputRef}
            type="text"
            value={newDeviceName}
            disabled={Boolean(busyAction)}
            onChange={(e) => onNewDeviceNameChange(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                onCreateDevice();
              } else if (e.key === "Escape") {
                e.preventDefault();
                onCancelAddingDevice();
              }
            }}
            placeholder={t.modals.webDeviceNamePlaceholder}
            className="min-w-0 flex-1 basis-40"
          />
          <Button
            type="button"
            variant="default"
            size="sm"
            disabled={Boolean(busyAction)}
            onClick={onCreateDevice}
          >
            {busyAction === "createDevice" ? (
              <Loader2 className="h-3.5 w-3.5 motion-safe:animate-spin" />
            ) : (
              <KeyRound className="h-3.5 w-3.5" />
            )}
            {t.modals.webDeviceCreateSubmit}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={Boolean(busyAction)}
            onClick={onCancelAddingDevice}
          >
            {t.cancel}
          </Button>
        </div>
      )}

      {isDesktop && revealedKey && (
        <div className="space-y-2.5 rounded-lg border bg-card p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              <KeyRound className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <span className="min-w-0 wrap-anywhere font-medium text-foreground">
                {interpolate(t.modals.webDeviceKeyOnceTitle, { name: revealedKey.deviceName })}
              </span>
              <Badge variant="warning">{t.modals.webDeviceKeyOnceBadge}</Badge>
            </div>
            <Button type="button" variant="ghost" size="sm" onClick={onDismissRevealedKey}>
              {t.modals.webDeviceKeyOnceDismiss}
            </Button>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <code className="min-w-0 flex-1 select-all break-all rounded-md border bg-muted/60 px-2.5 py-1.5 font-mono text-[11px] text-foreground">
              {revealedKey.deviceKey}
            </code>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => onMarkCopied(`devkey-${revealedKey.deviceId}`, revealedKey.deviceKey)}
            >
              {copiedField === `devkey-${revealedKey.deviceId}` ? (
                <Check className="h-3.5 w-3.5 text-status-success" />
              ) : (
                <Copy className="h-3.5 w-3.5" />
              )}
              {copiedField === `devkey-${revealedKey.deviceId}`
                ? t.copied
                : t.modals.webDeviceCopyKey}
            </Button>
          </div>
          {ws.running && webAddresses.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5">
              {webAddresses.map(({ address, title, field }) => {
                const pairField = `pair-${revealedKey.deviceId}-${address}`;
                return (
                  <Button
                    key={field}
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={Boolean(busyAction)}
                    title={t.modals.webPairActionHint}
                    onClick={() => onPairWebAddress(address, revealedKey.deviceId)}
                  >
                    {copiedField === pairField ? (
                      <Check className="h-3.5 w-3.5 text-status-success" />
                    ) : (
                      <Link2 className="h-3.5 w-3.5" />
                    )}
                    {copiedField === pairField ? t.copied : `${t.modals.webPairCopy} · ${title}`}
                  </Button>
                );
              })}
            </div>
          )}
          <p className="text-[11px] leading-relaxed text-muted-foreground">
            {t.modals.webDeviceKeyOnceHint}
          </p>
        </div>
      )}

      {!isDesktop && (
        <p className="text-[11px] text-muted-foreground">{t.modals.webDeviceManageDesktopOnly}</p>
      )}

      <SettingGroup>
        <SettingRow
          title={t.modals.webDeviceBuiltinTitle}
          description={t.modals.webDeviceBuiltinDesc}
          badge={
            <span className="inline-flex flex-wrap items-center gap-1.5">
              <Laptop className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <Badge variant="secondary">{t.modals.webDeviceBuiltinBadge}</Badge>
              {isDesktop && <Badge variant="success">{t.modals.webServerCurrentDevice}</Badge>}
            </span>
          }
        />

        {ws.devices.length === 0 ? (
          <div className="px-4 py-6 text-center text-xs text-muted-foreground">
            {isDesktop ? t.modals.webServerNoDevices : t.modals.webDeviceNoExternalWeb}
          </div>
        ) : (
          ws.devices.map((dev) => (
            <AuthorizedDeviceRow
              key={dev.deviceId}
              dev={dev}
              isDesktop={isDesktop}
              busyAction={busyAction}
              onRequestRotateDeviceKey={onRequestRotateDeviceKey}
              onRequestRevokeDevice={onRequestRevokeDevice}
              onSignOutWeb={onSignOutWeb}
            />
          ))
        )}
      </SettingGroup>
    </section>
  );
}
