import { useRef } from "react";
import {
  Activity,
  Check,
  CircleAlert,
  Clock3,
  Copy,
  Download,
  Loader2,
  LogIn,
  Pause,
  RotateCcw,
  Settings2,
  Terminal,
  Trash2,
} from "lucide-react";
import type { AccountHealthStatus, ProbeAccountProgressStatus, PublicAccount } from "@shared/types";
import { formatIssueText, getQuotaIssue } from "../lib/account-issue";
import { interpolate, useI18n } from "../lib/i18n";
import { useCopyFeedback } from "../lib/use-copy-feedback";
import { TargetBadge, TargetMark } from "../lib/targets";
import { cn } from "../lib/utils";
import {
  emailsMatch,
  formatCompactReset,
  formatHealthBadge,
  formatQuotaGroupName,
  formatQuotaWindowLabel,
  formatRelativeReset,
  formatShortTime,
  formatTierBadge,
  quotaBarColor,
  quotaBarOpacity,
  quotaTextOpacity,
  resolveAccountModelCatalog,
  sortQuotaBuckets,
} from "../lib/format";
import { IconMore, IconRefresh } from "./Icons";
import { Badge } from "./ui/badge";
import { Card } from "./ui/card";
import { Checkbox } from "./ui/checkbox";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { Switch } from "./ui/switch";
import { TableCell, TableRow } from "./ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "./ui/tooltip";

export type QuotaRefreshStatus = "queued" | "usage" | "models" | "done" | "error" | "incomplete";

export interface AccountItemProps {
  account: PublicAccount;
  agyCliActiveEmail?: string | null;
  nowMs?: number;
  selected: boolean;
  busyAction?: string | null;
  quotaStatus?: QuotaRefreshStatus;
  probeStatus?: ProbeAccountProgressStatus;
  quotaRefreshLocked?: boolean;
  onToggleSelect: (id: string) => void;
  onRefreshQuota: (id: string) => void;
  onOpenProbe: (account: PublicAccount) => void;
  onOpenConfig: (account: PublicAccount, section?: "base" | "t3") => void;
  onExportSingle: (account: PublicAccount) => void;
  onToggleT3Enabled: (accountId: string, instanceId: string, enabled: boolean) => void;
  onToggleDisabled?: (account: PublicAccount, disabled: boolean) => void;
  onSetCliDefault: (account: PublicAccount) => void;
  onRelogin?: (account: PublicAccount) => void;
  onDelete: (account: PublicAccount) => void;
}

export function isIssueHealthStatus(status: AccountHealthStatus): boolean {
  return (
    status === "tos_violation" ||
    status === "validation_required" ||
    status === "auth_expired" ||
    status === "rate_limited" ||
    status === "proxy_error" ||
    status === "error"
  );
}

function issueTextClass(status: AccountHealthStatus): string {
  switch (status) {
    case "tos_violation":
    case "error":
      return "text-rose-600 dark:text-rose-400";
    case "validation_required":
    case "auth_expired":
    case "rate_limited":
    case "proxy_error":
      return "text-amber-600 dark:text-amber-400";
    default:
      return "text-foreground";
  }
}

/**
 * Single-line email identity trigger:
 * - Healthy / unchecked / disabled -> crisp monochrome text.
 * - Issue status -> semantic red/amber email name with full diagnostic reason on hover (zero extra icon clutter).
 */
function AccountEmailTrigger({
  account,
  className,
  onClick,
}: {
  account: PublicAccount;
  className?: string;
  onClick: () => void;
}) {
  const { t } = useI18n();
  const hasIssue = isIssueHealthStatus(account.healthStatus);

  const button = (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "inline-flex h-[18px] min-w-0 max-w-full items-center rounded-sm text-left text-[13px] hover:underline",
        hasIssue && issueTextClass(account.healthStatus),
        account.disabled && "text-muted-foreground",
        className
      )}
      title={hasIssue ? undefined : account.email}
    >
      <span className="truncate leading-snug">{account.email}</span>
    </button>
  );

  if (!hasIssue) return button;

  const health = formatHealthBadge(account.healthStatus, t.health);
  const reason = t.healthReason[account.healthStatus] ?? t.healthReason.error;

  return (
    <Tooltip>
      <TooltipTrigger asChild>{button}</TooltipTrigger>
      <TooltipContent align="start">
        <div className="max-w-xs space-y-0.5 text-[11px]">
          <div className={cn("font-medium", issueTextClass(account.healthStatus))}>
            {health.label}
          </div>
          <div className="text-muted-foreground">{reason}</div>
          <div className="font-mono text-[10px] text-muted-foreground/75">{account.email}</div>
        </div>
      </TooltipContent>
    </Tooltip>
  );
}

