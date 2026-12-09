import { useEffect, useId, useMemo, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronRight,
  FileUp,
  Loader2,
  LogIn,
  Sparkles,
} from "lucide-react";
import type {
  AccountModelInfo,
  AccountProxyConfig,
  AccountTier,
  DedupeStrategy,
  ImportPreviewResult,
  OfficialLoginCompleteResult,
  PublicAccount,
  RtResolveResult,
  T3InstanceSummary,
} from "@shared/types";
import {
  addManualAccount,
  applyImport,
  type ImportSource,
  isTauriRuntime,
  type JsonImportFile,
  MAX_IMPORT_BYTES,
  pickAndReadJsonFiles,
  previewImport,
  resolveRtAccount,
  syncAccountToT3,
  updateAccount,
} from "../api";
import { interpolate, useI18n } from "../lib/i18n";
import { cn } from "../lib/utils";
import {
  defaultT3DisplayName,
  emailsMatch,
  formatT3DisplayName,
  formatTierBadge,
  getSavedT3AccentColor,
  getSavedT3NameFormat,
  maskUrlCredentials,
  resolveAccountModelCatalog,
  saveT3AccentColor,
  saveT3NameFormat,
  type T3NameFormat,
} from "../lib/format";
import {
  OfficialLoginFlow,
  type OfficialLoginFlowHandle,
  type OfficialLoginFlowState,
} from "./OfficialLoginFlow";
import { AccountIssueAlert, CopyableAccountEmail } from "./AccountIssueDetails";
import { SettingGroup, SettingHeader, SettingRow } from "./SettingPrimitives";
import { JsonImportPreviewSection } from "./account-form/JsonImportPreviewSection";
import { T3IntegrationSection } from "./account-form/T3IntegrationSection";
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
import { Input, Select, Textarea } from "./ui/input";
import { Label } from "./ui/label";
import { Notice } from "./ui/notice";
import { Switch } from "./ui/switch";

const DEFAULT_T3_PALETTE = [
  "#10B981",
  "#3B82F6",
  "#6366F1",
  "#8B5CF6",
  "#0EA5E9",
  "#14B8A6",
  "#F97316",
  "#EC4899",
];

function resolveBaselineAccent(account: PublicAccount | null | undefined, fallback: string): string {
  return (account?.t3LiveStatus.accentColor || account?.t3Binding?.accentColor || fallback).toUpperCase();
}

function normalizeProxyForDiff(proxy: AccountProxyConfig): AccountProxyConfig {
  return {
    mode: proxy.mode,
    proxyUrl: proxy.mode === "custom" ? proxy.proxyUrl.trim() : "",
    noProxy: proxy.noProxy,
  };
}

function proxyConfigsEqual(a: AccountProxyConfig, b: AccountProxyConfig): boolean {
  const na = normalizeProxyForDiff(a);
  const nb = normalizeProxyForDiff(b);
  return na.mode === nb.mode && na.proxyUrl === nb.proxyUrl && na.noProxy === nb.noProxy;
}

function hiddenModelsKey(models?: string[] | null): string {
  return [...(models ?? [])].sort().join(",");
}

export interface AccountEditDraft {
  email: string;
  accountTier: AccountTier;
  notes: string;
  locked: boolean;
  t3ApplyLocked: boolean;
  proxyOverride: AccountProxyConfig;
  t3Enabled: boolean;
  t3DisplayName: string;
  t3AccentColor: string;
  t3HiddenModels: string[];
}

export interface AccountEditBaseline {
  fallbackAccent: string;
  initialDisplayName: string;
}

export function computeAccountEditDiff(
  account: PublicAccount,
  draft: AccountEditDraft,
  baseline: AccountEditBaseline
) {
  const cleanEmail = draft.email.trim().toLowerCase();
  const nextProxy = normalizeProxyForDiff(draft.proxyOverride);
  const proxyChanged = !proxyConfigsEqual(nextProxy, account.proxy);
  const changes = {
    email: cleanEmail === account.email.trim().toLowerCase() ? undefined : cleanEmail,
    notes: draft.notes.trim() === (account.notes ?? "") ? undefined : draft.notes.trim(),
    tier: draft.accountTier === account.tier ? undefined : draft.accountTier,
    proxy: proxyChanged ? nextProxy : undefined,
    locked: draft.locked === account.locked ? undefined : draft.locked,
    t3ApplyLocked:
      draft.t3ApplyLocked === Boolean(account.t3ApplyLocked) ? undefined : draft.t3ApplyLocked,
  };
  const baseChanged = Object.values(changes).some((value) => value !== undefined);

  const isT3Injected = Boolean(account.t3LiveStatus.injected);
  const origT3Enabled = isT3Injected && account.t3LiveStatus.enabled;
  const origT3DisplayName = (
    account.t3LiveStatus.displayName ||
    account.t3Binding?.displayName ||
    baseline.initialDisplayName
  ).trim();
  const origT3AccentColor = resolveBaselineAccent(account, baseline.fallbackAccent);
  const hiddenChanged =
    hiddenModelsKey(account.t3LiveStatus.hiddenModels) !== hiddenModelsKey(draft.t3HiddenModels);

  const shouldSyncT3 =
    (isT3Injected || draft.t3Enabled) &&
    (!isT3Injected ||
      draft.t3Enabled !== origT3Enabled ||
      draft.t3DisplayName.trim() !== origT3DisplayName ||
      draft.t3AccentColor.toUpperCase() !== origT3AccentColor ||
      hiddenChanged);

  return {
    cleanEmail,
    changes,
    baseChanged,
    hiddenChanged,
    shouldSyncT3,
    hasChanges: baseChanged || shouldSyncT3,
  };
}

