import { Loader2 } from "lucide-react";
import type { EnvironmentStatus, T3ApplyStrategy } from "@shared/types";
import { useI18n } from "../../lib/i18n";
import { TargetLabel, TargetMark } from "../../lib/targets";
import { cn } from "../../lib/utils";
import { Button } from "../ui/button";
import { Input, Select } from "../ui/input";
import { SettingGroup, SettingHeader, SettingRow } from "../SettingPrimitives";

interface IntegrationsSectionProps {
  sectionRef: (el: HTMLElement | null) => void;
  environment: EnvironmentStatus;
  busyAction: string | null;
  proxyUrl: string;
  onProxyUrlChange: (value: string) => void;
  t3ApplyLimit: string;
  onT3ApplyLimitChange: (value: string) => void;
  t3ApplyLimitHintId: string;
  validT3ApplyLimit: boolean;
  t3ApplyStrategy: T3ApplyStrategy;
  onT3ApplyStrategyChange: (value: T3ApplyStrategy) => void;
  t3ApplyMinQuota: string;
  onT3ApplyMinQuotaChange: (value: string) => void;
  t3ApplyMinQuotaHintId: string;
  validT3ApplyMinQuota: boolean;
  onSyncFromT3: () => void;
}

export function IntegrationsSection({
  sectionRef,
  environment,
  busyAction,
  proxyUrl,
  onProxyUrlChange,
  t3ApplyLimit,
  onT3ApplyLimitChange,
  t3ApplyLimitHintId,
  validT3ApplyLimit,
  t3ApplyStrategy,
  onT3ApplyStrategyChange,
  t3ApplyMinQuota,
  onT3ApplyMinQuotaChange,
  t3ApplyMinQuotaHintId,
  validT3ApplyMinQuota,
  onSyncFromT3,
}: IntegrationsSectionProps) {
  const { t } = useI18n();

  return (
    <section ref={sectionRef} className="space-y-3">
      <SettingHeader
        title={t.modals.settingsNavIntegrations}
        action={
          environment.t3SettingsExists ? (
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={Boolean(busyAction)}
              aria-label={t.readT3Proxy}
              title={t.readT3Proxy}
              onClick={onSyncFromT3}
            >
              {busyAction === "syncT3" ? (
                <Loader2 className="size-4 motion-safe:animate-spin" aria-hidden="true" />
              ) : (
                <TargetMark targetId="t3" />
              )}
              {t.readBaseProxy}
            </Button>
          ) : null
        }
      />

      <SettingGroup title={t.modals.proxySettings}>
        <SettingRow
          title={t.modals.baseProxyUrl}
          description={t.modals.baseProxyUrlHint}
          stack
        >
          <Input
            aria-label={t.modals.baseProxyUrl}
            value={proxyUrl}
            disabled={Boolean(busyAction)}
            onChange={(e) => onProxyUrlChange(e.target.value)}
            placeholder="http://127.0.0.1:7890"
            className="font-mono"
          />
        </SettingRow>
      </SettingGroup>

      <SettingGroup title={t.t3Apply.settingsTitle}>
        <SettingRow
          icon={<TargetMark targetId="t3" compact />}
          title={t.t3Apply.limit}
          description={
            <span id={t3ApplyLimitHintId}>
              {validT3ApplyLimit ? t.t3Apply.limitHint : t.t3Apply.limitInvalid}
            </span>
          }
        >
          <Input
            type="number"
            min={1}
            max={20}
            step={1}
            required
            aria-label={t.t3Apply.limit}
            aria-describedby={t3ApplyLimitHintId}
            aria-invalid={!validT3ApplyLimit}
            value={t3ApplyLimit}
            disabled={Boolean(busyAction)}
            onChange={(e) => onT3ApplyLimitChange(e.target.value)}
            className="w-20 font-mono tabular-nums"
          />
        </SettingRow>
        <SettingRow title={t.t3Apply.strategy} description={t.t3Apply.strategyHint}>
          <Select
            aria-label={t.t3Apply.strategy}
            value={t3ApplyStrategy}
            disabled={Boolean(busyAction)}
            onChange={(e) => onT3ApplyStrategyChange(e.target.value as T3ApplyStrategy)}
            className="w-auto min-w-[11rem] max-w-full"
          >
            {(Object.keys(t.t3Apply.strategies) as T3ApplyStrategy[]).map((strategy) => (
              <option key={strategy} value={strategy}>
                {t.t3Apply.strategies[strategy]}
              </option>
            ))}
          </Select>
        </SettingRow>
        <SettingRow
          title={t.t3Apply.minQuota}
          description={
            <span id={t3ApplyMinQuotaHintId}>
              {validT3ApplyMinQuota ? t.t3Apply.minQuotaHint : t.t3Apply.minQuotaInvalid}
            </span>
          }
        >
          <Input
            type="number"
            min={0}
            max={100}
            step={5}
            required
            aria-label={t.t3Apply.minQuota}
            aria-describedby={t3ApplyMinQuotaHintId}
            aria-invalid={!validT3ApplyMinQuota}
            value={t3ApplyMinQuota}
            disabled={Boolean(busyAction)}
            onChange={(e) => onT3ApplyMinQuotaChange(e.target.value)}
            className="w-20 font-mono tabular-nums"
          />
        </SettingRow>
      </SettingGroup>

      <SettingGroup title={t.modals.detectedEnvTitle}>
        <SettingRow
          title={<TargetLabel targetId="cli" />}
          description={environment.agyPath}
          monoDescription
        >
          <span
            className={cn(
              "font-mono text-[11px]",
              environment.agyDetected
                ? "text-emerald-600 dark:text-emerald-400"
                : "text-destructive"
            )}
          >
            {environment.agyDetected ? (environment.agyVersion ?? t.agyReady) : t.agyMissing}
          </span>
        </SettingRow>
        <SettingRow
          title={<TargetLabel targetId="t3" />}
          description={environment.t3Dir}
          monoDescription
        >
          <span className="font-mono text-[11px] text-muted-foreground">
            {environment.t3EnabledAntigravityCount}/{environment.t3TotalAntigravityCount}
          </span>
        </SettingRow>
        <SettingRow
          title={t.modals.dataDir}
          description={environment.dataDir}
          monoDescription
        />
      </SettingGroup>
    </section>
  );
}