/**
 * Monochrome T3 Code presence badge:
 * - Not applied to T3 Code -> not rendered at all.
 * - Applied & enabled -> high-contrast solid monochrome mark.
 * - Applied & paused -> subtle muted outline mark.
 */
function T3AppliedBadge({
  account,
  disabled,
  onClick,
}: {
  account: PublicAccount;
  disabled: boolean;
  onClick: () => void;
}) {
  const { t } = useI18n();
  const live = account.t3LiveStatus;
  if (!live.injected) return null;

  const isEnabled = live.enabled;
  const statusTitle = isEnabled ? t.t3LiveActive : t.t3LiveInactive;

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span className="inline-flex shrink-0 items-center">
          <TargetBadge
            targetId="t3"
            state={isEnabled ? "active" : "paused"}
            label={statusTitle}
            disabled={disabled}
            onClick={onClick}
          />
        </span>
      </TooltipTrigger>
      <TooltipContent>
        <div className="space-y-0.5 text-[11px]">
          <div className="font-medium text-foreground">
            {statusTitle}{account.t3ApplyLocked && ` · ${t.t3Apply.lock}`}
          </div>
          {(live.displayName || live.instanceId) && (
            <div className="text-muted-foreground">{live.displayName || live.instanceId}</div>
          )}
        </div>
      </TooltipContent>
    </Tooltip>
  );
}

function CliDefaultBadge() {
  const { t } = useI18n();
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span className="inline-flex shrink-0 items-center">
          <TargetBadge targetId="cli" state="active" label={t.agyCliDefault} />
        </span>
      </TooltipTrigger>
      <TooltipContent>
        <div className="text-[11px] font-medium text-foreground">{t.agyCliDefault}</div>
      </TooltipContent>
    </Tooltip>
  );
}

function AccountSwitch({
  checked,
  label,
  pending,
  blocked,
  onChange,
}: {
  checked: boolean;
  label: string;
  pending: boolean;
  blocked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <span className="relative inline-flex shrink-0">
      <Switch
        checked={checked}
        aria-label={label}
        aria-busy={pending || undefined}
        aria-disabled={blocked || undefined}
        className={cn(blocked && "cursor-default opacity-50")}
        onCheckedChange={(nextChecked) => {
          if (!blocked) onChange(nextChecked);
        }}
      />
      {pending && (
        <Loader2
          aria-hidden="true"
          className="pointer-events-none absolute top-0.5 left-2 h-3 w-3 text-foreground motion-safe:animate-spin"
        />
      )}
    </span>
  );
}

