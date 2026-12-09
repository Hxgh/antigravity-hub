import { useRef } from "react";
import { Check, Copy, Link2 } from "lucide-react";
import {
  classifyErrorMessage,
  extractGoogleVerificationUrl,
  formatIssueText,
  isDiagnosticError,
  type AccountIssue,
} from "../lib/account-issue";
import { formatHealthBadge } from "../lib/format";
import { useI18n } from "../lib/i18n";
import { useCopyFeedback } from "../lib/use-copy-feedback";
import { cn } from "../lib/utils";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Textarea } from "./ui/input";
import { Notice } from "./ui/notice";

export function CopyableAccountEmail({
  email,
  className,
}: {
  email: string;
  className?: string;
}) {
  const { t } = useI18n();
  const emailRef = useRef<HTMLSpanElement>(null);
  const { status, copy } = useCopyFeedback();

  return (
    <div className={cn("flex flex-wrap items-center gap-1.5", className)}>
      <span
        ref={emailRef}
        className="wrap-anywhere select-all font-mono text-[11px] text-muted-foreground"
      >
        {email}
      </span>
      <button
        type="button"
        aria-label={`${t.issueDetails.copyAccount} · ${email}`}
        onClick={() => void copy(email, { key: "email", fallbackTarget: emailRef.current })}
        className="inline-flex h-5 shrink-0 items-center gap-1 rounded border border-border/70 bg-surface-subtle/70 px-1.5 text-[10.5px] font-medium text-muted-foreground transition-colors hover:bg-soft hover:text-foreground"
      >
        {status === "copied" ? (
          <Check aria-hidden="true" className="size-3 text-status-success" />
        ) : (
          <Copy aria-hidden="true" className="size-3" />
        )}
        <span>{status === "copied" ? t.copied : t.copy}</span>
      </button>
      <span role="status" className="text-[10.5px] text-muted-foreground">
        {status === "error" ? (
          t.issueDetails.copyFailed
        ) : (
          status === "copied" && <span className="sr-only">{t.copied}</span>
        )}
      </span>
    </div>
  );
}

export function AccountIssueDetails({
  issue,
  showHealthReason = true,
  rows = 4,
  textareaClassName,
}: {
  issue: AccountIssue;
  showHealthReason?: boolean;
  rows?: number;
  textareaClassName?: string;
}) {
  const { t } = useI18n();
  const text = formatIssueText(issue);
  const rawVerificationUrl = text ? extractGoogleVerificationUrl(text) : null;
  const verificationUrl =
    rawVerificationUrl && rawVerificationUrl !== text.trim() ? rawVerificationUrl : null;
  const textRef = useRef<HTMLTextAreaElement>(null);
  const { status, copiedKey, copy } = useCopyFeedback();

  return (
    <div className="space-y-2.5">
      {showHealthReason && (
        <p className="text-xs text-muted-foreground">
          {t.healthReason[issue.status] ?? t.healthReason.error}
        </p>
      )}
      {text && (
        <Textarea
          ref={textRef}
          aria-label={t.issueDetails.diagnostic}
          readOnly
          value={text}
          rows={rows}
          onFocus={(e) => e.currentTarget.select()}
          className={cn("resize-y break-all font-mono text-[11px]", textareaClassName)}
        />
      )}
      <div className="flex flex-wrap items-center gap-2">
        {text && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => void copy(text, { key: "full", fallbackTarget: textRef.current })}
          >
            {status === "copied" && copiedKey === "full" ? (
              <Check aria-hidden="true" className="size-3.5" />
            ) : (
              <Copy aria-hidden="true" className="size-3.5" />
            )}
            {status === "copied" && copiedKey === "full" ? t.copied : t.copy}
          </Button>
        )}
        {verificationUrl && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() =>
              void copy(verificationUrl, { key: "url", fallbackTarget: textRef.current })
            }
          >
            {status === "copied" && copiedKey === "url" ? (
              <Check aria-hidden="true" className="size-3.5" />
            ) : (
              <Link2 aria-hidden="true" className="size-3.5" />
            )}
            {status === "copied" && copiedKey === "url"
              ? t.copied
              : t.issueDetails.copyVerificationLink}
          </Button>
        )}
        <span role="status" className="text-[11px] text-muted-foreground">
          {status === "error"
            ? t.issueDetails.copyFailed
            : status === "copied" && <span className="sr-only">{t.copied}</span>}
        </span>
      </div>
    </div>
  );
}

export function AccountIssueAlert({
  message,
  className,
}: {
  message: string;
  className?: string;
}) {
  const { t } = useI18n();
  const issue = classifyErrorMessage(message);
  const inlineRef = useRef<HTMLSpanElement>(null);
  const { status, copy } = useCopyFeedback();

  const variant =
    issue.status === "tos_violation" || issue.status === "error" ? "error" : "warn";

  if (!isDiagnosticError(issue)) {
    return (
      <Notice role="alert" variant={variant} className={cn("space-y-1.5", className)}>
        <div className="flex items-start justify-between gap-2">
          <span ref={inlineRef} className="min-w-0 flex-1 select-all wrap-anywhere">
            {message}
          </span>
          <button
            type="button"
            aria-label={t.copy}
            onClick={() => void copy(message, { key: "inline", fallbackTarget: inlineRef.current })}
            className="inline-flex h-5 shrink-0 items-center gap-1 rounded border border-current/20 bg-background/60 px-1.5 text-[10.5px] font-medium transition-colors hover:bg-background/90"
          >
            {status === "copied" ? (
              <Check aria-hidden="true" className="size-3" />
            ) : (
              <Copy aria-hidden="true" className="size-3" />
            )}
            <span>{status === "copied" ? t.copied : t.copy}</span>
          </button>
        </div>
        {status === "error" && (
          <p role="status" className="text-[11px] opacity-90">
            {t.issueDetails.copyFailed}
          </p>
        )}
      </Notice>
    );
  }

  const badge = formatHealthBadge(issue.status, t.health);
  const hasClassifiedReason = issue.status !== "error";

  return (
    <Notice role="alert" variant={variant} className={cn("space-y-2.5", className)}>
      <div className="flex flex-wrap items-center gap-2">
        {hasClassifiedReason ? (
          <>
            <Badge variant={badge.variant} className="h-[18px] px-1.5 text-[10px]">
              {badge.label}
            </Badge>
            <span className="min-w-0 flex-1 text-xs">
              {t.healthReason[issue.status]}
            </span>
          </>
        ) : (
          <span className="text-xs font-medium">{t.issueDetails.diagnostic}</span>
        )}
      </div>
      <AccountIssueDetails
        key={message}
        issue={issue}
        showHealthReason={false}
        rows={3}
        textareaClassName="bg-background text-foreground"
      />
    </Notice>
  );
}