export function reconcileAccountDraftAfterRefresh(
  prevAccount: PublicAccount,
  nextAccount: PublicAccount,
  draft: AccountEditDraft,
  baseline: AccountEditBaseline
): { draft: AccountEditDraft; nextInitialDisplayName: string } {
  const prevT3Enabled = prevAccount.t3LiveStatus.injected && prevAccount.t3LiveStatus.enabled;
  const nextT3Enabled = nextAccount.t3LiveStatus.injected && nextAccount.t3LiveStatus.enabled;
  const prevHidden = hiddenModelsKey(prevAccount.t3LiveStatus.hiddenModels);
  const prevAccent = resolveBaselineAccent(prevAccount, baseline.fallbackAccent);
  const nextAccent = resolveBaselineAccent(nextAccount, baseline.fallbackAccent);
  const prevDefaultName =
    prevAccount.t3LiveStatus.displayName ||
    prevAccount.t3Binding?.displayName ||
    baseline.initialDisplayName;
  const nextDefaultName =
    nextAccount.t3LiveStatus.displayName ||
    nextAccount.t3Binding?.displayName ||
    defaultT3DisplayName(nextAccount);

  return {
    nextInitialDisplayName: nextDefaultName,
    draft: {
      email:
        draft.email.trim().toLowerCase() === prevAccount.email.trim().toLowerCase()
          ? nextAccount.email
          : draft.email,
      accountTier: draft.accountTier === prevAccount.tier ? nextAccount.tier : draft.accountTier,
      notes:
        draft.notes.trim() === (prevAccount.notes ?? "") ? (nextAccount.notes ?? "") : draft.notes,
      locked: draft.locked === prevAccount.locked ? nextAccount.locked : draft.locked,
      t3ApplyLocked:
        draft.t3ApplyLocked === Boolean(prevAccount.t3ApplyLocked)
          ? Boolean(nextAccount.t3ApplyLocked)
          : draft.t3ApplyLocked,
      proxyOverride: proxyConfigsEqual(draft.proxyOverride, prevAccount.proxy)
        ? nextAccount.proxy
        : draft.proxyOverride,
      t3Enabled: draft.t3Enabled === prevT3Enabled ? nextT3Enabled : draft.t3Enabled,
      t3DisplayName:
        draft.t3DisplayName.trim() === prevDefaultName.trim()
          ? nextDefaultName
          : draft.t3DisplayName,
      t3AccentColor:
        draft.t3AccentColor.toUpperCase() === prevAccent ? nextAccent : draft.t3AccentColor,
      t3HiddenModels:
        hiddenModelsKey(draft.t3HiddenModels) === prevHidden
          ? (nextAccount.t3LiveStatus.hiddenModels ?? [])
          : draft.t3HiddenModels,
    },
  };
}

interface AccountFormModalProps {
  account?: PublicAccount | null;
  initialSection?: "base" | "t3";
  reloginNoticeRevision?: number;
  suspended?: boolean;
  globalProxyUrl: string;
  agyCliActiveEmail?: string | null;
  palette?: string[];
  existingInstances?: T3InstanceSummary[];
  existingAccounts?: PublicAccount[];
  onRemoveFromT3?: (instanceId: string) => void;
  onRequestRelogin?: (account: PublicAccount) => void;
  onOpenGlobalProxySettings?: () => void;
  onAccountChanged: (account: PublicAccount) => void;
  onClose: () => void;
  onSaved: (message: string) => void;
}

