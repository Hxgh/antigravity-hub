import { ArrowDownToLine, Check } from "lucide-react";
import type { UpdateState } from "@shared/types";
import {
  AntigravityMark,
  IconPlus,
  IconRefresh,
  IconSettings,
} from "./Icons";
import { Tooltip, TooltipContent, TooltipTrigger } from "./ui/tooltip";
import { describeUpdateTrigger, getUpdateTriggerClasses } from "../kit/panel";
import { interpolate, useI18n } from "../lib/i18n";
import { TargetMark } from "../lib/targets";
import { cn } from "../lib/utils";

const UPDATE_RING_RADIUS = 10.25;

interface AppTopBarProps {
  isDesktop: boolean;
  refreshLabel: string;
  refreshTooltip?: string;
  refreshDisabled: boolean;
  refreshSpinning: boolean;
  t3ApplyLabel: string;
  t3ApplyDisabled: boolean;
  updateState?: UpdateState;
  onOpenUpdate?: () => void;
  onOpenImport: () => void;
  onRefresh: () => void;
  onOpenT3Apply: () => void;
  onOpenSettings: () => void;
}

export function AppTopBar({
  isDesktop,
  refreshLabel,
  refreshTooltip,
  refreshDisabled,
  refreshSpinning,
  t3ApplyLabel,
  t3ApplyDisabled,
  updateState = { status: "idle" },
  onOpenUpdate,
  onOpenImport,
  onRefresh,
  onOpenT3Apply,
  onOpenSettings,
}: AppTopBarProps) {
  const { t } = useI18n();
  const trig = describeUpdateTrigger(updateState);
  const showUpdateBtn = isDesktop && Boolean(onOpenUpdate) && trig.visible;
  const pct = trig.percent;
  let updateTooltip = "";
  if (updateState.status === "available") {
    updateTooltip = interpolate(t.modals.updateBadgeAvailable, { version: updateState.version });
  } else if (updateState.status === "downloading") {
    updateTooltip = pct === null
      ? interpolate(t.modals.updateDownloadingTitle, { version: updateState.version })
      : interpolate(t.modals.updateBadgeDownloading, { pct });
  } else if (updateState.status === "paused") {
    updateTooltip = pct === null
      ? interpolate(t.modals.updatePausedTitle, { version: updateState.version })
      : interpolate(t.modals.updateBadgePaused, { pct });
  } else if (updateState.status === "ready") {
    updateTooltip = interpolate(t.modals.updateBadgeReady, { version: updateState.version });
  } else if (updateState.status === "installing") {
    updateTooltip = t.modals.updateBadgeInstalling;
  } else if (updateState.status === "restart_required") {
    updateTooltip = t.modals.updateRestartRequired;
  } else if (updateState.status === "error") {
    updateTooltip = t.modals.updateBadgeError;
  }

  return (
    <header
      className="ah-topbar"
      data-tauri-drag-region={isDesktop ? "" : undefined}
    >
      <div className="ah-topbar-inner" data-tauri-drag-region={isDesktop ? "" : undefined}>
        <div className="ah-identity" title={t.appName}>
          <span className="ah-brand-mark">
            <AntigravityMark />
          </span>
          <h1 className="ah-brand-name">{t.appName}</h1>
        </div>

        <div
          data-tauri-drag-region={isDesktop ? "" : undefined}
          className="flex-1 self-stretch"
        />

        <div className="ah-toolbar" data-tauri-drag-region={isDesktop ? "" : undefined}>
          {/* Application-level Actions (Left of divider) */}
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                className="ah-icon-btn solid lg"
                aria-label={t.importing}
                onClick={onOpenImport}
              >
                <IconPlus />
              </button>
            </TooltipTrigger>
            <TooltipContent>{t.importing}</TooltipContent>
          </Tooltip>

          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                className={cn(
                  "ah-icon-btn solid lg",
                  refreshDisabled && "cursor-default",
                  refreshDisabled && !refreshSpinning && "opacity-40"
                )}
                aria-label={refreshLabel}
                aria-disabled={refreshDisabled || undefined}
                aria-busy={refreshSpinning}
                onClick={() => {
                  if (!refreshDisabled) onRefresh();
                }}
              >
                <IconRefresh
                  className={cn(refreshSpinning && "motion-safe:animate-spin")}
                />
              </button>
            </TooltipTrigger>
            <TooltipContent>{refreshTooltip ?? refreshLabel}</TooltipContent>
          </Tooltip>

          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                className="ah-icon-btn solid lg"
                aria-label={t3ApplyLabel}
                disabled={t3ApplyDisabled}
                onClick={onOpenT3Apply}
              >
                <TargetMark targetId="t3" />
              </button>
            </TooltipTrigger>
            <TooltipContent>{t3ApplyLabel}</TooltipContent>
          </Tooltip>

          <span className="ah-toolbar-sep" aria-hidden="true" />

          {/* System-level Tools (Right of divider): Actionable Update + Unified Settings */}
          {showUpdateBtn && (
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  className={cn(
                    "ah-icon-btn solid lg ah-update-btn",
                    ...getUpdateTriggerClasses(trig)
                  )}
                  aria-label={updateTooltip}
                  onClick={onOpenUpdate}
                >
                  {trig.showRing && (
                    <svg
                      className={cn("ah-update-ring kit-update-ring", trig.spinning && "is-spinning")}
                      viewBox="0 0 24 24"
                      aria-hidden="true"
                    >
                      <circle
                        className="ah-update-ring-track"
                        cx="12"
                        cy="12"
                        r={UPDATE_RING_RADIUS}
                      />
                      <circle
                        className="ah-update-ring-fill"
                        cx="12"
                        cy="12"
                        r={UPDATE_RING_RADIUS}
                        strokeDasharray={trig.ringDasharray}
                        strokeDashoffset={trig.ringOffset}
                      />
                    </svg>
                  )}
                  {trig.tone === "ready" || trig.tone === "restart_required" ? (
                    <Check strokeWidth={1.8} className="kit-update-glyph-ready" />
                  ) : (
                    <ArrowDownToLine strokeWidth={1.8} className="kit-update-glyph" />
                  )}
                  {trig.showDot && (
                    <span
                      aria-hidden="true"
                      className={cn(
                        "ah-update-dot",
                        trig.tone === "error"
                          ? "is-error"
                          : trig.tone === "paused"
                            ? "is-paused"
                            : "is-available"
                      )}
                    />
                  )}
                </button>
              </TooltipTrigger>
              <TooltipContent>{updateTooltip}</TooltipContent>
            </Tooltip>
          )}

          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                className="ah-icon-btn solid lg"
                aria-label={t.settings}
                onClick={onOpenSettings}
              >
                <IconSettings />
              </button>
            </TooltipTrigger>
            <TooltipContent>{t.settings}</TooltipContent>
          </Tooltip>
        </div>
      </div>
    </header>
  );
}