function QuotaSummaryBlock({
  account,
  nowMs,
  compactEmpty = false,
  centerEmpty = false,
  className,
  onRelogin,
}: {
  account: PublicAccount;
  nowMs?: number;
  compactEmpty?: boolean;
  centerEmpty?: boolean;
  className?: string;
  onRelogin?: (account: PublicAccount) => void;
}) {
  const { locale, t } = useI18n();
  const groups = (account.quota?.groups ?? []).filter((g) => g.buckets.length > 0);
  const issue = getQuotaIssue(account);
  const issueText = issue ? formatIssueText(issue) : "";
  const issueLabel = issue && (issue.status === "error" ? t.quotaRefresh.error : t.health[issue.status]);
  const { status: copyStatus, copy: copyIssue } = useCopyFeedback();
  const issueTextRef = useRef<HTMLDivElement>(null);

  async function handleCopyIssue() {
    if (!issueText) return;
    await copyIssue(issueText, { key: "issue", fallbackTarget: issueTextRef.current });
  }

  return (
    <div className={cn("w-full space-y-1.5", className)}>
      {issue && (
        <div className="rounded-md border border-border/70 bg-background/60 px-2 py-1.5 text-left">
          <div className="flex items-center justify-between gap-2">
            <span className={cn("text-[11px] font-medium", issueTextClass(issue.status))}>
              {issueLabel}
            </span>
            <div className="flex shrink-0 items-center gap-1">
              {onRelogin && issue.status === "auth_expired" && (
                  <button
                    type="button"
                    aria-label={`${t.reloginAccount} · ${account.email}`}
                    onClick={() => onRelogin(account)}
                    className="inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[10.5px] font-medium text-foreground/85 transition-colors hover:bg-soft hover:text-foreground"
                  >
                    <LogIn aria-hidden="true" className="size-3" />
                    <span>{t.reloginAccount}</span>
                  </button>
                )}
              {issueText && (
                <button
                  type="button"
                  aria-label={`${t.copy} · ${issueLabel} · ${account.email}`}
                  onClick={() => void handleCopyIssue()}
                  className="inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[10.5px] font-medium text-muted-foreground transition-colors hover:bg-soft hover:text-foreground"
                >
                  {copyStatus === "copied" ? (
                    <Check aria-hidden="true" className="size-3" />
                  ) : (
                    <Copy aria-hidden="true" className="size-3" />
                  )}
                  <span>{copyStatus === "copied" ? t.copied : t.copy}</span>
                </button>
              )}
            </div>
          </div>
          {issueText && (
            <div
              ref={issueTextRef}
              className="mt-1 max-h-14 overflow-y-auto break-all select-all font-mono text-[10.5px] leading-relaxed text-muted-foreground"
            >
              {issueText}
            </div>
          )}
        </div>
      )}
      {groups.length > 0 && (
        <div className="divide-y divide-border/50">
        {groups.map((group, groupIndex) => {
          const orderedBuckets = sortQuotaBuckets(group.buckets);
          const groupLabel = formatQuotaGroupName(group.name);
          const isSingleBucket = orderedBuckets.length === 1;

          return (
            <div
              key={`${group.name}-${groupIndex}`}
              className="grid grid-cols-[80px_minmax(0,1fr)] items-center gap-2 py-1.5 first:pt-0 last:pb-0"
            >
              <span
                className="truncate text-[11px] font-medium text-foreground/85"
                title={group.name}
              >
                {groupLabel}
              </span>

              <div
                className={cn(
                  "grid min-w-0 gap-x-2.5 gap-y-1.5",
                  isSingleBucket ? "grid-cols-1" : "grid-cols-2"
                )}
              >
                {orderedBuckets.map((bucket) => {
                  const fillOpacity = quotaBarOpacity(bucket.remainingPercent);
                  const textOpacity = quotaTextOpacity(bucket.remainingPercent);
                  const windowLabel = formatQuotaWindowLabel(bucket.window, locale);
                  const resetCompact = formatCompactReset(bucket.resetTime, locale, nowMs);
                  return (
                    <Tooltip key={`${group.name}-${bucket.id}`}>
                      <TooltipTrigger asChild>
                        <div className="min-w-0 space-y-1">
                          <div className="flex items-baseline justify-between gap-1 font-mono leading-none tabular-nums">
                            <div className="flex min-w-0 items-baseline gap-1">
                              <span className="shrink-0 text-[10.5px] text-muted-foreground">
                                {windowLabel}
                              </span>
                              {resetCompact && (
                                <span className="truncate text-[9.5px] text-muted-foreground/65">
                                  · {resetCompact}
                                </span>
                              )}
                            </div>
                            <span
                              className="shrink-0 text-[10.5px] font-medium text-foreground motion-safe:transition-opacity motion-safe:duration-300"
                              style={{ opacity: textOpacity }}
                            >
                              {bucket.remainingPercent.toFixed(0)}%
                            </span>
                          </div>
                          <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                            <div
                              className={cn(
                                "h-full rounded-full motion-safe:transition-[width,opacity,background-color] motion-safe:duration-500 motion-safe:ease-out",
                                quotaBarColor(bucket.remainingPercent)
                              )}
                              style={{
                                width: `${Math.max(0, Math.min(100, bucket.remainingPercent))}%`,
                                opacity: fillOpacity,
                              }}
                            />
                          </div>
                        </div>
                      </TooltipTrigger>
                      <TooltipContent>
                        <div className="space-y-0.5 text-[11px]">
                          <div className="font-medium text-foreground">
                            {group.name} ({bucket.window})
                          </div>
                          <div className="text-muted-foreground">
                            {bucket.remainingPercent.toFixed(1)}%
                            {resetCompact && bucket.resetTime
                              ? ` · ${t.resetLabel}: ${formatRelativeReset(bucket.resetTime, locale, nowMs)} (${formatShortTime(bucket.resetTime, locale)})`
                              : ""}
                          </div>
                        </div>
                      </TooltipContent>
                    </Tooltip>
                  );
                })}
              </div>
            </div>
          );
        })}
      </div>
      )}
      {groups.length === 0 && !issue && (
        <span className={cn("block text-[11px] text-muted-foreground", centerEmpty && "text-center")}>
          {compactEmpty ? t.quotaUnfetched : t.emptyQuota}
        </span>
      )}
    </div>
  );
}

