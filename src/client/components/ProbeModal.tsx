import { useMemo, useRef, useState } from "react";
import { Loader2 } from "lucide-react";
import type { ProbeResult, PublicAccount } from "@shared/types";
import { probeAccountManual } from "../api";
import { interpolate, useI18n } from "../lib/i18n";
import {
  formatHealthBadge,
  formatProxySummary,
  resolveCommonProbeModelCatalog,
  type ProbeEffortLevel,
  type ProbeModelOption,
} from "../lib/format";
import { Badge } from "./ui/badge";
import { AccountIssueDetails } from "./AccountIssueDetails";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Input, Select, Textarea } from "./ui/input";
import { Label } from "./ui/label";
import { Notice } from "./ui/notice";

interface ProbeModalProps {
  account: PublicAccount;
  globalProxyUrl: string;
  commonProbeModel?: string;
  onClose: () => void;
  onProbed: (updated: PublicAccount, probe: ProbeResult) => void;
}

interface BatchProbeModalProps {
  accounts: PublicAccount[];
  disabledSkippedCount: number;
  commonProbeModel?: string;
  onClose: () => void;
  onConfirm: (accountIds: string[], model: string, prompt: string) => Promise<void>;
}

function useProbeTargetSelection(
  accounts: Array<Pick<PublicAccount, "availableModels">>,
  preferredModelId?: string | null,
  customFallbackSeed?: string | null,
  initialPrompt = "Reply exactly: OK"
) {
  const resolution = useMemo(
    () => resolveCommonProbeModelCatalog(accounts, preferredModelId),
    [accounts, preferredModelId]
  );

  const shouldStartCustom = Boolean(
    customFallbackSeed?.trim() && !resolution.preferredMatched
  );

  const [selectedBaseId, setSelectedBaseId] = useState<string>(() =>
    shouldStartCustom ? "__custom__" : resolution.defaultBaseId
  );
  const [selectedEffort, setSelectedEffort] = useState<ProbeEffortLevel>(
    () => resolution.defaultEffort
  );
  const [customModel, setCustomModel] = useState<string>(() =>
    shouldStartCustom ? customFallbackSeed?.trim() ?? "" : ""
  );
  const [prompt, setPrompt] = useState<string>(initialPrompt);

  const selectedOption = useMemo(
    () => resolution.models.find((m) => m.baseId === selectedBaseId),
    [resolution.models, selectedBaseId]
  );

  const effortOptions = selectedOption?.variants ?? [];
  const activeVariant =
    effortOptions.find((v) => v.effort === selectedEffort) ?? effortOptions[0];

  const handleModelChange = (nextBaseId: string) => {
    setSelectedBaseId(nextBaseId);
    if (nextBaseId === "__custom__") return;
    const nextOption = resolution.models.find((m) => m.baseId === nextBaseId);
    if (nextOption && !nextOption.variants.some((v) => v.effort === selectedEffort)) {
      setSelectedEffort(nextOption.variants[0]?.effort ?? "default");
    }
  };

  const effectiveModel =
    selectedBaseId === "__custom__"
      ? customModel.trim()
      : (activeVariant?.id ?? resolution.models[0]?.variants[0]?.id ?? "gemini-4-hydrogen");

  return {
    resolution,
    selectedBaseId,
    selectedEffort: activeVariant?.effort ?? selectedEffort,
    effortOptions,
    customModel,
    prompt,
    effectiveModel,
    setSelectedEffort,
    setCustomModel,
    setPrompt,
    handleModelChange,
  };
}

