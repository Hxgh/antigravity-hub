import { describe, expect, it } from "vitest";
import type { QuotaSnapshot } from "../src/shared/types";
import { formatIssueText, getQuotaIssue } from "../src/client/lib/account-issue";

const googleSignIn = "https://accounts.google.com/v3/signin/continue";

describe("account failure details", () => {
  it("returns the exact error text verbatim without stripping or parsing URLs", () => {
    const url = `${googleSignIn}?continue=https%3A%2F%2Fexample.test&state=fixture-only`;
    expect(
      formatIssueText({
        status: "validation_required",
        errorCode: "VALIDATION_REQUIRED",
        message: `Verify your account\n${url}`,
      })
    ).toBe(`VALIDATION_REQUIRED\nVerify your account\n${url}`);

    expect(
      formatIssueText({
        status: "tos_violation",
        message: "Account restricted due to policy violation",
      })
    ).toBe("Account restricted due to policy violation");
  });

  it("uses the quota failure status even when a later probe changes account health", () => {
    const quota: QuotaSnapshot = {
      checkedAt: "2026-01-01T00:00:00Z",
      groups: [],
      lastError: "Confirmation needed",
      lastErrorStatus: "validation_required",
    };
    expect(getQuotaIssue({ healthStatus: "rate_limited", quota })).toEqual({
      status: "validation_required",
      message: "Confirmation needed",
    });
    expect(
      getQuotaIssue({
        healthStatus: "healthy",
        healthMessage: "Ignored",
        quota: { ...quota, lastError: undefined },
      })
    ).toBeNull();
    expect(
      getQuotaIssue({
        healthStatus: "tos_violation",
        healthMessage: "403 TOS_VIOLATION",
        quota: undefined,
      })
    ).toEqual({
      status: "tos_violation",
      message: "403 TOS_VIOLATION",
    });
  });

  it("detects legacy validation errors containing a Google sign-in link", () => {
    const quota: QuotaSnapshot = {
      checkedAt: "2026-01-01T00:00:00Z",
      groups: [],
      lastError: `${googleSignIn}?state=fixture-only`,
    };
    expect(getQuotaIssue({ healthStatus: "error", quota })).toEqual({
      status: "validation_required",
      message: `${googleSignIn}?state=fixture-only`,
    });
  });
});