function AccountActionCluster({
  account,
  busyAction,
  quotaStatus,
  probeStatus,
  quotaRefreshLocked,
  compact = false,
  onRefreshQuota,
  onOpenProbe,
  onOpenConfig,
  onExportSingle,
  onToggleDisabled,
  onSetCliDefault,
  onRelogin,
  onDelete,
}: Omit<
  AccountItemProps,
  | "selected"
  | "onToggleSelect"
  | "agyCliActiveEmail"
  | "onToggleT3Enabled"
> & { compact?: boolean }) {
  const { locale, t } = useI18n();
  const isRowMutating =
    busyAction === "t3" || busyAction === "cli" || busyAction === "disabled";
  const isProbing = probeStatus === "probing" || busyAction === "probe";
  const isProbeQueued = probeStatus === "queued";
  const isQuotaActive =
    quotaStatus === "queued" || quotaStatus === "usage" || quotaStatus === "models";
  const refreshDisabled =
    isRowMutating || isProbing || isQuotaActive || Boolean(quotaRefreshLocked);
  const cliDefaultDisabled =
    account.disabled ||
    isIssueHealthStatus(account.healthStatus) ||
    !account.hasRefreshToken ||
    isQuotaActive ||
    isProbing;
  const checking = quotaStatus === "usage" || quotaStatus === "models";
  const feedbackStatus = quotaStatus === "error" && account.quota?.lastError ? undefined : quotaStatus;
  const failed = feedbackStatus === "error" || feedbackStatus === "incomplete";
  const refreshTitle = isProbing ? t.probeStatus.probing : t.checkQuota;
  const statusLabel = feedbackStatus ? t.quotaRefresh[feedbackStatus] : undefined;
  const probeLabel = !statusLabel
    ? isProbing
      ? t.probeStatus.probing
      : isProbeQueued
        ? t.probeStatus.queued
        : undefined
    : undefined;
  const lastChecked = account.quota?.checkedAt
    ? interpolate(t.quotaLastChecked, { time: formatShortTime(account.quota.checkedAt, locale) })
    : null;
  const lastTokenActive =
    account.lastTokenRefreshAt && account.lastTokenRefreshAt !== account.quota?.checkedAt
      ? interpolate(t.keepAliveLastActive, {
          time: formatShortTime(account.lastTokenRefreshAt, locale),
        })
      : null;
  let RefreshIcon: typeof IconRefresh | typeof Loader2 = IconRefresh;
  if (checking) RefreshIcon = Loader2;
  else if (quotaStatus === "queued") RefreshIcon = Clock3;
  else if (quotaStatus === "done") RefreshIcon = Check;
  else if (failed) RefreshIcon = CircleAlert;

  return (
    <div className="inline-flex min-w-0 items-center justify-end gap-1">
      {statusLabel ? (
        <span
          aria-hidden="true"
          className={cn(
            "max-w-20 truncate text-[10.5px] leading-tight",
            failed ? "text-rose-600 dark:text-rose-400" : "text-muted-foreground"
          )}
        >
          {statusLabel}
        </span>
      ) : probeLabel ? (
        <span
          aria-hidden="true"
          className="inline-flex max-w-20 items-center gap-1 truncate text-[10.5px] leading-tight text-muted-foreground"
        >
          {isProbing ? (
            <Loader2 className="h-3 w-3 shrink-0 motion-safe:animate-spin" />
          ) : (
            <Clock3 className="h-3 w-3 shrink-0" />
          )}
          <span className="truncate">{probeLabel}</span>
        </span>
      ) : null}
      <Tooltip>
        <TooltipTrigger asChild>
          <button
            type="button"
            className={cn(
              "ah-icon-btn ghost",
              compact && "sm",
              refreshDisabled && "cursor-default",
              refreshDisabled && !isQuotaActive && !statusLabel && "opacity-45"
            )}
            aria-disabled={refreshDisabled || undefined}
            aria-label={`${t.checkQuota} · ${account.email}${statusLabel ? ` · ${statusLabel}` : ""}`}
            aria-busy={checking || undefined}
            onClick={() => {
              if (!refreshDisabled) onRefreshQuota(account.id);
            }}
          >
            <RefreshIcon
              aria-hidden="true"
              className={cn(
                checking && "motion-safe:animate-spin",
                failed && "text-rose-600 dark:text-rose-400"
              )}
            />
          </button>
        </TooltipTrigger>
        <TooltipContent>
          <div>{statusLabel ?? refreshTitle}</div>
          {lastChecked && <div className="text-muted-foreground">{lastChecked}</div>}
          {lastTokenActive && <div className="text-muted-foreground">{lastTokenActive}</div>}
        </TooltipContent>
      </Tooltip>

      <DropdownMenu>
        <Tooltip>
          <TooltipTrigger asChild>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                className={cn("ah-icon-btn ghost", compact && "sm")}
                disabled={isRowMutating}
                aria-label={t.moreActions}
              >
                <IconMore />
              </button>
            </DropdownMenuTrigger>
          </TooltipTrigger>
          <TooltipContent>{t.moreActions}</TooltipContent>
        </Tooltip>

        <DropdownMenuContent align="end" className="w-44">
          <DropdownMenuGroup>
            <DropdownMenuLabel>{t.menuGroupAccount}</DropdownMenuLabel>
            <DropdownMenuItem onSelect={() => onOpenConfig(account, "base")}>
              <Settings2 className="h-3.5 w-3.5 shrink-0" />
              <span>{t.edit}</span>
            </DropdownMenuItem>
            {onRelogin && (
              <DropdownMenuItem onSelect={() => onRelogin(account)}>
                <LogIn className="h-3.5 w-3.5 shrink-0" />
                <span>{t.reloginAccount}</span>
              </DropdownMenuItem>
            )}
            <DropdownMenuItem onSelect={() => onExportSingle(account)}>
              <Download className="h-3.5 w-3.5 shrink-0" />
              <span>{t.exportSingle}</span>
            </DropdownMenuItem>
            {onToggleDisabled && (
              <DropdownMenuItem
                onSelect={() => onToggleDisabled(account, !account.disabled)}
                disabled={isQuotaActive || isProbing}
              >
                {account.disabled ? (
                  <RotateCcw className="h-3.5 w-3.5 shrink-0" />
                ) : (
                  <Pause className="h-3.5 w-3.5 shrink-0" />
                )}
                <span>{account.disabled ? t.poolEnableAction : t.poolDisableAction}</span>
              </DropdownMenuItem>
            )}
          </DropdownMenuGroup>

          <DropdownMenuSeparator />

          <DropdownMenuGroup>
            <DropdownMenuLabel>{t.menuGroupTools}</DropdownMenuLabel>
            <DropdownMenuItem
              onSelect={() => onOpenProbe(account)}
              disabled={isQuotaActive || isProbeQueued}
            >
              <Activity className="h-3.5 w-3.5 shrink-0" />
              <span>{t.probeHealth}</span>
            </DropdownMenuItem>
            <DropdownMenuItem
              onSelect={() => onSetCliDefault(account)}
              disabled={cliDefaultDisabled}
            >
              <Terminal className="h-3.5 w-3.5 shrink-0" />
              <span>{t.setAsCliDefault}</span>
            </DropdownMenuItem>
          </DropdownMenuGroup>

          <DropdownMenuSeparator />

          <DropdownMenuItem
            onSelect={() => onDelete(account)}
            disabled={account.locked || isQuotaActive || isProbing}
            className="text-destructive focus:text-destructive"
          >
            <Trash2 className="h-3.5 w-3.5 shrink-0" />
            <span>{account.locked ? t.modals.unlockToDelete : t.delete}</span>
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

function AccountTierOrModelBadge({ account }: { account: PublicAccount }) {
  const { t } = useI18n();
  const distinctModels =
    account.availableModels.length > 0
      ? resolveAccountModelCatalog(null, account.availableModels)
      : [];
  const tier = account.tier !== "unknown" ? formatTierBadge(account.tier) : null;
  const label =
    tier?.label ??
    (distinctModels.length > 0
      ? interpolate(t.modelsCountLabel, { count: distinctModels.length })
      : null);
  if (!label) return null;

  const badge = (
    <Badge
      variant={tier ? tier.variant : "outline"}
      className={cn(
        "h-[18px] shrink-0 rounded-[5px] px-1.5 text-[10px] leading-none",
        !tier && "text-muted-foreground"
      )}
    >
      {label}
    </Badge>
  );

  if (distinctModels.length === 0) {
    return badge;
  }

  const countText = interpolate(t.modelsCountLabel, {
    count: distinctModels.length,
  });
  const has5hWindow = Boolean(
    account.quota?.groups.some((group) =>
      group.buckets.some((bucket) => bucket.window.toLowerCase() === "5h")
    )
  );
  const channelLabel =
    account.tier === "jio" ||
    (account.tier === "pro" && has5hWindow && distinctModels.length <= 1)
      ? t.modals.tierChannelJio
      : account.tier === "pro" && distinctModels.length > 1
        ? t.modals.tierChannelPixel
        : null;
  const headerTitle = [tier?.label, channelLabel].filter(Boolean).join(" · ") || countText;

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span className="inline-flex shrink-0 cursor-default items-center">{badge}</span>
      </TooltipTrigger>
      <TooltipContent className="max-w-[300px] space-y-1.5 py-2 text-left">
        <div className="flex items-center justify-between gap-3 text-[11px] font-medium text-foreground">
          <span>{headerTitle}</span>
          {tier && <span className="text-muted-foreground tabular-nums">{countText}</span>}
        </div>
        <div className="flex flex-wrap gap-1">
          {distinctModels.map((model) => (
            <span
              key={model.id}
              className="whitespace-nowrap rounded border border-border/70 bg-surface-subtle px-1.5 py-0.5 text-[10.5px] font-normal text-foreground/90"
            >
              {model.name}
            </span>
          ))}
        </div>
      </TooltipContent>
    </Tooltip>
  );
}

/** Clean 5-column table row aligned with Grid Card visual language and capabilities. */
export function AccountCard(props: AccountItemProps) {
  const {
    account,
    agyCliActiveEmail,
    selected,
    busyAction,
    onToggleSelect,
    onOpenConfig,
    onToggleT3Enabled,
  } = props;
  const { t } = useI18n();
  const live = account.t3LiveStatus;
  const isRowMutating =
    busyAction === "t3" || busyAction === "cli" || busyAction === "disabled";
  const isCliDefault =
    Boolean(agyCliActiveEmail) && emailsMatch(agyCliActiveEmail, account.email);

  return (
    <TableRow
      data-state={selected ? "selected" : undefined}
      className={cn(account.disabled && "opacity-85")}
    >
      <TableCell className="w-10 pr-1 align-middle">
        <div className="flex items-center justify-center">
          <Checkbox
            checked={selected}
            onCheckedChange={() => onToggleSelect(account.id)}
            aria-label={interpolate(t.selectAccountLabel, { email: account.email })}
          />
        </div>
      </TableCell>

      <TableCell className="min-w-[200px] max-w-[320px] align-middle">
        <div className="flex min-w-0 items-center gap-1.5">
          <AccountEmailTrigger
            account={account}
            className="font-semibold leading-tight"
            onClick={() => onOpenConfig(account, "base")}
          />
          <AccountTierOrModelBadge account={account} />
          {isCliDefault && <CliDefaultBadge />}
        </div>
      </TableCell>

      <TableCell className="min-w-[260px] w-[38%] align-middle">
        <QuotaSummaryBlock
          account={account}
          nowMs={props.nowMs}
          compactEmpty
          className="max-w-[460px]"
          onRelogin={props.onRelogin}
        />
      </TableCell>

      <TableCell className="w-[96px] align-middle whitespace-nowrap">
        {live.injected && live.instanceId ? (
          <div className="inline-flex items-center gap-2">
            <T3AppliedBadge
              account={account}
              disabled={isRowMutating}
              onClick={() => onOpenConfig(account, "t3")}
            />
            <AccountSwitch
              checked={live.enabled}
              blocked={isRowMutating || (!live.enabled && account.disabled)}
              pending={busyAction === "t3"}
              label={`${t.colT3} · ${account.email}`}
              onChange={(checked) => onToggleT3Enabled(account.id, live.instanceId!, checked)}
            />
          </div>
        ) : (
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                disabled={isRowMutating || account.disabled}
                onClick={() => onOpenConfig(account, "t3")}
                aria-label={`${t.t3Configure} · ${account.email}`}
                className="inline-flex h-6 w-7 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-soft hover:text-foreground disabled:opacity-50"
              >
                <TargetMark targetId="t3" />
              </button>
            </TooltipTrigger>
            <TooltipContent>{t.t3Configure}</TooltipContent>
          </Tooltip>
        )}
      </TableCell>

      <TableCell className="w-[132px] text-right align-middle whitespace-nowrap">
        <AccountActionCluster
          account={account}
          busyAction={busyAction}
          quotaStatus={props.quotaStatus}
          probeStatus={props.probeStatus}
          quotaRefreshLocked={props.quotaRefreshLocked}
          onRefreshQuota={props.onRefreshQuota}
          onOpenProbe={props.onOpenProbe}
          onOpenConfig={props.onOpenConfig}
          onExportSingle={props.onExportSingle}
          onToggleDisabled={props.onToggleDisabled}
          onSetCliDefault={props.onSetCliDefault}
          onRelogin={props.onRelogin}
          onDelete={props.onDelete}
        />
      </TableCell>
    </TableRow>
  );
}

export function AccountGridCard(props: AccountItemProps) {
  const {
    account,
    agyCliActiveEmail,
    selected,
    busyAction,
    onToggleSelect,
    onOpenConfig,
  } = props;
  const { t } = useI18n();
  const isRowMutating =
    busyAction === "t3" || busyAction === "cli" || busyAction === "disabled";
  const isCliDefault =
    Boolean(agyCliActiveEmail) && emailsMatch(agyCliActiveEmail, account.email);

  return (
    <Card
      className={cn(
        "flex flex-col justify-between gap-1.5 px-3 py-2.5 transition-colors",
        account.disabled && "opacity-85",
        selected && "border-foreground/55 ring-1 ring-foreground/25"
      )}
    >
      {/* 1. Single-Line Header: Identity + Badges (left) | Actions + Pool Switch (right) */}
      <div className="flex h-7 items-center justify-between gap-2">
        <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-hidden">
          <Checkbox
            checked={selected}
            className="shrink-0"
            onCheckedChange={() => onToggleSelect(account.id)}
            aria-label={interpolate(t.selectAccountLabel, { email: account.email })}
          />
          <AccountEmailTrigger
            account={account}
            className="font-semibold leading-tight"
            onClick={() => onOpenConfig(account, "base")}
          />

          <AccountTierOrModelBadge account={account} />

          <T3AppliedBadge
            account={account}
            disabled={isRowMutating}
            onClick={() => onOpenConfig(account, "t3")}
          />

          {isCliDefault && <CliDefaultBadge />}
        </div>

        <div className="flex shrink-0 items-center">
          <AccountActionCluster
            account={account}
            busyAction={busyAction}
            quotaStatus={props.quotaStatus}
            probeStatus={props.probeStatus}
            quotaRefreshLocked={props.quotaRefreshLocked}
            compact
            onRefreshQuota={props.onRefreshQuota}
            onOpenProbe={props.onOpenProbe}
            onOpenConfig={props.onOpenConfig}
            onExportSingle={props.onExportSingle}
            onToggleDisabled={props.onToggleDisabled}
            onSetCliDefault={props.onSetCliDefault}
            onRelogin={props.onRelogin}
            onDelete={props.onDelete}
          />
        </div>
      </div>

      {/* 2. Compact Quota Box (Renders all official model groups row-by-row) */}
      <div className="flex flex-1 flex-col justify-center rounded-md border bg-surface-subtle px-2.5 py-2">
        <QuotaSummaryBlock
          account={account}
          nowMs={props.nowMs}
          compactEmpty
          centerEmpty
          onRelogin={props.onRelogin}
        />
      </div>
    </Card>
  );
}
