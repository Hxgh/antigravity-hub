import type { AccountHealthStatus, PublicAccount } from "@shared/types";
import { isIssueHealthStatus } from "../components/AccountCard";

export type AccountFilterStatus = "all" | "available" | "issues" | "disabled";

export interface AccountStatusCounts {
  all: number;
  available: number;
  issues: number;
  disabled: number;
}

export function countAccountStatuses(
  accounts: readonly PublicAccount[],
  isIssue: (status: AccountHealthStatus) => boolean = isIssueHealthStatus
): AccountStatusCounts {
  let active = 0;
  let available = 0;
  let issues = 0;
  let disabled = 0;
  for (const acc of accounts) {
    if (acc.disabled) {
      disabled++;
    } else {
      active++;
      if (isIssue(acc.healthStatus)) {
        issues++;
      } else {
        available++;
      }
    }
  }
  return { all: active, available, issues, disabled };
}

export function filterAccounts(
  accounts: readonly PublicAccount[],
  search: string,
  filterStatus: AccountFilterStatus,
  isIssue: (status: AccountHealthStatus) => boolean = isIssueHealthStatus
): PublicAccount[] {
  const query = search.trim().toLowerCase();
  return accounts.filter((acc) => {
    if (query) {
      const hay =
        `${acc.email} ${acc.t3LiveStatus.displayName ?? ""} ${acc.notes ?? ""}`.toLowerCase();
      if (!hay.includes(query)) return false;
    }
    if (filterStatus === "disabled") return acc.disabled;
    if (acc.disabled) return false;
    if (filterStatus === "available") return !isIssue(acc.healthStatus);
    if (filterStatus === "issues") return isIssue(acc.healthStatus);
    return true;
  });
}
