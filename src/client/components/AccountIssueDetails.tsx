import { useRef, useState } from "react";
import { Check, Copy } from "lucide-react";
import { formatIssueText, type AccountIssue } from "../lib/account-issue";
import { copyTextToClipboard } from "../lib/clipboard";
import { useI18n } from "../lib/i18n";
import { Button } from "./ui/button";
import { Textarea } from "./ui/input";

export function AccountIssueDetails({ issue }: { issue: AccountIssue }) {
  const { t } = useI18n();
  const text = formatIssueText(issue);
  const textRef = useRef<HTMLTextAreaElement>(null);
  const [feedback, setFeedback] = useState<"copied" | "error" | null>(null);

  async function handleCopy() {
    if (await copyTextToClipboard(text)) {
      setFeedback("copied");
    } else {
      setFeedback("error");
      textRef.current?.select();
    }
  }

  return (
    <div className="space-y-2.5">
      <p className="text-xs text-muted-foreground">{t.healthReason[issue.status] ?? t.healthReason.error}</p>
      {text && (
        <Textarea
          ref={textRef}
          aria-label={t.issueDetails.diagnostic}
          readOnly
          value={text}
          rows={4}
          onFocus={(e) => e.currentTarget.select()}
          className="resize-y break-all font-mono text-[11px]"
        />
      )}
      <div className="flex flex-wrap items-center gap-2">
        {text && (
          <Button size="sm" variant="outline" onClick={() => void handleCopy()}>
            {feedback === "copied" ? (
              <Check aria-hidden="true" className="size-3.5" />
            ) : (
              <Copy aria-hidden="true" className="size-3.5" />
            )}
            {feedback === "copied" ? t.copied : t.copy}
          </Button>
        )}
        <span role="status" className="text-[11px] text-muted-foreground">
          {feedback === "error"
            ? t.issueDetails.copyFailed
            : feedback === "copied" && <span className="sr-only">{t.copied}</span>}
        </span>
      </div>
    </div>
  );
}