export function AccountFormModal({
  account: initialAccount,
  initialSection = "base",
  reloginNoticeRevision = 0,
  suspended = false,
  globalProxyUrl,
  agyCliActiveEmail,
  palette = DEFAULT_T3_PALETTE,
  existingInstances = [],
  existingAccounts = [],
  onRemoveFromT3,
  onRequestRelogin,
  onOpenGlobalProxySettings,
  onAccountChanged,
  onClose,
  onSaved,
}: AccountFormModalProps) {
  const { t } = useI18n();
  const [account, setPersistedAccount] = useState(initialAccount);
  const isEdit = Boolean(account);
  const formId = useId();
  const t3SectionRef = useRef<HTMLElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const busyRef = useRef(false);
  const officialFlowRef = useRef<OfficialLoginFlowHandle | null>(null);
  const [addMethod, setAddMethod] = useState<"official" | "manual">("official");
  const [officialState, setOfficialState] = useState<OfficialLoginFlowState>({
    hasSession: false,
    canComplete: false,
    busy: null,
  });

  const colors = palette.length > 0 ? palette : DEFAULT_T3_PALETTE;
  const existingColors = existingInstances
    .map((inst) => inst.accentColor)
    .filter((c): c is string => Boolean(c && /^#[0-9a-fA-F]{6}$/.test(c)));

  const initialFallbackAccentRef = useRef<string>(
    (getSavedT3AccentColor() || existingColors[0] || colors[0] || "#10B981").toUpperCase()
  );
  const initialDisplayNameRef = useRef<string>(
    initialAccount ? defaultT3DisplayName(initialAccount) : ""
  );
  const prevInitialAccountRef = useRef<PublicAccount | null | undefined>(initialAccount);

  // Section 1: Minimal Base Account State
  const [credential, setCredential] = useState("");
  const [importFiles, setImportFiles] = useState<JsonImportFile[]>([]);
  const trimmedInput = credential.trim();
  const hasFiles = importFiles.length > 0;
  const isOfficialMode = !isEdit && addMethod === "official";
  const isJsonMode =
    !isEdit &&
    addMethod === "manual" &&
    (hasFiles || trimmedInput.startsWith("{") || trimmedInput.startsWith("["));
  const importSource = useMemo<ImportSource>(
    () => importFiles.length ? importFiles.map((file) => file.content) : trimmedInput,
    [importFiles, trimmedInput]
  );
  const [strategy, setStrategy] = useState<DedupeStrategy>("merge");
  const [preview, setPreview] = useState<{
    input: ImportSource;
    strategy: DedupeStrategy;
    result?: ImportPreviewResult;
    error?: string;
  } | null>(null);
  const currentPreview = preview?.input === importSource && preview.strategy === strategy ? preview : null;
  const jsonPreview = currentPreview?.result;
  const previewError = currentPreview?.error;

  const [emailInput, setEmailInput] = useState(account?.email ?? null);
  const [accountTier, setAccountTier] = useState<AccountTier>(account?.tier ?? "unknown");
  const [notes, setNotes] = useState(account?.notes ?? "");
  const [locked, setLocked] = useState(account?.locked ?? false);
  const [proxyOverride, setProxyOverride] = useState<AccountProxyConfig>(
    account?.proxy ?? { mode: "inherit", proxyUrl: "", noProxy: "" }
  );
  const [showProxyOverride, setShowProxyOverride] = useState<boolean>(
    () => Boolean(account && account.proxy.mode !== "inherit")
  );

  // Section 2: T3 Code Integration State
  const isT3Injected = Boolean(account?.t3LiveStatus.injected);
  const [t3ApplyLocked, setT3ApplyLocked] = useState(Boolean(account?.t3ApplyLocked));
  const [t3Enabled, setT3Enabled] = useState<boolean>(() =>
    account ? account.t3LiveStatus.injected && account.t3LiveStatus.enabled : true
  );
  const [t3NameFmt, setT3NameFmt] = useState<T3NameFormat>(getSavedT3NameFormat);
  const [t3DisplayName, setT3DisplayName] = useState<string>(
    () => initialDisplayNameRef.current
  );
  const [t3DisplayNameTouched, setT3DisplayNameTouched] = useState<boolean>(() =>
    Boolean(account?.t3LiveStatus.displayName || account?.t3Binding?.displayName)
  );
  const existingT3InstanceId =
    account?.t3LiveStatus.instanceId || account?.t3Binding?.instanceId || undefined;
  const [t3AccentColor, setT3AccentColor] = useState<string>(() =>
    resolveBaselineAccent(account, initialFallbackAccentRef.current)
  );
  const [t3HiddenModels, setT3HiddenModels] = useState<string[]>(
    () => account?.t3LiveStatus.hiddenModels ?? []
  );

  const [resolvedRt, setResolvedRt] = useState<{ input: string; info: RtResolveResult } | null>(null);
  const rtInfo = resolvedRt?.input === trimmedInput ? resolvedRt.info : null;
  const email = emailInput ?? rtInfo?.email ?? "";
  const currentEditDraft = useMemo<AccountEditDraft>(
    () => ({
      email,
      accountTier,
      notes,
      locked,
      t3ApplyLocked,
      proxyOverride,
      t3Enabled,
      t3DisplayName,
      t3AccentColor,
      t3HiddenModels,
    }),
    [
      email,
      accountTier,
      notes,
      locked,
      t3ApplyLocked,
      proxyOverride,
      t3Enabled,
      t3DisplayName,
      t3AccentColor,
      t3HiddenModels,
    ]
  );
  const currentEditDraftRef = useRef<AccountEditDraft>(currentEditDraft);
  currentEditDraftRef.current = currentEditDraft;

  useEffect(() => {
    const prev = prevInitialAccountRef.current;
    prevInitialAccountRef.current = initialAccount;
    setPersistedAccount(initialAccount);
    if (!initialAccount || prev === initialAccount) return;

    if (!prev || prev.id !== initialAccount.id) {
      initialDisplayNameRef.current = defaultT3DisplayName(initialAccount);
      setEmailInput(initialAccount.email);
      setAccountTier(initialAccount.tier);
      setNotes(initialAccount.notes ?? "");
      setLocked(initialAccount.locked);
      setT3ApplyLocked(Boolean(initialAccount.t3ApplyLocked));
      setProxyOverride(initialAccount.proxy);
      setShowProxyOverride(initialAccount.proxy.mode !== "inherit");
      setT3Enabled(initialAccount.t3LiveStatus.injected && initialAccount.t3LiveStatus.enabled);
      setT3DisplayName(initialDisplayNameRef.current);
      setT3DisplayNameTouched(
        Boolean(initialAccount.t3LiveStatus.displayName || initialAccount.t3Binding?.displayName)
      );
      setT3AccentColor(resolveBaselineAccent(initialAccount, initialFallbackAccentRef.current));
      setT3HiddenModels(initialAccount.t3LiveStatus.hiddenModels ?? []);
      return;
    }

    // Same account refreshed (e.g. after re-login): reconcile untouched fields while keeping user drafts.
    const reconciled = reconcileAccountDraftAfterRefresh(
      prev,
      initialAccount,
      currentEditDraftRef.current,
      {
        fallbackAccent: initialFallbackAccentRef.current,
        initialDisplayName: initialDisplayNameRef.current,
      }
    );
    initialDisplayNameRef.current = reconciled.nextInitialDisplayName;
    setEmailInput(reconciled.draft.email);
    setAccountTier(reconciled.draft.accountTier);
    setNotes(reconciled.draft.notes);
    setLocked(reconciled.draft.locked);
    setT3ApplyLocked(reconciled.draft.t3ApplyLocked);
    setProxyOverride(reconciled.draft.proxyOverride);
    if (initialAccount.proxy.mode !== "inherit") {
      setShowProxyOverride(true);
    }
    setT3Enabled(reconciled.draft.t3Enabled);
    setT3DisplayName(reconciled.draft.t3DisplayName);
    setT3AccentColor(reconciled.draft.t3AccentColor);
    setT3HiddenModels(reconciled.draft.t3HiddenModels);
  }, [initialAccount]);
  const [manualDedupe, setManualDedupe] = useState<DedupeStrategy>("merge");
  const matchedExisting = useMemo<PublicAccount | null>(() => {
    if (isEdit || isOfficialMode || isJsonMode) return null;
    if (rtInfo?.existingAccountId) {
      return existingAccounts.find((item) => item.id === rtInfo.existingAccountId) ?? null;
    }
    const clean = email.trim().toLowerCase();
    if (!clean || !clean.includes("@")) return null;
    return existingAccounts.find((item) => emailsMatch(item.email, clean)) ?? null;
  }, [isEdit, isOfficialMode, isJsonMode, rtInfo?.existingAccountId, email, existingAccounts]);
  const [busyAction, setBusyAction] = useState<"resolve" | "file" | "save" | null>(null);
  const [error, setError] = useState<string | null>(null);

  const effectiveTier: AccountTier = isEdit
    ? accountTier
    : account?.tier ?? rtInfo?.tier ?? "unknown";

  // Build deduplicated T3 Code model catalog from live T3 cache or normalized agy models
  const t3CatalogModels = useMemo<AccountModelInfo[]>(
    () => resolveAccountModelCatalog(account, rtInfo?.availableModels),
    [account, rtInfo]
  );

  const hiddenSet = useMemo(() => new Set(t3HiddenModels), [t3HiddenModels]);

  function toggleT3Model(slug: string) {
    setT3HiddenModels((prev) => {
      if (prev.includes(slug)) {
        return prev.filter((item) => item !== slug);
      }
      // Always keep at least 1 model enabled when catalog is non-empty
      const currentEnabled = t3CatalogModels.filter((m) => !prev.includes(m.id)).length;
      if (t3CatalogModels.length > 0 && currentEnabled <= 1) {
        return prev;
      }
      return [...prev, slug];
    });
  }

  // Keep T3 displayName auto-identified from email until user edits it manually
  useEffect(() => {
    if (t3DisplayNameTouched) return;
    const baseEmail = email.trim();
    if (!baseEmail) {
      if (!isEdit) setT3DisplayName("");
      return;
    }
    const synthetic = {
      email: baseEmail,
      tier: effectiveTier,
    } as PublicAccount;
    setT3DisplayName(formatT3DisplayName(synthetic, t3NameFmt));
  }, [isEdit, t3DisplayNameTouched, email, effectiveTier, t3NameFmt]);

  // Auto-preview whenever JSON payload changes
  useEffect(() => {
    if (!isJsonMode) return;
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const result = await previewImport(importSource, null, strategy);
        if (!cancelled) setPreview({ input: importSource, strategy, result });
      } catch (err) {
        if (!cancelled) setPreview({
          input: importSource,
          strategy,
          error: err instanceof Error ? err.message : String(err),
        });
      }
    }, 260);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [isJsonMode, importSource, strategy]);

  async function runAction(action: NonNullable<typeof busyAction>, perform: () => Promise<void>) {
    if (busyRef.current) return;
    busyRef.current = true;
    setError(null);
    setBusyAction(action);
    try {
      await perform();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      busyRef.current = false;
      setBusyAction(null);
    }
  }

  function updateCredentialInput(text: string) {
    setError(null);
    setCredential(text);
  }

  async function handleChooseFile() {
    if (busyRef.current) return;
    if (!isTauriRuntime()) {
      fileInputRef.current?.click();
      return;
    }
    await runAction("file", async () => {
      const chosen = await pickAndReadJsonFiles();
      if (chosen.length) setImportFiles(chosen);
    });
  }

  async function handleWebFileChange(e: React.ChangeEvent<HTMLInputElement>) {
    const files = Array.from(e.target.files ?? []);
    e.target.value = "";
    if (!files.length) return;
    await runAction("file", async () => {
      if (files.reduce((bytes, file) => bytes + file.size, 0) > MAX_IMPORT_BYTES) {
        throw new Error(t.modals.importFilesTooLarge);
      }
      const decoder = new TextDecoder("utf-8", { fatal: true });
      const chosen: JsonImportFile[] = [];
      for (const file of files) {
        try {
          chosen.push({ name: file.name, content: decoder.decode(await file.arrayBuffer()) });
        } catch {
          throw new Error(interpolate(t.modals.importFileReadError, { number: chosen.length + 1 }));
        }
      }
      setImportFiles(chosen);
    });
  }

  async function handleResolveRt() {
    if (!trimmedInput || isJsonMode) return;
    await runAction("resolve", async () => {
      const info = await resolveRtAccount({
        refreshToken: trimmedInput,
        proxy: matchedExisting?.proxy ?? { mode: "inherit", proxyUrl: "", noProxy: "" },
      });
      setResolvedRt({ input: trimmedInput, info });
      setEmailInput((prev) => prev?.trim() ? prev : null);
    });
  }

  function applyT3NamePreset(fmt: T3NameFormat) {
    setT3NameFmt(fmt);
    saveT3NameFormat(fmt);
    if (!email.trim()) {
      setT3DisplayName("");
      setT3DisplayNameTouched(false);
      return;
    }
    const target = {
      email: email.trim(),
      tier: effectiveTier,
    } as PublicAccount;
    setT3DisplayName(formatT3DisplayName(target, fmt));
    setT3DisplayNameTouched(true);
  }

  function pickRandomT3Color() {
    const candidates = colors.filter((c) => c.toUpperCase() !== t3AccentColor.toUpperCase());
    const list = candidates.length > 0 ? candidates : colors;
    setT3AccentColor((list[Math.floor(Math.random() * list.length)] ?? "#10B981").toUpperCase());
  }

  function rememberSavedAccount(updated: PublicAccount) {
    setPersistedAccount(updated);
    onAccountChanged(updated);
  }

  function validateNewT3Fields(): string | null {
    if (t3Enabled && t3CatalogModels.length > 0 && enabledModelCount === 0) {
      return t.t3ModelsKeepOneHint;
    }
    if (t3Enabled && !/^#[0-9a-f]{6}$/i.test(t3AccentColor)) {
      return t.modals.accountAccentInvalid;
    }
    return null;
  }

  async function syncNewAccountToT3IfEnabled(
    created: PublicAccount,
    wasExistingOverwrite = false
  ): Promise<boolean> {
    if (!t3Enabled) return true;
    // Preserve custom T3 display/accent when credential overwrite hit an already-enabled T3 account.
    if (
      wasExistingOverwrite &&
      created.t3LiveStatus.injected &&
      created.t3LiveStatus.enabled &&
      !t3DisplayNameTouched
    ) {
      return true;
    }
    const cleanDisplayName =
      (t3DisplayNameTouched ? t3DisplayName.trim() : "") ||
      created.t3LiveStatus.displayName ||
      t3DisplayName.trim() ||
      formatT3DisplayName(created, t3NameFmt);
    const nextColor =
      wasExistingOverwrite && created.t3LiveStatus.accentColor
        ? created.t3LiveStatus.accentColor
        : t3AccentColor;
    try {
      const result = await syncAccountToT3({
        accountId: created.id,
        instanceId: created.t3LiveStatus.instanceId || created.t3Binding?.instanceId || undefined,
        displayName: cleanDisplayName,
        accentColor: nextColor,
        enabled: true,
        syncCache: true,
        hiddenModels:
          wasExistingOverwrite &&
          created.t3LiveStatus.hiddenModels &&
          created.t3LiveStatus.hiddenModels.length > 0
            ? created.t3LiveStatus.hiddenModels
            : t3HiddenModels,
      });
      rememberSavedAccount(result.account);
      saveT3AccentColor(nextColor);
      return true;
    } catch (err) {
      setError(
        interpolate(t.modals.accountT3SyncFailed, {
          error: err instanceof Error ? err.message : String(err),
        })
      );
      return false;
    }
  }

  function findExternalT3Conflict(targetEmail: string, excludeInstanceId?: string): T3InstanceSummary | undefined {
    const clean = targetEmail.trim().toLowerCase();
    if (!clean || !clean.includes("@")) return undefined;
    return existingInstances.find((inst) => {
      if (excludeInstanceId && inst.instanceId === excludeInstanceId) return false;
      const candidate = (inst.externalEmail || inst.sandboxEmail || "").trim();
      return emailsMatch(candidate, clean);
    });
  }

  async function handleOfficialLoginCompleted(result: OfficialLoginCompleteResult) {
    const created = result.account;
    const isUpdated = result.outcome === "updated";
    setEmailInput(created.email);
    rememberSavedAccount(created);
    await runAction("save", async () => {
      if (isUpdated) {
        let msg = interpolate(t.toasts.officialLoginUpdated, { email: created.email });
        if (result.t3Resynced) msg += t.toasts.reloginT3SyncedSuffix;
        if (result.cliDefaultUpdated) msg += t.toasts.reloginCliSyncedSuffix;
        onSaved(msg);
        onClose();
        return;
      }
      if (t3Enabled && findExternalT3Conflict(created.email)) {
        onSaved(interpolate(t.toasts.officialLoginExternalT3Skipped, { email: created.email }));
        onClose();
        return;
      }
      if (!(await syncNewAccountToT3IfEnabled(created, false))) return;
      onSaved(interpolate(t.toasts.officialLoginAdded, { email: created.email }));
      onClose();
    });
  }

  const editDiff = useMemo(() => {
    if (!isEdit || !account) return null;
    return computeAccountEditDiff(account, currentEditDraft, {
      fallbackAccent: initialFallbackAccentRef.current,
      initialDisplayName: initialDisplayNameRef.current,
    });
  }, [account, currentEditDraft, isEdit]);
  const hasEditChanges = Boolean(editDiff?.hasChanges);

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (isOfficialMode) {
      void officialFlowRef.current?.submit();
      return;
    }
    if (isEdit && account && !editDiff?.hasChanges) {
      return;
    }
    if (isJsonMode && !jsonPreview) return;
    await runAction("save", async () => {
      if (isEdit && account && editDiff) {
        if (!editDiff.cleanEmail || !editDiff.cleanEmail.includes("@")) {
          setError(t.modals.accountEmailInvalid);
          return;
        }
        const { cleanEmail, changes, baseChanged, hiddenChanged, shouldSyncT3 } = editDiff;

        if (shouldSyncT3 && t3Enabled && t3CatalogModels.length > 0 && enabledModelCount === 0) {
          setError(t.t3ModelsKeepOneHint);
          return;
        }
        if (shouldSyncT3 && !/^#[0-9a-f]{6}$/i.test(t3AccentColor)) {
          setError(t.modals.accountAccentInvalid);
          return;
        }

        if (baseChanged) {
          rememberSavedAccount(await updateAccount({ id: account.id, ...changes }));
        }

        if (shouldSyncT3) {
          const cleanDisplayName =
            t3DisplayName.trim() ||
            formatT3DisplayName(
              { email: cleanEmail, tier: effectiveTier } as PublicAccount,
              t3NameFmt
            );
          const result = await syncAccountToT3({
            accountId: account.id,
            instanceId: existingT3InstanceId,
            displayName: cleanDisplayName,
            accentColor: t3AccentColor,
            enabled: t3Enabled,
            syncCache: true,
            hiddenModels: hiddenChanged || !isT3Injected ? t3HiddenModels : undefined,
          });
          rememberSavedAccount(result.account);
          saveT3AccentColor(t3AccentColor);
        }

        onSaved(t.toasts.accountSaved);
        onClose();
        return;
      }

      if (isJsonMode) {
        const res = await applyImport(importSource, null, strategy);
        onSaved(
          interpolate(t.toasts.jsonImported, {
            fmt: t.unifiedJsonBadge,
            added: res.added,
            updated: res.updated,
            skipped: res.skipped,
          })
        );
        onClose();
        return;
      }

      if (!trimmedInput) {
        setError(t.modals.accountCredentialsRequired);
        return;
      }
      const validationError = validateNewT3Fields();
      if (validationError) {
        setError(validationError);
        return;
      }

      if (matchedExisting && manualDedupe === "skip") {
        onSaved(interpolate(t.toasts.manualSkipped, { email: matchedExisting.email }));
        onClose();
        return;
      }

      const wasExisting = Boolean(matchedExisting);
      const nextProxy: AccountProxyConfig = matchedExisting?.proxy ?? {
        mode: "inherit",
        proxyUrl: "",
        noProxy: "",
      };
      const created = await addManualAccount({
        email: email.trim() || undefined,
        accentColor: !wasExisting && t3Enabled ? t3AccentColor : undefined,
        refreshToken: trimmedInput,
        accessToken: rtInfo?.accessToken || undefined,
        proxy: nextProxy,
        tier: rtInfo?.tier,
        notes: notes.trim() || undefined,
        syncToT3: false,
        onDuplicate: manualDedupe,
      });

      const isOverwrite = wasExisting || existingAccounts.some((item) => item.id === created.id);
      setEmailInput(created.email);
      rememberSavedAccount(created);

      if (isOverwrite) {
        onSaved(interpolate(t.toasts.manualOverwritten, { email: created.email }));
        onClose();
        return;
      }

      if (t3Enabled && findExternalT3Conflict(created.email)) {
        onSaved(interpolate(t.toasts.manualExternalT3Skipped, { email: created.email }));
        onClose();
        return;
      }

      if (!(await syncNewAccountToT3IfEnabled(created, false))) {
        return;
      }

      onSaved(interpolate(t.toasts.accountAdded, { email: created.email }));
      onClose();
    });
  }

  const nameFormatOptions: Array<{ key: T3NameFormat; label: string }> = [
    { key: "compact", label: t.modals.t3NameFormatCompact },
    { key: "prefix", label: t.modals.t3NameFormatPrefix },
    { key: "tier", label: t.modals.t3NameFormatTier },
    { key: "email", label: t.modals.t3NameFormatEmail },
  ];

  const showT3Details = isT3Injected || t3Enabled;
  const enabledModelCount = t3CatalogModels.filter((m) => !hiddenSet.has(m.id)).length;
  const normalizedEmail = email.trim().toLowerCase();
  const externalT3Match = useMemo(
    () => findExternalT3Conflict(normalizedEmail, existingT3InstanceId),
    [existingInstances, existingT3InstanceId, normalizedEmail]
  );
  const isCliDefaultAccount = Boolean(
    agyCliActiveEmail && normalizedEmail && emailsMatch(agyCliActiveEmail, normalizedEmail)
  );
  const jsonSummary = useMemo(() => {
    if (!jsonPreview) return { added: 0, updated: 0, skipped: 0 };
    let added = 0;
    let updated = 0;
    let skipped = 0;
    for (const item of jsonPreview.items) {
      if (!item.alreadyExists) {
        added++;
      } else if (strategy === "merge") {
        updated++;
      } else {
        skipped++;
      }
    }
    return { added, updated, skipped };
  }, [jsonPreview, strategy]);

  const modalBusy = busyAction !== null || officialState.busy !== null;
  const isAuthExpiredIssue = Boolean(isEdit && account && account.healthStatus === "auth_expired");
  const isValidationIssue = Boolean(
    isEdit && account && account.healthStatus === "validation_required"
  );

  return (
    <Dialog
      open={!suspended}
      onOpenChange={(open) => !open && !suspended && !modalBusy && onClose()}
    >
      <DialogContent
        className="max-w-[580px] max-h-[min(680px,88dvh)]"
        busy={modalBusy}
        onOpenAutoFocus={(event) => {
          if (initialSection !== "t3" || !t3SectionRef.current) return;
          event.preventDefault();
          t3SectionRef.current.focus({ preventScroll: true });
          t3SectionRef.current.scrollIntoView({ block: "nearest" });
        }}
      >
        <form onSubmit={handleSubmit} className="flex min-h-0 flex-1 flex-col">
          <DialogHeader>
            <div className="flex flex-wrap items-center gap-2">
              <DialogTitle>{isEdit ? t.accountConfig : t.modals.importTitle}</DialogTitle>
              {!isEdit && !isJsonMode && effectiveTier !== "unknown" && (
                <Badge variant={formatTierBadge(effectiveTier).variant}>
                  {formatTierBadge(effectiveTier).label}
                </Badge>
              )}
            </div>
            {isEdit && account && (
              <CopyableAccountEmail email={account.email} />
            )}
          </DialogHeader>

          <DialogBody className="space-y-4">
            {isEdit && reloginNoticeRevision > 0 && (
              <Notice variant="info" className="leading-relaxed">
                {t.modals.reloginImmediateSavedNotice}
              </Notice>
            )}
            {isAuthExpiredIssue && account && onRequestRelogin && (
              <Notice
                variant="error"
                className="flex flex-col gap-2.5 sm:flex-row sm:items-center sm:justify-between sm:gap-3"
              >
                <span className="min-w-0 flex-1 leading-relaxed">{t.modals.reloginIssueNotice}</span>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-7 shrink-0 self-start px-2.5 text-[11px] sm:self-center"
                  disabled={modalBusy}
                  onClick={() => onRequestRelogin(account)}
                >
                  <LogIn aria-hidden="true" className="h-3.5 w-3.5" />
                  <span>{t.reloginAccount}</span>
                </Button>
              </Notice>
            )}
            {isValidationIssue &&
              account &&
              (account.healthMessage ? (
                <AccountIssueAlert message={account.healthMessage} />
              ) : (
                <Notice variant="warn" className="leading-relaxed">
                  {t.modals.validationIssueNotice}
                </Notice>
              ))}

            {/* Section 1: Base Account Config */}
            <section className="space-y-2">
              <SettingHeader
                title={t.sectionBase}
                action={
                  !isEdit ? (
                    <div
                      className="ah-filter-seg"
                      role="group"
                      aria-label={t.modals.importTitle}
                    >
                      <button
                        type="button"
                        className="ah-filter-tab"
                        aria-pressed={addMethod === "official"}
                        disabled={modalBusy}
                        onClick={() => {
                          setError(null);
                          setAddMethod("official");
                        }}
                      >
                        {t.modals.tabOfficialLogin}
                      </button>
                      <button
                        type="button"
                        className="ah-filter-tab"
                        aria-pressed={addMethod === "manual"}
                        disabled={modalBusy}
                        onClick={() => {
                          setError(null);
                          setAddMethod("manual");
                        }}
                      >
                        {t.modals.tabManualImport}
                      </button>
                    </div>
                  ) : isEdit && account && onRequestRelogin && !isAuthExpiredIssue ? (
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="h-7 px-2.5 text-[11px]"
                      disabled={modalBusy}
                      onClick={() => onRequestRelogin(account)}
                    >
                      <LogIn aria-hidden="true" className="h-3.5 w-3.5" />
                      <span>{t.reloginAccount}</span>
                    </Button>
                  ) : undefined
                }
              />
              {isOfficialMode ? (
                <div className="space-y-3">
                  <OfficialLoginFlow
                    mode="new"
                    disabled={busyAction !== null}
                    flowRef={officialFlowRef}
                    onStateChange={setOfficialState}
                    validateBeforeComplete={validateNewT3Fields}
                    completeOverrides={{
                      notes: notes.trim() || undefined,
                      accentColor: t3Enabled ? t3AccentColor : undefined,
                      syncToT3: false,
                    }}
                    onCompleted={handleOfficialLoginCompleted}
                  />
                  <SettingGroup>
                    <SettingRow stack title={<Label htmlFor={`${formId}-notes`}>{t.modals.notes}</Label>}>
                      <Textarea
                        id={`${formId}-notes`}
                        rows={2}
                        value={notes}
                        disabled={modalBusy}
                        placeholder={t.modals.notesPlaceholder}
                        onChange={(e) => setNotes(e.target.value)}
                        className="min-h-14 resize-y"
                      />
                    </SettingRow>
                  </SettingGroup>
                </div>
              ) : (
              <SettingGroup>
                {!isEdit && (
                  <SettingRow
                    stack
                    title={
                      <Label htmlFor={hasFiles ? undefined : `${formId}-credentials`}>
                        {hasFiles
                          ? interpolate(t.modals.importFileCount, { count: importFiles.length })
                          : t.modals.rtOrJsonLabel}
                      </Label>
                    }
                    titleControl={
                      <div className="flex flex-wrap items-center gap-1">
                        {hasFiles && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            className="h-6 px-2 text-[11px]"
                            disabled={Boolean(busyAction)}
                            onClick={() => {
                              setImportFiles([]);
                              setError(null);
                            }}
                          >
                            {t.modals.clearImportFiles}
                          </Button>
                        )}
                        {trimmedInput && !isJsonMode && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            className="h-6 px-2 text-[11px]"
                            disabled={Boolean(busyAction)}
                            aria-busy={busyAction === "resolve"}
                            onClick={() => void handleResolveRt()}
                          >
                            {busyAction === "resolve" ? (
                              <Loader2 aria-hidden="true" className="h-3 w-3 motion-safe:animate-spin" />
                            ) : (
                              <Sparkles className="h-3 w-3" />
                            )}
                            {busyAction === "resolve" ? t.modals.rtResolving : t.modals.rtResolveBtn}
                          </Button>
                        )}
                        <Button
                          type="button"
                          variant="ghost"
                          size="sm"
                          className="h-6 px-2 text-[11px]"
                          disabled={Boolean(busyAction)}
                          aria-busy={busyAction === "file"}
                          onClick={handleChooseFile}
                        >
                          {busyAction === "file" ? (
                            <Loader2 aria-hidden="true" className="h-3 w-3 motion-safe:animate-spin" />
                          ) : (
                            <FileUp className="h-3 w-3" />
                          )}
                          {t.modals.chooseFile}
                        </Button>
                        <input
                          ref={fileInputRef}
                          type="file"
                          accept=".json,application/json"
                          multiple
                          className="hidden"
                          onChange={handleWebFileChange}
                        />
                      </div>
                    }
                    description={!isJsonMode ? t.modals.rtOrJsonHint : undefined}
                  >
                    {hasFiles ? (
                      <ol className="max-h-24 list-decimal space-y-0.5 overflow-auto rounded-md border bg-surface-subtle/60 py-2 pr-2 pl-8 text-[11px] text-muted-foreground tabular-nums">
                        {importFiles.map((file, index) => (
                          <li key={index} className="wrap-anywhere">{file.name}</li>
                        ))}
                      </ol>
                    ) : (
                      <Textarea
                        id={`${formId}-credentials`}
                        rows={isJsonMode ? 5 : 2}
                        value={credential}
                        disabled={Boolean(busyAction)}
                        onChange={(e) => updateCredentialInput(e.target.value)}
                        placeholder={t.modals.rtOrJsonPlaceholder}
                        className="min-h-14 font-mono text-[11px]"
                        autoFocus
                      />
                    )}
                  </SettingRow>
                )}

                {isJsonMode ? (
                  <JsonImportPreviewSection
                    jsonPreview={jsonPreview ?? null}
                    isPreviewing={!currentPreview}
                    jsonSummary={jsonSummary}
                    strategy={strategy}
                    onStrategyChange={setStrategy}
                    busy={Boolean(busyAction)}
                    previewError={previewError ?? null}
                    error={error}
                  />
                ) : (
                  <>
                    <SettingRow title={<Label htmlFor={`${formId}-email`}>{t.modals.accountEmail}</Label>}>
                      <Input
                        id={`${formId}-email`}
                        type="email"
                        value={email}
                        disabled={Boolean(busyAction) || locked}
                        onChange={(e) => setEmailInput(e.target.value)}
                        placeholder={isEdit ? "user@example.com" : t.modals.emailOptionalPlaceholder}
                        className="w-full sm:w-72"
                      />
                    </SettingRow>

                    {!isEdit && matchedExisting && (
                      <div className="px-3 py-2.5">
                        <Notice variant={manualDedupe === "merge" ? "warn" : "info"}>
                          <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
                            <div className="min-w-0 space-y-0.5">
                              <p className="font-medium text-foreground">
                                {interpolate(t.modals.manualDuplicateNotice, {
                                  email: matchedExisting.email,
                                  alias: matchedExisting.alias || matchedExisting.email,
                                })}
                              </p>
                              <p className="text-[11px] leading-4 text-muted-foreground">
                                {manualDedupe === "merge"
                                  ? t.modals.manualDuplicateMergeHint
                                  : t.modals.manualDuplicateSkipHint}
                              </p>
                            </div>
                            <div className="inline-flex shrink-0 rounded-md border border-border bg-background p-0.5">
                              {(["merge", "skip"] as const).map((opt) => (
                                <button
                                  key={opt}
                                  type="button"
                                  onClick={() => setManualDedupe(opt)}
                                  className={cn(
                                    "rounded-[5px] px-2 py-1 text-[11px] font-medium transition-colors",
                                    manualDedupe === opt
                                      ? "bg-muted text-foreground"
                                      : "text-muted-foreground hover:text-foreground"
                                  )}
                                >
                                  {opt === "merge"
                                    ? t.modals.dedupeOverwriteBtn
                                    : t.modals.dedupeSkipBtn}
                                </button>
                              ))}
                            </div>
                          </div>
                        </Notice>
                      </div>
                    )}

                    {isEdit && account && (
                      <SettingRow
                        title={t.modals.accountTier}
                        description={t.modals.accountTierHint}
                      >
                        <Select
                          value={accountTier}
                          onChange={(e) => setAccountTier(e.target.value as AccountTier)}
                          disabled={locked || Boolean(busyAction)}
                          aria-label={t.modals.accountTier}
                          className="w-auto min-w-[10rem] max-w-full"
                        >
                          <option value="unknown">{t.modals.accountTierAuto}</option>
                          <option value="free">Free</option>
                          <option value="pro">Pro</option>
                          {accountTier === "jio" && <option value="jio">Pro (Jio)</option>}
                          <option value="ultra">Ultra</option>
                          <option value="ultra5">Ultra 5</option>
                          <option value="ultra20">Ultra 20</option>
                        </Select>
                      </SettingRow>
                    )}

                    <SettingRow stack title={<Label htmlFor={`${formId}-notes`}>{t.modals.notes}</Label>}>
                      <Textarea
                        id={`${formId}-notes`}
                        rows={2}
                        value={notes}
                        disabled={Boolean(busyAction) || (isEdit && locked) || (!isEdit && Boolean(matchedExisting) && manualDedupe === "skip")}
                        placeholder={t.modals.notesPlaceholder}
                        onChange={(e) => setNotes(e.target.value)}
                        className="min-h-14 resize-y"
                      />
                    </SettingRow>

                    {isEdit && (
                      <SettingRow
                        title={<Label htmlFor={`${formId}-locked`}>{t.modals.lockedProtectTitle}</Label>}
                        description={t.modals.lockedProtectHint}
                      >
                        <Switch
                          id={`${formId}-locked`}
                          checked={locked}
                          disabled={Boolean(busyAction)}
                          onCheckedChange={setLocked}
                        />
                      </SettingRow>
                    )}

                    {isEdit && !showProxyOverride && proxyOverride.mode === "inherit" && (
                      <div className="px-3 py-2">
                        <button
                          type="button"
                          onClick={() => setShowProxyOverride(true)}
                          className="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground transition-colors hover:text-foreground"
                        >
                          <ChevronRight className="h-3 w-3 shrink-0" aria-hidden="true" />
                          <span>{t.modals.proxyOverrideRowLabel}</span>
                        </button>
                      </div>
                    )}

                    {isEdit && (showProxyOverride || proxyOverride.mode !== "inherit") && (
                      <SettingRow
                        title={
                          <button
                            type="button"
                            onClick={() => {
                              if (proxyOverride.mode === "inherit") setShowProxyOverride(false);
                            }}
                            className={cn(
                              "inline-flex items-center gap-1 text-left font-medium",
                              proxyOverride.mode === "inherit"
                                ? "cursor-pointer text-foreground hover:text-foreground/80"
                                : "cursor-default text-foreground"
                            )}
                          >
                            {proxyOverride.mode === "inherit" && (
                              <ChevronDown className="h-3 w-3 shrink-0 text-muted-foreground" aria-hidden="true" />
                            )}
                            <span>{t.modals.proxySettings}</span>
                          </button>
                        }
                        description={
                          <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-0.5">
                            <span>
                              {t.modals.globalProxyNow}:{" "}
                              <span className="font-mono text-foreground">
                                {globalProxyUrl.trim() ? maskUrlCredentials(globalProxyUrl) : t.proxyDirect}
                              </span>
                            </span>
                            {onOpenGlobalProxySettings && (
                              <button
                                type="button"
                                disabled={Boolean(busyAction)}
                                onClick={onOpenGlobalProxySettings}
                                className="text-[11px] text-muted-foreground underline-offset-2 transition-colors hover:text-foreground hover:underline disabled:opacity-50"
                              >
                                {t.goToGlobalProxy}
                              </button>
                            )}
                          </span>
                        }
                        stack={proxyOverride.mode === "custom"}
                      >
                        <div className={cn("flex gap-2", proxyOverride.mode === "custom" ? "w-full flex-col sm:flex-row" : "w-full sm:w-auto")}>
                          <Select
                            id={`${formId}-proxy-mode`}
                            aria-label={t.modals.proxySettings}
                            value={proxyOverride.mode}
                            disabled={Boolean(busyAction) || locked}
                            onChange={(e) => {
                              const mode = e.target.value as AccountProxyConfig["mode"];
                              setProxyOverride((prev) => ({ ...prev, mode }));
                            }}
                            className="w-full sm:w-auto sm:min-w-[10.5rem] max-w-full"
                          >
                            <option value="inherit">{t.proxyMode.inherit}</option>
                            <option value="custom">{t.proxyMode.custom}</option>
                            <option value="direct">{t.proxyMode.direct}</option>
                          </Select>
                          {proxyOverride.mode === "custom" && (
                            <Input
                              id={`${formId}-proxy-url`}
                              aria-label={t.modals.accountProxyUrl}
                              value={proxyOverride.proxyUrl}
                              placeholder="http://127.0.0.1:7890"
                              autoComplete="off"
                              spellCheck={false}
                              required
                              disabled={Boolean(busyAction) || locked}
                              onChange={(e) => {
                                const proxyUrl = e.target.value;
                                setProxyOverride((prev) => ({ ...prev, proxyUrl }));
                              }}
                              className="min-w-0 flex-1 font-mono"
                            />
                          )}
                        </div>
                      </SettingRow>
                    )}
                  </>
                )}
              </SettingGroup>
              )}
            </section>

            {/* Section 2: T3 Code Integration (Instance ID is managed automatically) */}
            {!isJsonMode && !matchedExisting && (
              <T3IntegrationSection
                sectionRef={t3SectionRef}
                formId={formId}
                isEdit={isEdit}
                account={account ?? null}
                email={email}
                busy={Boolean(busyAction)}
                isT3Injected={isT3Injected}
                existingT3InstanceId={existingT3InstanceId}
                externalT3Match={externalT3Match ?? null}
                isCliDefaultAccount={isCliDefaultAccount}
                t3Enabled={t3Enabled}
                onT3EnabledChange={setT3Enabled}
                t3ApplyLocked={t3ApplyLocked}
                onT3ApplyLockedChange={setT3ApplyLocked}
                showT3Details={showT3Details}
                t3DisplayName={t3DisplayName}
                onT3DisplayNameChange={(value) => {
                  setT3DisplayName(value);
                  setT3DisplayNameTouched(true);
                }}
                t3AccentColor={t3AccentColor}
                onT3AccentColorChange={setT3AccentColor}
                onPickRandomT3Color={pickRandomT3Color}
                t3NameFmt={t3NameFmt}
                nameFormatOptions={nameFormatOptions}
                onApplyT3NamePreset={applyT3NamePreset}
                t3CatalogModels={t3CatalogModels}
                t3HiddenModels={t3HiddenModels}
                hiddenSet={hiddenSet}
                enabledModelCount={enabledModelCount}
                onSelectAllModels={() => setT3HiddenModels([])}
                onToggleT3Model={toggleT3Model}
                onRemoveFromT3={onRemoveFromT3}
              />
            )}

            {error && <AccountIssueAlert message={error} />}
          </DialogBody>

          <DialogFooter>
            {isEdit && !hasEditChanges ? (
              <Button
                type="button"
                variant="outline"
                className="min-w-[76px]"
                disabled={modalBusy}
                onClick={onClose}
              >
                {t.close}
              </Button>
            ) : (
              <>
                <Button
                  type="button"
                  variant="outline"
                  className="min-w-[76px]"
                  disabled={modalBusy}
                  onClick={onClose}
                >
                  {t.cancel}
                </Button>
                <Button
                  type="submit"
                  variant="default"
                  className="min-w-[76px]"
                  disabled={
                    modalBusy ||
                    (isJsonMode && !jsonPreview) ||
                    (isOfficialMode && officialState.hasSession && !officialState.canComplete)
                  }
                  aria-busy={modalBusy}
                >
                  {modalBusy && <Loader2 aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />}
                  {isOfficialMode
                    ? officialState.busy === "starting"
                      ? t.modals.officialLoginGenerating
                      : officialState.busy === "completing" || busyAction === "save"
                        ? t.modals.officialLoginCompleting
                        : officialState.hasSession
                          ? t.modals.officialLoginSubmitNew
                          : t.modals.officialLoginGenerateLink
                    : busyAction === "save"
                      ? t.modals.processing
                      : isEdit
                        ? t.save
                        : isJsonMode
                          ? t.importJson
                          : matchedExisting
                            ? manualDedupe === "skip"
                              ? t.modals.dedupeSkippedAction
                              : t.modals.dedupeOverwriteBtn
                            : t.save}
                </Button>
              </>
            )}
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
