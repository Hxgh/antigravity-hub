import { Languages, Moon, Sun } from "lucide-react";
import {
  AntigravityMark,
  IconPlus,
  IconRefresh,
  IconSettings,
} from "./Icons";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "./ui/tooltip";
import { useI18n, type LocalePreference } from "../lib/i18n";
import { TargetMark } from "../lib/targets";
import { useTheme, type ThemeMode } from "../lib/theme";
import { cn } from "../lib/utils";

interface AppTopBarProps {
  isDesktop: boolean;
  refreshLabel: string;
  refreshTooltip?: string;
  refreshDisabled: boolean;
  refreshSpinning: boolean;
  t3ApplyLabel: string;
  t3ApplyDisabled: boolean;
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
  onOpenImport,
  onRefresh,
  onOpenT3Apply,
  onOpenSettings,
}: AppTopBarProps) {
  const { preference, setPreference, t } = useI18n();
  const { mode, resolved, setMode } = useTheme();
  const ThemeIcon = resolved === "dark" ? Moon : Sun;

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

          {/* System-level Tools (Right of divider): Language, Theme, Unified Settings */}
          <DropdownMenu>
            <Tooltip>
              <TooltipTrigger asChild>
                <DropdownMenuTrigger asChild>
                  <button
                    type="button"
                    className="ah-icon-btn solid lg"
                    aria-label={t.langLabel}
                  >
                    <Languages strokeWidth={1.8} />
                  </button>
                </DropdownMenuTrigger>
              </TooltipTrigger>
              <TooltipContent>{t.langLabel}</TooltipContent>
            </Tooltip>
            <DropdownMenuContent align="end">
              <DropdownMenuLabel>{t.langLabel}</DropdownMenuLabel>
              <DropdownMenuSeparator />
              <DropdownMenuRadioGroup
                value={preference}
                onValueChange={(v) => setPreference(v as LocalePreference)}
              >
                <DropdownMenuRadioItem value="system">{t.langSystem}</DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="zh-CN">简体中文</DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="en-US">English</DropdownMenuRadioItem>
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>

          <DropdownMenu>
            <Tooltip>
              <TooltipTrigger asChild>
                <DropdownMenuTrigger asChild>
                  <button
                    type="button"
                    className="ah-icon-btn solid lg"
                    aria-label={t.themeMenuLabel}
                  >
                    <ThemeIcon strokeWidth={1.8} />
                  </button>
                </DropdownMenuTrigger>
              </TooltipTrigger>
              <TooltipContent>
                {mode === "system"
                  ? t.themeSystem
                  : resolved === "dark"
                    ? t.themeDark
                    : t.themeLight}
              </TooltipContent>
            </Tooltip>
            <DropdownMenuContent align="end">
              <DropdownMenuLabel>{t.themeMenuLabel}</DropdownMenuLabel>
              <DropdownMenuSeparator />
              <DropdownMenuRadioGroup
                value={mode}
                onValueChange={(v) => setMode(v as ThemeMode)}
              >
                <DropdownMenuRadioItem value="system">{t.themeSystem}</DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="light">{t.themeLight}</DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="dark">{t.themeDark}</DropdownMenuRadioItem>
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>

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
