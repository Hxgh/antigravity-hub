import type { AccountHealthStatus, PublicAccount } from "@shared/types";

export interface AccountIssue {
  status: AccountHealthStatus;
  message: string;
  errorCode?: string;
}

export function formatIssueText(issue: AccountIssue): string {
  return [issue.errorCode, issue.message].filter((part) => Boolean(part && part.trim())).join("\n");
}

export function extractGoogleVerificationUrl(text: string): string | null {
  const prefix = "https://accounts.google.com/";
  let searchFrom = 0;

  while (true) {
    const rel = text.indexOf(prefix, searchFrom);
    if (rel === -1) return null;
    const rest = text.slice(rel);
    let end = rest.length;
    for (let i = 0; i < rest.length; i++) {
      const ch = rest[i]!;
      if (/\s/.test(ch) || `"'<>)]`.includes(ch)) {
        end = i;
        break;
      }
    }
    const candidate = rest.slice(0, end);
    try {
      const parsed = new URL(candidate);
      if (
        parsed.protocol === "https:" &&
        parsed.hostname === "accounts.google.com" &&
        !parsed.username &&
        !parsed.password &&
        !parsed.port &&
        (parsed.pathname.startsWith("/v3/signin") ||
          parsed.pathname.startsWith("/signin") ||
          parsed.pathname.startsWith("/o/oauth2/"))
      ) {
        return candidate;
      }
    } catch {
      // Ignore malformed candidate and keep scanning.
    }
    searchFrom = rel + prefix.length;
  }
}

export function classifyErrorMessage(message: string): AccountIssue {
  const upper = message.toUpperCase();

  if (
    upper.includes("TOS_VIOLATION") ||
    (/(?:^|\D)403(?:\D|$)/.test(upper) &&
      (upper.includes("TOS") ||
        upper.includes("TERMS") ||
        upper.includes("VIOLATION") ||
        upper.includes("SUSPENDED") ||
        upper.includes("DISABLED")))
  ) {
    return { status: "tos_violation", message };
  }

  if (
    upper.includes("VALIDATION_REQUIRED") ||
    upper.includes("VERIFY YOUR ACCOUNT") ||
    upper.includes("ACCOUNTS.GOOGLE.COM/V3/SIGNIN") ||
    upper.includes("ACCOUNTS.GOOGLE.COM/SIGNIN")
  ) {
    return { status: "validation_required", message };
  }

  if (
    upper.includes("UNAUTHENTICATED") ||
    upper.includes("INVALID_GRANT") ||
    upper.includes("SIGN IN ONCE") ||
    upper.includes("TOKEN HAS BEEN EXPIRED OR REVOKED") ||
    upper.includes("AUTHENTICATION REQUIRED") ||
    upper.includes("PLEASE VISIT THE URL TO LOG IN") ||
    upper.includes("WAITING FOR AUTHENTICATION") ||
    upper.includes("AUTHENTICATION FAILED") ||
    upper.includes("NOT LOGGED INTO ANTIGRAVITY") ||
    upper.includes("AUTH_REQUIRED") ||
    /(?:^|\D)401(?:\D|$)/.test(upper)
  ) {
    return { status: "auth_expired", message };
  }

  if (
    /(?:^|\D)429(?:\D|$)/.test(upper) ||
    upper.includes("RESOURCE_EXHAUSTED") ||
    upper.includes("RATE LIMIT")
  ) {
    return { status: "rate_limited", message };
  }

  if (
    upper.includes("PROXYCONNECT") ||
    upper.includes("CONNECTION REFUSED") ||
    upper.includes("SOCKS") ||
    upper.includes("TIMED OUT") ||
    upper.includes("CONTEXT DEADLINE EXCEEDED") ||
    upper.includes("NO SUCH HOST") ||
    upper.includes("TLS HANDSHAKE") ||
    message.includes("代理连接") ||
    message.includes("执行超时")
  ) {
    return { status: "proxy_error", message };
  }

  return { status: "error", message };
}

export function isDiagnosticError(issue: AccountIssue): boolean {
  if (issue.status !== "error" || Boolean(issue.errorCode?.trim())) {
    return true;
  }
  const trimmed = issue.message.trim();
  return (
    trimmed.includes("\n") ||
    trimmed.length > 90 ||
    /https?:\/\//i.test(trimmed) ||
    /^(?:Error:|agy\b|API\b)/i.test(trimmed)
  );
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
    return classifyErrorMessage(quotaMessage);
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
