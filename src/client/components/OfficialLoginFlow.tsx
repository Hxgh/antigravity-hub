import { useEffect, useId, useRef, useState } from "react";
import { Check, Copy, ExternalLink, Loader2, LogIn, RotateCw } from "lucide-react";
import type {
  AccountProxyConfig,
  OfficialLoginCompleteResult,
  OfficialLoginStartResult,
  PublicAccount,
} from "@shared/types";
import {
  cancelOfficialLogin,
  completeOfficialLogin,
  openAuthBrowserUrl,
  startOfficialLogin,
} from "../api";
import { copyTextToClipboard } from "../lib/clipboard";
import { interpolate, useI18n } from "../lib/i18n";
import { maskUrlCredentials } from "../lib/format";
import { SettingGroup, SettingRow } from "./SettingPrimitives";
import { Button } from "./ui/button";
import { Textarea } from "./ui/input";
import { Label } from "./ui/label";
import { Notice } from "./ui/notice";

export interface OfficialLoginFlowHandle {
  submit: () => Promise<void>;
  cancelSession: () => Promise<void>;
}

export interface OfficialLoginFlowState {
  hasSession: boolean;
  canComplete: boolean;
  busy: "starting" | "completing" | null;
}

export interface OfficialLoginFlowProps {
  mode: "new" | "relogin";
  account?: PublicAccount;
  proxyOverride?: AccountProxyConfig;
  disabled?: boolean;
  flowRef?: React.MutableRefObject<OfficialLoginFlowHandle | null>;
  onStateChange?: (state: OfficialLoginFlowState) => void;
  validateBeforeComplete?: () => string | null;
  completeOverrides?: {
    alias?: string;
    accentColor?: string;
    notes?: string;
    syncToT3?: boolean;
  };
  onCompleted: (result: OfficialLoginCompleteResult) => void | Promise<void>;
}

const DEFAULT_INHERIT_PROXY: AccountProxyConfig = {
  mode: "inherit",
  proxyUrl: "",
  noProxy: "",
};

function isSyntheticEmail(email?: string | null): boolean {
  const normalized = (email ?? "").trim().toLowerCase();
  return (
    !normalized ||
    normalized.endsWith("@unknown.local") ||
    normalized.endsWith("@antigravity.local")
  );
}

