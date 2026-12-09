import type { RefObject } from "react";
import { Shuffle, Unlink } from "lucide-react";
import type { AccountModelInfo, PublicAccount, T3InstanceSummary } from "@shared/types";
import type { T3NameFormat } from "../../lib/format";
import { interpolate, useI18n } from "../../lib/i18n";
import { TargetLabel } from "../../lib/targets";
import { cn } from "../../lib/utils";
import { Badge } from "../ui/badge";
import { Input } from "../ui/input";
import { Label } from "../ui/label";
import { Notice } from "../ui/notice";
import { Switch } from "../ui/switch";
import { SettingGroup, SettingRow } from "../SettingPrimitives";

interface T3IntegrationSectionProps {
  sectionRef: RefObject<HTMLElement | null>;
  formId: string;
  isEdit: boolean;
  account: PublicAccount | null;
  email: string;
  busy: boolean;
  isT3Injected: boolean;
  existingT3InstanceId?: string | null;
  externalT3Match: T3InstanceSummary | null;
  isCliDefaultAccount: boolean;
  t3Enabled: boolean;
  onT3EnabledChange: (checked: boolean) => void;
  t3ApplyLocked: boolean;
  onT3ApplyLockedChange: (checked: boolean) => void;
  showT3Details: boolean;
  t3DisplayName: string;
  onT3DisplayNameChange: (value: string) => void;
  t3AccentColor: string;
  onT3AccentColorChange: (value: string) => void;
  onPickRandomT3Color: () => void;
  t3NameFmt: T3NameFormat;
  nameFormatOptions: Array<{ key: T3NameFormat; label: string }>;
  onApplyT3NamePreset: (fmt: T3NameFormat) => void;
  t3CatalogModels: AccountModelInfo[];
  t3HiddenModels: string[];
  hiddenSet: Set<string>;
  enabledModelCount: number;
  onSelectAllModels: () => void;
  onToggleT3Model: (modelId: string) => void;
  onRemoveFromT3?: (instanceId: string) => void;
}