export function ProbeTargetFields({
  idPrefix,
  models,
  selectedBaseId,
  selectedEffort,
  effortOptions,
  customModel,
  prompt,
  effectiveModel,
  busy,
  onModelChange,
  onEffortChange,
  onCustomModelChange,
  onPromptChange,
}: {
  idPrefix: string;
  models: ProbeModelOption[];
  selectedBaseId: string;
  selectedEffort: ProbeEffortLevel;
  effortOptions: ProbeModelOption["variants"];
  customModel: string;
  prompt: string;
  effectiveModel: string;
  busy: boolean;
  onModelChange: (value: string) => void;
  onEffortChange: (value: ProbeEffortLevel) => void;
  onCustomModelChange: (value: string) => void;
  onPromptChange: (value: string) => void;
}) {
  const { t } = useI18n();
  const isCustom = selectedBaseId === "__custom__";

  return (
    <>
      <div className="grid grid-cols-1 items-center gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
        <Label htmlFor={`${idPrefix}-model-select`} className="text-muted-foreground">
          {t.modals.probeModel}
        </Label>
        <Select
          id={`${idPrefix}-model-select`}
          value={selectedBaseId}
          disabled={busy}
          onChange={(e) => onModelChange(e.target.value)}
        >
          {models.map((m) => (
            <option key={m.baseId} value={m.baseId}>
              {m.name === m.baseId ? m.baseId : `${m.name} (${m.baseId})`}
            </option>
          ))}
          <option value="__custom__">{t.modals.probeCustomModel}</option>
        </Select>
      </div>

      {!isCustom && (
        <div className="grid grid-cols-1 items-center gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
          <Label htmlFor={`${idPrefix}-effort-select`} className="text-muted-foreground">
            {t.modals.probeEffort}
          </Label>
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <Select
              id={`${idPrefix}-effort-select`}
              value={selectedEffort}
              disabled={busy || effortOptions.length <= 1}
              className="w-auto min-w-[9.5rem] max-w-full"
              onChange={(e) => onEffortChange(e.target.value as ProbeEffortLevel)}
            >
              {effortOptions.map((v) => (
                <option key={v.effort} value={v.effort}>
                  {t.modals.probeEffortOptions[v.effort]}
                </option>
              ))}
            </Select>
            <span className="wrap-anywhere font-mono text-[11px] text-muted-foreground">
              {effectiveModel}
            </span>
          </div>
        </div>
      )}

      {isCustom && (
        <div className="grid grid-cols-1 items-center gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
          <Label htmlFor={`${idPrefix}-custom-model`} className="text-muted-foreground">
            {t.modals.probeCustomModel}
          </Label>
          <Input
            id={`${idPrefix}-custom-model`}
            required
            value={customModel}
            disabled={busy}
            onChange={(e) => onCustomModelChange(e.target.value)}
            placeholder={models[0]?.variants[0]?.id ?? "gemini-4-hydrogen-low"}
            className="font-mono"
          />
        </div>
      )}

      <div className="grid grid-cols-1 items-start gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
        <Label htmlFor={`${idPrefix}-prompt`} className="text-muted-foreground sm:pt-2">
          {t.modals.probePrompt}
        </Label>
        <Textarea
          id={`${idPrefix}-prompt`}
          required
          rows={3}
          value={prompt}
          disabled={busy}
          onChange={(e) => onPromptChange(e.target.value)}
          className="min-h-16 resize-none font-mono"
        />
      </div>
    </>
  );
}

