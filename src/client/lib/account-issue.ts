import type { AccountHealthStatus, PublicAccount } from "@shared/types";

export interface AccountIssue {
  status: AccountHealthStatus;
  message: string;
  errorCode?: string;
}

export function formatIssueText(issue: AccountIssue): string {
  return [issue.errorCode, issue.message].filter((part) => Boolean(part && part.trim())).join("\n");
}

export function getQuotaIssue(
  account: Pick<PublicAccount, "healthStatus" | "healthMessage" | "quota">
): AccountIssue | null {
  const quotaMessage = account.quota?.lastError;
  if (quotaMessage) {
    if (account.quota?.lastErrorStatus) {
      return { status: account.quota.lastErrorStatus, message: quotaMessage };
    }
    if (account.healthMessage === quotaMessage) {
      return { status: account.healthStatus, message: quotaMessage };
    }
    const upper = quotaMessage.toUpperCase();
    if (
      upper.includes("VALIDATION_REQUIRED") ||
      upper.includes("VERIFY YOUR ACCOUNT") ||
      upper.includes("ACCOUNTS.GOOGLE.COM/V3/SIGNIN") ||
      upper.includes("ACCOUNTS.GOOGLE.COM/SIGNIN")
    ) {
      return { status: "validation_required", message: quotaMessage };
    }
    return { status: "error", message: quotaMessage };
  }
  if (
    account.healthMessage &&
    account.healthStatus !== "healthy" &&
    account.healthStatus !== "unchecked" &&
    account.healthStatus !== "disabled"
  ) {
    return { status: account.healthStatus, message: account.healthMessage };
  }
  return null;
}
