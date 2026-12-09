import { isTauriRuntime } from "../api";

export type HostPlatform = "macos" | "web";

export function detectHostPlatform(): HostPlatform {
  return isTauriRuntime() ? "macos" : "web";
}
