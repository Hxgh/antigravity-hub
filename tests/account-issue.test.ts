import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { QuotaSnapshot } from "../src/shared/types";
import {
  AccountIssueAlert,
  CopyableAccountEmail,
} from "../src/client/components/AccountIssueDetails";
import { OfficialLoginFlow } from "../src/client/components/OfficialLoginFlow";
import {
  classifyErrorMessage,
  extractGoogleVerificationUrl,
  formatIssueText,
  getQuotaIssue,
  isDiagnosticError,
} from "../src/client/lib/account-issue";
import { I18nProvider } from "../src/client/lib/i18n";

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

  it("classifies CLI errors and extracts Google verification URLs across flows", () => {
    const verifyUrl = `${googleSignIn}?continue=https%3A%2F%2Fexample.test%2Fcb&dsh=${"segment-".repeat(12)}`;
    const eligibilityError = `Error: Eligibility check failed: Your current account is not eligible for Antigravity. Verify your account to continue. Please verify your account in your browser to continue: ${verifyUrl}`;

    const issue = classifyErrorMessage(eligibilityError);
    expect(issue).toEqual({ status: "validation_required", message: eligibilityError });
    expect(isDiagnosticError(issue)).toBe(true);
    expect(extractGoogleVerificationUrl(eligibilityError)).toBe(verifyUrl);
    expect(extractGoogleVerificationUrl("https://evil.example.test/v3/signin/continue")).toBeNull();
    expect(extractGoogleVerificationUrl("https://accounts.google.com/mail/u/0")).toBeNull();

    expect(classifyErrorMessage("403 Forbidden: TOS_VIOLATION").status).toBe("tos_violation");
    expect(classifyErrorMessage("UNAUTHENTICATED: invalid_grant").status).toBe("auth_expired");
    expect(classifyErrorMessage("429 RESOURCE_EXHAUSTED").status).toBe("rate_limited");
    expect(classifyErrorMessage("proxyconnect tcp: connection refused").status).toBe("proxy_error");

    const shortValidation = classifyErrorMessage("请粘贴 Google 授权码或完整回调 URL。");
    expect(shortValidation.status).toBe("error");
    expect(isDiagnosticError(shortValidation)).toBe(false);

    const alertHtml = renderToStaticMarkup(
      createElement(I18nProvider, {
        children: createElement(AccountIssueAlert, { message: eligibilityError }),
      })
    );
    expect(alertHtml).toContain("<textarea");
    expect(alertHtml).toContain("break-all");
    expect(alertHtml).toContain(verifyUrl.replaceAll("&", "&amp;"));
    expect(alertHtml).toContain("复制验证链接");

    const bareUrlHtml = renderToStaticMarkup(
      createElement(I18nProvider, {
        children: createElement(AccountIssueAlert, { message: verifyUrl }),
      })
    );
    expect(bareUrlHtml).not.toContain("复制验证链接");

    const emailHtml = renderToStaticMarkup(
      createElement(I18nProvider, {
        children: createElement(CopyableAccountEmail, { email: "fixture-user@example.com" }),
      })
    );
    expect(emailHtml).toContain("fixture-user@example.com");
    expect(emailHtml).toContain("复制账号 · fixture-user@example.com");

    const flowHtml = renderToStaticMarkup(
      createElement(I18nProvider, {
        children: createElement(OfficialLoginFlow, {
          mode: "relogin",
          onCompleted: () => {},
        }),
      })
    );
    expect(flowHtml).toContain("1. 获取并打开官方登录链接");
    expect(flowHtml).not.toContain("获取 Google 登录链接");
  });
});
