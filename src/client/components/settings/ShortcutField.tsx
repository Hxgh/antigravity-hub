import { useEffect, useRef, useState } from "react";
import { AlertTriangle, CheckCircle2, Keyboard, Loader2, RotateCcw, Sparkles, X } from "lucide-react";
import type { ShortcutCheckResult, ToggleShortcutStatus } from "@shared/types";
import {
  checkToggleShortcut,
  getToggleShortcutStatus,
  resolveToggleShortcut,
  setToggleShortcutPaused,
} from "../../api";
import { interpolate, useI18n } from "../../lib/i18n";
import {
  DEFAULT_TOGGLE_SHORTCUT,
  formatShortcutParts,
  formatShortcutReadable,
  keyboardEventToTauriShortcut,
} from "../../lib/shortcut";
import { cn } from "../../lib/utils";
import { Button } from "../ui/button";
import { Notice } from "../ui/notice";

interface ShortcutFieldProps {
  value: string;
  autoResolve: boolean;
  disabled?: boolean;
  isDesktop: boolean;
  onChange: (nextValue: string) => void;
  onRecordingChange?: (recording: boolean) => void;
}

export function ShortcutField({
  value,
  autoResolve,
  disabled = false,
  isDesktop,
  onChange,
  onRecordingChange,
}: ShortcutFieldProps) {
  const { t } = useI18n();
  const [isRecording, setIsRecording] = useState(false);
  const [recordError, setRecordError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const [resolving, setResolving] = useState(false);
  const [checkResult, setCheckResult] = useState<ShortcutCheckResult | null>(null);
  const [runtimeStatus, setRuntimeStatus] = useState<ToggleShortcutStatus | null>(null);
  const recorderRef = useRef<HTMLButtonElement>(null);
  const checkSeqRef = useRef(0);

  useEffect(() => {
    if (!isDesktop) return;
    let active = true;
    void getToggleShortcutStatus()
      .then((status) => {
        if (active) setRuntimeStatus(status);
      })
      .catch(() => {
        // Ignore when running outside desktop shell.
      });
    return () => {
      active = false;
    };
  }, [isDesktop, value]);

  useEffect(() => {
    if (!isDesktop) return;
    const trimmed = value.trim();
    if (!trimmed) {
      setCheckResult(null);
      setChecking(false);
      return;
    }
    const seq = ++checkSeqRef.current;
    setChecking(true);
    void checkToggleShortcut(trimmed)
      .then((res) => {
        if (checkSeqRef.current === seq) {
          setCheckResult(res);
        }
      })
      .catch(() => {
        if (checkSeqRef.current === seq) {
          setCheckResult(null);
        }
      })
      .finally(() => {
        if (checkSeqRef.current === seq) {
          setChecking(false);
        }
      });
  }, [isDesktop, value]);

  useEffect(() => {
    onRecordingChange?.(isRecording);
    if (!isDesktop) return;
    void setToggleShortcutPaused(isRecording).catch(() => {});
  }, [isDesktop, isRecording, onRecordingChange]);

  useEffect(() => {
    return () => {
      onRecordingChange?.(false);
      if (isDesktop) {
        void setToggleShortcutPaused(false).catch(() => {});
      }
    };
  }, [isDesktop, onRecordingChange]);

  function startRecording() {
    if (disabled || !isDesktop) return;
    setRecordError(null);
    setIsRecording(true);
    recorderRef.current?.focus();
  }

  function stopRecording() {
    setIsRecording(false);
  }

  function handleRecorderKeyDown(e: React.KeyboardEvent<HTMLButtonElement>) {
    if (!isRecording) {
      if ((e.key === "Enter" || e.key === " ") && !disabled && isDesktop) {
        e.preventDefault();
        startRecording();
      }
      return;
    }

    e.preventDefault();
    e.stopPropagation();

    const parsed = keyboardEventToTauriShortcut(e.nativeEvent);
    if (parsed.cancelled) {
      setRecordError(null);
      stopRecording();
      return;
    }
    if (parsed.errorCode === "missing_modifier") {
      setRecordError(t.modals.toggleShortcutMissingModifier);
      return;
    }
    if (parsed.errorCode === "escape") {
      setRecordError(t.modals.toggleShortcutEscapeReserved);
      return;
    }
    if (parsed.errorCode === "unsupported") {
      setRecordError(t.modals.toggleShortcutUnsupportedKey);
      return;
    }
    if (!parsed.shortcut) {
      return;
    }

    setRecordError(null);
    setIsRecording(false);
    onChange(parsed.shortcut);
  }

  async function handleAutoResolveClick() {
    if (disabled || !isDesktop || resolving) return;
    setRecordError(null);
    setResolving(true);
    try {
      const res = await resolveToggleShortcut(value.trim() || null);
      setCheckResult(res);
      if (res.normalized && res.available) {
        onChange(res.normalized);
      }
    } finally {
      setResolving(false);
    }
  }

  if (!isDesktop) {
    return (
      <Notice variant="info" className="text-xs">
        {t.modals.toggleShortcutWebNotice}
      </Notice>
    );
  }

  const trimmed = value.trim();
  const keyParts = formatShortcutParts(trimmed);
  const suggestedReadable = checkResult?.suggestedShortcut
    ? formatShortcutReadable(checkResult.suggestedShortcut)
    : null;

  return (
    <div className="w-full space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <button
          ref={recorderRef}
          type="button"
          disabled={disabled}
          data-shortcut-recording={isRecording ? "true" : undefined}
          aria-label={t.modals.toggleShortcutLabel}
          onClick={startRecording}
          onBlur={stopRecording}
          onKeyDown={handleRecorderKeyDown}
          className={cn(
            "flex min-h-9 min-w-[220px] flex-1 items-center justify-between gap-2 rounded-lg border px-3 py-1.5 text-left text-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-55",
            isRecording
              ? "border-primary bg-primary/8 text-primary ring-2 ring-primary/25"
              : "border-input bg-background text-foreground hover:border-foreground/30"
          )}
        >
          <span className="flex min-w-0 flex-1 items-center gap-2">
            <Keyboard aria-hidden="true" className="h-3.5 w-3.5 shrink-0 opacity-70" />
            {isRecording ? (
              <span className="truncate font-medium">{t.modals.toggleShortcutRecording}</span>
            ) : keyParts.length > 0 ? (
              <span className="flex flex-wrap items-center gap-1">
                {keyParts.map((part, idx) => (
                  <kbd
                    key={`${part}-${idx}`}
                    className="inline-flex min-w-[1.5rem] items-center justify-center rounded border border-border/80 bg-muted/70 px-1.5 py-0.5 font-mono text-[11px] font-medium text-foreground shadow-2xs"
                  >
                    {part}
                  </kbd>
                ))}
              </span>
            ) : (
              <span className="truncate text-muted-foreground">{t.modals.toggleShortcutDisabled}</span>
            )}
          </span>
          {checking && (
            <Loader2 aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-muted-foreground motion-safe:animate-spin" />
          )}
        </button>

        <div className="flex flex-wrap items-center gap-1.5">
          {(!trimmed || (checkResult && !checkResult.available && !checkResult.suggestedShortcut)) && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={disabled || resolving}
              onClick={() => void handleAutoResolveClick()}
              className="h-8 gap-1 px-2.5 text-[11px]"
            >
              {resolving ? (
                <Loader2 aria-hidden="true" className="h-3 w-3 motion-safe:animate-spin" />
              ) : (
                <Sparkles aria-hidden="true" className="h-3 w-3" />
              )}
              <span>{t.modals.toggleShortcutAutoResolveBtn}</span>
            </Button>
          )}
          {trimmed !== DEFAULT_TOGGLE_SHORTCUT && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={disabled}
              onClick={() => {
                setRecordError(null);
                onChange(DEFAULT_TOGGLE_SHORTCUT);
              }}
              className="h-8 gap-1 px-2.5 text-[11px]"
            >
              <RotateCcw aria-hidden="true" className="h-3 w-3" />
              <span>{t.modals.toggleShortcutReset}</span>
            </Button>
          )}
          {trimmed && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={disabled}
              onClick={() => {
                setRecordError(null);
                setCheckResult(null);
                onChange("");
              }}
              className="h-8 gap-1 px-2 text-[11px] text-muted-foreground hover:text-foreground"
            >
              <X aria-hidden="true" className="h-3 w-3" />
              <span>{t.modals.toggleShortcutDisable}</span>
            </Button>
          )}
        </div>
      </div>

      {recordError && (
        <Notice role="alert" variant="error" className="text-[11px]">
          {recordError}
        </Notice>
      )}

      {!recordError &&
        runtimeStatus?.resolvedFromShortcut &&
        runtimeStatus.activeShortcut === trimmed && (
          <Notice variant="warn" className="text-[11px]">
            {interpolate(t.modals.toggleShortcutStartupResolved, {
              from: formatShortcutReadable(runtimeStatus.resolvedFromShortcut),
              to: formatShortcutReadable(runtimeStatus.activeShortcut),
            })}
          </Notice>
        )}

      {!recordError && trimmed && checkResult && !checkResult.available && (
        <Notice
          role="alert"
          variant={autoResolve ? "warn" : "error"}
          className="space-y-1.5 text-[11px]"
        >
          <div className="flex items-start gap-1.5">
            <AlertTriangle aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <div className="min-w-0 flex-1 space-y-1">
              <p className="font-medium wrap-anywhere">
                {checkResult.conflictReason ?? checkResult.message}
              </p>
              {autoResolve && suggestedReadable && (
                <p className="opacity-90">
                  {interpolate(t.modals.toggleShortcutAutoResolvePending, {
                    shortcut: suggestedReadable,
                  })}
                </p>
              )}
            </div>
            {checkResult.suggestedShortcut && suggestedReadable && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={disabled}
                onClick={() => onChange(checkResult.suggestedShortcut!)}
                className="h-7 shrink-0 px-2 text-[11px]"
              >
                {interpolate(t.modals.toggleShortcutUseSuggested, {
                  shortcut: suggestedReadable,
                })}
              </Button>
            )}
          </div>
        </Notice>
      )}

      {!recordError && trimmed && checkResult?.available && (
        <p className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
          <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-status-success" />
          <span>
            {runtimeStatus?.registered && runtimeStatus.activeShortcut === checkResult.normalized
              ? interpolate(t.modals.toggleShortcutActiveOk, {
                  shortcut: formatShortcutReadable(checkResult.normalized),
                })
              : t.modals.toggleShortcutCheckOk}
          </span>
        </p>
      )}
    </div>
  );
}