export function T3IntegrationSection({
  sectionRef,
  formId,
  isEdit,
  account,
  email,
  busy,
  isT3Injected,
  existingT3InstanceId,
  externalT3Match,
  isCliDefaultAccount,
  t3Enabled,
  onT3EnabledChange,
  t3ApplyLocked,
  onT3ApplyLockedChange,
  showT3Details,
  t3DisplayName,
  onT3DisplayNameChange,
  t3AccentColor,
  onT3AccentColorChange,
  onPickRandomT3Color,
  t3NameFmt,
  nameFormatOptions,
  onApplyT3NamePreset,
  t3CatalogModels,
  t3HiddenModels,
  hiddenSet,
  enabledModelCount,
  onSelectAllModels,
  onToggleT3Model,
  onRemoveFromT3,
}: T3IntegrationSectionProps) {
  const { t } = useI18n();

  return (
    <section ref={sectionRef} tabIndex={-1} className="space-y-2 outline-none">
      <div className="flex min-h-7 flex-wrap items-center justify-between gap-2">
        <div className="inline-flex min-w-0 items-center gap-2">
          <h3 className="inline-flex items-center gap-1.5 text-[13px] font-semibold tracking-tight text-foreground">
            <TargetLabel targetId="t3" />
          </h3>
          <Badge
            variant={isT3Injected && account?.t3LiveStatus.enabled ? "secondary" : "outline"}
            className="h-[18px] shrink-0 px-1.5 text-[10px]"
          >
            {isT3Injected
              ? account?.t3LiveStatus.enabled
                ? t.enable
                : t.disable
              : t.t3LiveUnlinked}
          </Badge>
          {isT3Injected && existingT3InstanceId && (
            <span
              title={existingT3InstanceId}
              className="hidden min-w-0 truncate font-mono text-[10px] text-muted-foreground/80 sm:inline"
            >
              {existingT3InstanceId}
            </span>
          )}
        </div>
        {isT3Injected && account?.t3LiveStatus.instanceId && onRemoveFromT3 && (
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              const targetId = account.t3LiveStatus.instanceId!;
              onRemoveFromT3(targetId);
            }}
            className="inline-flex h-6 items-center gap-1 rounded px-1.5 text-[11px] text-destructive transition-colors hover:bg-destructive/10 disabled:opacity-50"
          >
            <Unlink className="h-3 w-3" />
            <span>{t.removeShort}</span>
          </button>
        )}
      </div>

      {(externalT3Match || isCliDefaultAccount) && (
        <Notice variant="warn" className="space-y-1">
          {externalT3Match && (
            <p>
              {interpolate(t.t3Apply.externalT3ConflictHint, {
                name: externalT3Match.displayName || externalT3Match.instanceId,
              })}
            </p>
          )}
          {isCliDefaultAccount && <p>{t.t3Apply.cliDefaultConflictHint}</p>}
        </Notice>
      )}

      <SettingGroup>
        <SettingRow
          title={<Label htmlFor={`${formId}-t3-enabled`}>{t.modals.enableInT3}</Label>}
          description={t.modals.t3SyncHint}
        >
          <Switch
            id={`${formId}-t3-enabled`}
            checked={t3Enabled}
            disabled={busy || Boolean(account?.disabled && !t3Enabled)}
            onCheckedChange={onT3EnabledChange}
            aria-label={t.modals.enableInT3}
          />
        </SettingRow>

        {isEdit && (
          <SettingRow
            title={
              <Label htmlFor={`${formId}-apply-lock`}>
                {showT3Details ? t.t3Apply.lock : t.t3Apply.lockUnlinked}
              </Label>
            }
            description={showT3Details ? t.t3Apply.lockHint : t.t3Apply.lockUnlinkedHint}
          >
            <Switch
              id={`${formId}-apply-lock`}
              checked={t3ApplyLocked}
              disabled={busy}
              onCheckedChange={onT3ApplyLockedChange}
            />
          </SettingRow>
        )}

        {showT3Details && (
          <>
            <SettingRow
              stack
              title={<Label htmlFor={`${formId}-display-name`}>{t.modals.displayName}</Label>}
            >
              <div className="space-y-2">
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-[minmax(0,1fr)_160px]">
                  <Input
                    id={`${formId}-display-name`}
                    type="text"
                    disabled={busy}
                    value={t3DisplayName}
                    onChange={(e) => onT3DisplayNameChange(e.target.value)}
                    placeholder={
                      email.includes("@")
                        ? `AG · ${email.split("@")[0]}`
                        : t.modals.aliasAutoPlaceholder
                    }
                  />

                  <div className="flex h-8 items-center gap-1.5 rounded-md border border-input bg-background px-2 focus-within:ring-2 focus-within:ring-ring">
                    <input
                      type="color"
                      aria-label={t.modals.accentColor}
                      disabled={busy}
                      value={
                        /^#[0-9a-fA-F]{6}$/.test(t3AccentColor) ? t3AccentColor : "#10B981"
                      }
                      onChange={(e) => onT3AccentColorChange(e.target.value.toUpperCase())}
                      className="h-4 w-5 shrink-0 cursor-pointer border-0 bg-transparent p-0"
                    />
                    <input
                      id={`${formId}-accent-color`}
                      aria-label={t.modals.accentColor}
                      type="text"
                      disabled={busy}
                      value={t3AccentColor}
                      onChange={(e) => onT3AccentColorChange(e.target.value.toUpperCase())}
                      className="min-w-0 flex-1 bg-transparent font-mono text-[11px] text-foreground focus:outline-none"
                    />
                    <button
                      type="button"
                      disabled={busy}
                      onClick={onPickRandomT3Color}
                      title={t.modals.randomColor}
                      aria-label={t.modals.randomColor}
                      className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-muted-foreground transition-colors hover:bg-soft hover:text-foreground"
                    >
                      <Shuffle className="h-3 w-3" />
                    </button>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-1">
                  {nameFormatOptions.map((opt) => (
                    <button
                      key={opt.key}
                      type="button"
                      disabled={busy}
                      aria-pressed={t3NameFmt === opt.key}
                      onClick={() => onApplyT3NamePreset(opt.key)}
                      className={cn(
                        "rounded-md border px-2 py-0.5 text-[10.5px] transition-colors",
                        t3NameFmt === opt.key
                          ? "border-foreground/30 bg-surface-subtle font-medium text-foreground"
                          : "border-transparent text-muted-foreground hover:bg-soft hover:text-foreground"
                      )}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>
            </SettingRow>

            <SettingRow
              stack
              title={
                <span className="inline-flex items-center gap-1.5">
                  <span>{t.t3ModelsLabel}</span>
                  {t3CatalogModels.length > 0 && (
                    <span className="font-mono text-[10px] font-normal text-muted-foreground">
                      {enabledModelCount}/{t3CatalogModels.length}
                    </span>
                  )}
                </span>
              }
              titleControl={
                t3HiddenModels.length > 0 && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={onSelectAllModels}
                    className="text-[11px] text-muted-foreground transition-colors hover:text-foreground hover:underline"
                  >
                    {t.t3ModelsSelectAll}
                  </button>
                )
              }
            >
              {t3CatalogModels.length > 0 ? (
                <div className="flex max-h-28 flex-wrap gap-1.5 overflow-y-auto rounded-md border bg-surface-subtle/50 p-2">
                  {t3CatalogModels.map((model) => {
                    const active = !hiddenSet.has(model.id);
                    const isLastEnabled = active && enabledModelCount <= 1;
                    return (
                      <button
                        key={model.id}
                        type="button"
                        disabled={busy}
                        aria-pressed={active}
                        aria-disabled={isLastEnabled || undefined}
                        title={
                          isLastEnabled
                            ? `${model.id} (${t.t3ModelsKeepOneHint})`
                            : model.id
                        }
                        onClick={() => onToggleT3Model(model.id)}
                        className={cn(
                          "inline-flex min-h-6 min-w-0 max-w-full items-center rounded-md border px-2 py-0.5 text-[11px] font-normal transition-colors disabled:opacity-50",
                          active
                            ? cn(
                                "border-foreground bg-foreground text-background",
                                isLastEnabled && "cursor-not-allowed"
                              )
                            : "border-border bg-transparent text-muted-foreground/65 hover:border-line-strong hover:text-foreground"
                        )}
                      >
                        <span className="wrap-anywhere text-left">{model.name}</span>
                      </button>
                    );
                  })}
                </div>
              ) : (
                <div className="rounded-md border border-dashed bg-surface-subtle/40 px-2.5 py-2 text-[11px] text-muted-foreground">
                  {t.t3ModelsEmpty}
                </div>
              )}
            </SettingRow>
          </>
        )}
      </SettingGroup>
    </section>
  );
}