export function ProbeModal({
  account,
  globalProxyUrl,
  commonProbeModel,
  onClose,
  onProbed,
}: ProbeModalProps) {
  const { t } = useI18n();

  const sourceAccounts = useMemo(
    () => [
      account.availableModels.length > 0
        ? account
        : { ...account, availableModels: account.t3LiveStatus?.models ?? [] },
    ],
    [account]
  );
  const preferredModel = account.lastProbe?.model?.trim() || commonProbeModel;
  const target = useProbeTargetSelection(
    sourceAccounts,
    preferredModel,
    account.lastProbe?.model,
    account.lastProbe?.prompt || "Reply exactly: OK"
  );

  const [result, setResult] = useState<ProbeResult | null>(account.lastProbe ?? null);
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = !account.disabled && Boolean(target.effectiveModel && target.prompt.trim());
  const proxyInfo = formatProxySummary(account, globalProxyUrl, t);

  async function handleRunProbe(e: React.FormEvent) {
    e.preventDefault();
    if (busyRef.current || !canRun) return;
    busyRef.current = true;
    setError(null);
    setResult(null);
    setBusy(true);
    try {
      const { account: updatedAcc, probe } = await probeAccountManual(
        account.id,
        target.effectiveModel,
        target.prompt
      );
      setResult(probe);
      onProbed(updatedAcc, probe);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  const resultBadge = result ? formatHealthBadge(result.status, t.health) : null;

  return (
    <Dialog open onOpenChange={(open) => !open && !busyRef.current && onClose()}>
      <DialogContent className="max-w-[620px] max-h-[min(680px,88dvh)]" busy={busy}>
        <form onSubmit={handleRunProbe} className="flex min-h-0 flex-col">
          <DialogHeader>
            <DialogTitle>{t.modals.probeTitle}</DialogTitle>
            <span className="wrap-anywhere font-mono text-[11px] text-muted-foreground">{account.email}</span>
          </DialogHeader>

          <DialogBody className="space-y-3.5">
            {/* Uniform Left-Label / Right-Value Request Form */}
            <div className="divide-y divide-border/60 rounded-lg border border-border bg-surface-subtle/50">
              <div className="grid grid-cols-1 items-center gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
                <span className="text-xs font-medium text-muted-foreground">{t.colProxy}</span>
                <div className="min-w-0 truncate text-xs text-foreground">
                  <span>{proxyInfo.modeLabel}</span>
                  {proxyInfo.address && (
                    <span className="ml-1.5 font-mono text-[11px] text-muted-foreground">
                      · {proxyInfo.address}
                    </span>
                  )}
                </div>
              </div>

              <ProbeTargetFields
                idPrefix="probe"
                models={target.resolution.models}
                selectedBaseId={target.selectedBaseId}
                selectedEffort={target.selectedEffort}
                effortOptions={target.effortOptions}
                customModel={target.customModel}
                prompt={target.prompt}
                effectiveModel={target.effectiveModel}
                busy={busy}
                onModelChange={target.handleModelChange}
                onEffortChange={target.setSelectedEffort}
                onCustomModelChange={target.setCustomModel}
                onPromptChange={target.setPrompt}
              />
            </div>

            {error && <Notice role="alert" variant="error">{error}</Notice>}

            {/* Result Card Sharing the Exact Same Label/Value Column Axis */}
            {result && resultBadge && (
              <div className="overflow-hidden rounded-lg border border-border bg-surface-subtle/50">
                <div className="flex flex-wrap items-center justify-between gap-2 border-b bg-card/70 px-3.5 py-2">
                  <Badge variant={resultBadge.variant}>{resultBadge.label}</Badge>
                  <span className="min-w-0 wrap-anywhere font-mono text-[11px] tabular-nums text-muted-foreground">
                    {result.latencyMs}ms · {result.model}
                  </span>
                </div>

                <div className="divide-y divide-border/60">
                  {result.prompt && (
                    <div className="grid grid-cols-1 items-start gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
                      <span className="text-xs font-medium text-muted-foreground sm:pt-1.5">
                        {t.modals.probeRequestSent}
                      </span>
                      <pre className="min-w-0 overflow-x-auto rounded-md border bg-card px-2.5 py-1.5 font-mono text-[11px] text-foreground">
                        {result.prompt}
                      </pre>
                    </div>
                  )}

                  {result.status === "healthy" ? (
                    <div className="grid grid-cols-1 items-start gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
                      <span className="text-xs font-medium text-muted-foreground sm:pt-1.5">
                        {t.modals.probeResponse}
                      </span>
                      <div className="rounded-md border bg-card px-2.5 py-1.5 font-mono text-[11px] break-words text-foreground">
                        {result.replyPreview || result.message}
                      </div>
                    </div>
                  ) : (
                    <div className="px-3.5 py-2.5">
                      <AccountIssueDetails key={result.checkedAt} issue={result} />
                    </div>
                  )}

                  {result.rawOutput && (
                    <div className="grid grid-cols-1 items-start gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
                      <span className="text-xs font-medium text-muted-foreground sm:pt-2">
                        {t.modals.probeRawOutput}
                      </span>
                      <pre className="max-h-36 min-w-0 overflow-auto rounded-md border bg-card p-2.5 font-mono text-[11px] text-muted-foreground">
                        {result.rawOutput}
                      </pre>
                    </div>
                  )}
                </div>
              </div>
            )}
          </DialogBody>

          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              className="min-w-[84px]"
              disabled={busy}
              onClick={onClose}
            >
              {t.close}
            </Button>
            <Button type="submit" variant="default" className="min-w-[84px]" disabled={busy || !canRun} aria-busy={busy}>
              {busy && <Loader2 aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />}
              {busy ? t.modals.probeSending : t.modals.probeSend}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function BatchProbeModal({
  accounts,
  disabledSkippedCount,
  commonProbeModel,
  onClose,
  onConfirm,
}: BatchProbeModalProps) {
  const { t } = useI18n();
  const target = useProbeTargetSelection(accounts, commonProbeModel);
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = accounts.length > 0 && Boolean(target.effectiveModel && target.prompt.trim());
  const usedFallbackOrPartial =
    target.resolution.usedFallback || target.resolution.populatedCount < accounts.length;

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (busyRef.current || !canRun) return;
    busyRef.current = true;
    setError(null);
    setBusy(true);
    try {
      await onConfirm(
        accounts.map((acc) => acc.id),
        target.effectiveModel,
        target.prompt
      );
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !busyRef.current && onClose()}>
      <DialogContent className="max-w-[560px] max-h-[min(640px,88dvh)]" busy={busy}>
        <form onSubmit={handleSubmit} className="flex min-h-0 flex-col">
          <DialogHeader>
            <DialogTitle>{t.modals.batchProbeTitle}</DialogTitle>
            <span className="text-[11px] text-muted-foreground">
              {interpolate(t.modals.batchProbeSubtitle, { count: accounts.length })}
              {disabledSkippedCount > 0 &&
                ` · ${interpolate(t.modals.batchProbeSkippedDisabled, { count: disabledSkippedCount })}`}
            </span>
          </DialogHeader>

          <DialogBody className="space-y-3.5">
            <div className="divide-y divide-border/60 rounded-lg border border-border bg-surface-subtle/50">
              <div className="grid grid-cols-1 items-start gap-1.5 px-3.5 py-2.5 sm:grid-cols-[100px_minmax(0,1fr)] sm:gap-3">
                <span className="text-xs font-medium text-muted-foreground sm:pt-0.5">
                  {t.modals.batchProbeTargets}
                </span>
                <div className="min-w-0 space-y-1">
                  <p className="text-xs text-foreground">
                    {usedFallbackOrPartial
                      ? t.modals.batchProbeFallbackHint
                      : interpolate(t.modals.batchProbeIntersectionHint, {
                          count: target.resolution.models.length,
                        })}
                  </p>
                  <p className="truncate font-mono text-[11px] text-muted-foreground">
                    {accounts.map((acc) => acc.email).join(", ")}
                  </p>
                </div>
              </div>

              <ProbeTargetFields
                idPrefix="batch-probe"
                models={target.resolution.models}
                selectedBaseId={target.selectedBaseId}
                selectedEffort={target.selectedEffort}
                effortOptions={target.effortOptions}
                customModel={target.customModel}
                prompt={target.prompt}
                effectiveModel={target.effectiveModel}
                busy={busy}
                onModelChange={target.handleModelChange}
                onEffortChange={target.setSelectedEffort}
                onCustomModelChange={target.setCustomModel}
                onPromptChange={target.setPrompt}
              />
            </div>

            {error && <Notice role="alert" variant="error">{error}</Notice>}
          </DialogBody>

          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              className="min-w-[84px]"
              disabled={busy}
              onClick={onClose}
            >
              {t.cancel}
            </Button>
            <Button type="submit" variant="default" className="min-w-[100px]" disabled={busy || !canRun} aria-busy={busy}>
              {busy && <Loader2 aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />}
              {busy ? t.modals.batchProbeStarting : t.modals.batchProbeConfirm}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