export function OfficialLoginFlow({
  mode,
  account,
  proxyOverride = DEFAULT_INHERIT_PROXY,
  disabled = false,
  flowRef,
  onStateChange,
  validateBeforeComplete,
  completeOverrides,
  onCompleted,
}: OfficialLoginFlowProps) {
  const { t } = useI18n();
  const fieldId = useId();
  const [session, setSession] = useState<OfficialLoginStartResult | null>(null);
  const [callbackInput, setCallbackInput] = useState("");
  const [busy, setBusy] = useState<"starting" | "completing" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copiedUrl, setCopiedUrl] = useState(false);

  const activeSessionIdRef = useRef<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);
  const callbackInputRef = useRef<HTMLTextAreaElement>(null);
  const busyRef = useRef<"starting" | "completing" | null>(null);

  useEffect(() => {
    activeSessionIdRef.current = session?.sessionId ?? null;
  }, [session?.sessionId]);

  useEffect(() => {
    busyRef.current = busy;
    onStateChange?.({
      hasSession: Boolean(session),
      canComplete: Boolean(session && callbackInput.trim()),
      busy,
    });
  }, [busy, callbackInput, onStateChange, session]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      if (activeSessionIdRef.current) {
        void cancelOfficialLogin(activeSessionIdRef.current).catch(() => {});
        activeSessionIdRef.current = null;
      }
    };
  }, []);

  async function cancelActiveSession() {
    const prevId = activeSessionIdRef.current;
    activeSessionIdRef.current = null;
    setSession(null);
    setCallbackInput("");
    if (prevId) {
      await cancelOfficialLogin(prevId).catch(() => false);
    }
  }

  async function handleStartLogin() {
    if (busyRef.current || disabled) return;
    setError(null);
    setBusy("starting");
    busyRef.current = "starting";
    try {
      if (activeSessionIdRef.current) {
        await cancelActiveSession();
      }
      const nextSession = await startOfficialLogin({
        accountId: mode === "relogin" ? account?.id : undefined,
        proxy: proxyOverride,
      });
      activeSessionIdRef.current = nextSession.sessionId;
      setSession(nextSession);
      setCallbackInput("");
      window.setTimeout(() => callbackInputRef.current?.focus(), 20);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      busyRef.current = null;
      setBusy(null);
    }
  }

  async function handleCompleteLogin() {
    if (busyRef.current || disabled || !session) return;
    const trimmed = callbackInput.trim().replace(/^["']|["']$/g, "").trim();
    if (!trimmed) {
      setError(t.modals.officialLoginInputRequired);
      return;
    }
    if (/[\r\n]/.test(trimmed)) {
      setError(t.modals.officialLoginMultilineError);
      return;
    }
    if (validateBeforeComplete) {
      const validationErr = validateBeforeComplete();
      if (validationErr) {
        setError(validationErr);
        return;
      }
    }

    setError(null);
    setBusy("completing");
    busyRef.current = "completing";
    try {
      const result = await completeOfficialLogin({
        sessionId: session.sessionId,
        callbackInput: trimmed,
        alias: completeOverrides?.alias,
        accentColor: completeOverrides?.accentColor,
        notes: completeOverrides?.notes,
        syncToT3: completeOverrides?.syncToT3,
      });
      // Backend consumed the session; clear ref before notifying parent so unmount doesn't cancel.
      activeSessionIdRef.current = null;
      setSession(null);
      setCallbackInput("");
      await onCompleted(result);
    } catch (err) {
      // Server consumed and discarded the staging session if code exchange/email guard ran.
      activeSessionIdRef.current = null;
      setSession(null);
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      busyRef.current = null;
      setBusy(null);
    }
  }

  async function handleCopyUrl() {
    if (!session) return;
    if (await copyTextToClipboard(session.authUrl)) {
      setCopiedUrl(true);
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedUrl(false), 1600);
    }
  }

  async function handleOpenBrowser() {
    if (!session) return;
    setError(null);
    try {
      await openAuthBrowserUrl(session.authUrl);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  if (flowRef) {
    flowRef.current = {
      submit: async () => {
        if (!session) {
          await handleStartLogin();
        } else {
          await handleCompleteLogin();
        }
      },
      cancelSession: cancelActiveSession,
    };
  }

  const isBusy = Boolean(busy) || disabled;
  const customReloginProxyLabel =
    proxyOverride.mode === "custom"
      ? maskUrlCredentials(proxyOverride.proxyUrl) || t.proxyMode.custom
      : proxyOverride.mode === "direct"
        ? t.proxyMode.direct
        : null;

  return (
    <div className="space-y-3">
      {mode === "new" && <Notice>{t.modals.officialLoginDedupeHint}</Notice>}

      {mode === "relogin" && account && (
        <>
          {!isSyntheticEmail(account.email) ? (
            <Notice>
              {interpolate(t.modals.reloginEmailGuardHint, { email: account.email })}
            </Notice>
          ) : (
            <Notice>{t.modals.reloginSyntheticNotice}</Notice>
          )}
          {proxyOverride.mode !== "inherit" && (
            <Notice variant={account.locked ? "warn" : "info"}>
              {account.locked
                ? t.modals.reloginLockedProxyHint
                : interpolate(t.modals.reloginCustomProxyNotice, {
                    proxy: customReloginProxyLabel ?? t.proxyMode.direct,
                  })}
            </Notice>
          )}
        </>
      )}

      <SettingGroup>

        <SettingRow
          stack
          title={<span>{t.modals.officialLoginStep1Title}</span>}
          titleControl={
            session ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="h-6 px-2 text-[11px]"
                disabled={isBusy}
                onClick={() => void handleStartLogin()}
              >
                {busy === "starting" ? (
                  <Loader2 aria-hidden="true" className="h-3 w-3 motion-safe:animate-spin" />
                ) : (
                  <RotateCw aria-hidden="true" className="h-3 w-3" />
                )}
                <span>{t.modals.officialLoginRegenerate}</span>
              </Button>
            ) : undefined
          }
          description={!session ? t.modals.officialLoginStep1Hint : undefined}
        >
          {!session ? (
            <div className="pt-0.5">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={isBusy}
                aria-busy={busy === "starting"}
                onClick={() => void handleStartLogin()}
              >
                {busy === "starting" ? (
                  <Loader2 aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />
                ) : (
                  <LogIn aria-hidden="true" className="h-3.5 w-3.5" />
                )}
                <span>
                  {busy === "starting"
                    ? t.modals.officialLoginGenerating
                    : t.modals.officialLoginGenerateLink}
                </span>
              </Button>
            </div>
          ) : (
            <div className="space-y-2">
              <div className="max-h-16 overflow-y-auto break-all select-all rounded-md border bg-surface-subtle/60 px-2.5 py-1.5 font-mono text-[10.5px] leading-relaxed text-muted-foreground">
                {session.authUrl}
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={isBusy}
                  onClick={() => void handleOpenBrowser()}
                >
                  <ExternalLink aria-hidden="true" className="h-3.5 w-3.5" />
                  <span>{t.modals.officialLoginOpenBrowser}</span>
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={isBusy}
                  onClick={() => void handleCopyUrl()}
                >
                  {copiedUrl ? (
                    <Check aria-hidden="true" className="h-3.5 w-3.5" />
                  ) : (
                    <Copy aria-hidden="true" className="h-3.5 w-3.5" />
                  )}
                  <span>{copiedUrl ? t.copied : t.copy}</span>
                </Button>
              </div>
            </div>
          )}
        </SettingRow>

        {session && (
          <SettingRow
            stack
            title={<Label htmlFor={`${fieldId}-callback`}>{t.modals.officialLoginStep2Label}</Label>}
            description={t.modals.officialLoginStep2Hint}
          >
            <Textarea
              ref={callbackInputRef}
              id={`${fieldId}-callback`}
              rows={2}
              value={callbackInput}
              disabled={isBusy}
              onChange={(e) => {
                setError(null);
                setCallbackInput(e.target.value);
              }}
              placeholder={t.modals.officialLoginStep2Placeholder}
              className="min-h-14 font-mono text-[11px]"
              autoFocus
            />
          </SettingRow>
        )}
      </SettingGroup>

      {error && (
        <Notice role="alert" variant="error">
          {error}
        </Notice>
      )}
    </div>
  );
}
