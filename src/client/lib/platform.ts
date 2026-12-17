import { isTauriRuntime } from "../api";
import { isMacPlatform, isWindowsPlatform } from "../kit/panel";

export type HostPlatform = "macos" | "windows" | "desktop" | "web";

/**
 * Detect the host OS from the WebView navigator. Tauri's runtime marker only
 * tells us that we are in a desktop shell; it does not imply macOS.
 */
export function detectDesktopPlatform(
  platformSource?: string | null
): Exclude<HostPlatform, "web"> {
  if (platformSource === undefined) {
    if (typeof navigator === "undefined") return "desktop";
    if (isMacPlatform()) return "macos";
    if (isWindowsPlatform()) return "windows";
    return "desktop";
  }
  const source = platformSource?.trim() || "";
  if (/mac/i.test(source)) return "macos";
  if (/win/i.test(source)) return "windows";
  return "desktop";
}

export function detectHostPlatform(): HostPlatform {
  if (!isTauriRuntime()) return "web";
  return detectDesktopPlatform();
}