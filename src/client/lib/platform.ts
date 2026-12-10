import { isTauriRuntime } from "../api";

export type HostPlatform = "macos" | "windows" | "desktop" | "web";

type NavigatorPlatform = Navigator & {
  userAgentData?: { platform?: string };
};

/**
 * Detect the host OS from the WebView navigator. Tauri's runtime marker only
 * tells us that we are in a desktop shell; it does not imply macOS.
 */
export function detectDesktopPlatform(
  platformSource?: string | null
): Exclude<HostPlatform, "web"> {
  const source = platformSource?.trim() || "";
  if (/mac/i.test(source)) return "macos";
  if (/win/i.test(source)) return "windows";
  return "desktop";
}

export function detectHostPlatform(): HostPlatform {
  if (!isTauriRuntime()) return "web";

  if (typeof navigator === "undefined") return "desktop";
  const nav = navigator as NavigatorPlatform;
  const source = nav.userAgentData?.platform ?? nav.platform ?? nav.userAgent;
  return detectDesktopPlatform(source);
}
