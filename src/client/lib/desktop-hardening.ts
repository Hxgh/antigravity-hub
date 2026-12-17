import { hardenDesktop } from "../kit/panel";

export interface ShortcutEventLike {
  key: string;
  metaKey?: boolean;
  ctrlKey?: boolean;
  altKey?: boolean;
  shiftKey?: boolean;
  target?: EventTarget | null;
}

const BLOCKED_MODIFIER_KEYS = new Set([
  "r",
  "p",
  "f",
  "s",
  "u",
  "g",
  "+",
  "-",
  "=",
  "_",
  "0",
]);

function hasClosestMethod(target: unknown): target is Element {
  return Boolean(
    target &&
      typeof target === "object" &&
      "closest" in target &&
      typeof (target as Element).closest === "function"
  );
}

export function isRecordingShortcutTarget(target: EventTarget | null | undefined): boolean {
  if (hasClosestMethod(target) && target.closest('.is-recording, [data-shortcut-recording="true"]')) {
    return true;
  }
  if (
    typeof document !== "undefined" &&
    typeof document.querySelector === "function" &&
    document.querySelector('.is-recording, [data-shortcut-recording="true"]')
  ) {
    return true;
  }
  return false;
}

export function shouldBlockDesktopShortcut(
  event: ShortcutEventLike,
  isDesktop: boolean
): boolean {
  if (!isDesktop) return false;
  if (isRecordingShortcutTarget(event.target)) return false;

  const key = event.key;
  if (key === "F5" || key === "F3") {
    return true;
  }

  if (event.altKey && (key === "ArrowLeft" || key === "ArrowRight")) {
    return true;
  }

  if (event.metaKey && (key === "[" || key === "]")) {
    return true;
  }

  if (event.metaKey || event.ctrlKey) {
    const lower = key.toLowerCase();
    if (BLOCKED_MODIFIER_KEYS.has(lower)) {
      return true;
    }
  }

  return false;
}

export function shouldAllowContextMenuTarget(target: EventTarget | null | undefined): boolean {
  if (!hasClosestMethod(target)) return false;
  return Boolean(
    target.closest(
      'input, textarea, select, [contenteditable=""], [contenteditable="true"], [data-allow-contextmenu]'
    )
  );
}

export function installDesktopHardening(isDesktop: boolean): () => void {
  if (!isDesktop) return () => {};
  return hardenDesktop();
}