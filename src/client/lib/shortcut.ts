export const DEFAULT_TOGGLE_SHORTCUT = "CommandOrControl+Option+A";

const MODIFIER_CODES = new Set([
  "MetaLeft",
  "MetaRight",
  "ControlLeft",
  "ControlRight",
  "AltLeft",
  "AltRight",
  "ShiftLeft",
  "ShiftRight",
  "CapsLock",
  "NumLock",
  "ScrollLock",
  "Fn",
]);

const CODE_TO_TOKEN: Record<string, string> = {
  Space: "Space",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Backquote: "`",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Enter: "Enter",
  Tab: "Tab",
  Backspace: "Backspace",
  Delete: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "ArrowUp",
  ArrowDown: "ArrowDown",
  ArrowLeft: "ArrowLeft",
  ArrowRight: "ArrowRight",
  NumpadAdd: "NumpadAdd",
  NumpadSubtract: "NumpadSubtract",
  NumpadMultiply: "NumpadMultiply",
  NumpadDivide: "NumpadDivide",
  NumpadDecimal: "NumpadDecimal",
  NumpadEnter: "NumpadEnter",
  NumpadEqual: "NumpadEqual",
  NumLock: "NumLock",
  PrintScreen: "PrintScreen",
};

export function isMacOsClient(): boolean {
  if (typeof navigator === "undefined") return true;
  const platform =
    (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform ??
    navigator.platform ??
    navigator.userAgent;
  return /mac/i.test(platform);
}

function eventCodeToKeyToken(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) {
    return code.slice(3);
  }
  if (/^Digit[0-9]$/.test(code)) {
    return code.slice(5);
  }
  if (/^Numpad[0-9]$/.test(code)) {
    return code;
  }
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) {
    return code;
  }
  return CODE_TO_TOKEN[code] ?? null;
}

export interface RecordedShortcutResult {
  shortcut: string | null;
  cancelled?: boolean;
  errorCode?: "escape" | "unsupported";
}

export function keyboardEventToTauriShortcut(
  event: Pick<KeyboardEvent, "code" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">,
  isMac = isMacOsClient()
): RecordedShortcutResult {
  if (MODIFIER_CODES.has(event.code)) {
    return { shortcut: null };
  }

  if (event.code === "Escape" && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
    return { shortcut: null, cancelled: true };
  }

  if (event.code === "Escape") {
    return { shortcut: null, errorCode: "escape" };
  }

  const keyToken = eventCodeToKeyToken(event.code);
  if (!keyToken) {
    return { shortcut: null, errorCode: "unsupported" };
  }

  const parts: string[] = [];
  if (isMac) {
    if (event.metaKey) parts.push("CommandOrControl");
    if (event.ctrlKey) parts.push("Control");
    if (event.altKey) parts.push("Option");
    if (event.shiftKey) parts.push("Shift");
  } else {
    if (event.ctrlKey) parts.push("CommandOrControl");
    if (event.altKey) parts.push("Alt");
    if (event.shiftKey) parts.push("Shift");
    if (event.metaKey) parts.push("Super");
  }
  parts.push(keyToken);

  return { shortcut: parts.join("+") };
}

export function formatShortcutParts(
  shortcut: string | null | undefined,
  isMac = isMacOsClient()
): string[] {
  const raw = shortcut?.trim();
  if (!raw) return [];
  return raw
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean)
    .map((token) => {
      const upper = token.toUpperCase();
      if (upper === "COMMANDORCONTROL" || upper === "COMMANDORCTRL" || upper === "CMDORCTRL" || upper === "CMDORCONTROL") {
        return isMac ? "⌘" : "Ctrl";
      }
      if (upper === "COMMAND" || upper === "CMD" || upper === "SUPER") {
        return isMac ? "⌘" : "Win";
      }
      if (upper === "CONTROL" || upper === "CTRL") {
        return isMac ? "⌃" : "Ctrl";
      }
      if (upper === "OPTION" || upper === "ALT") {
        return isMac ? "⌥" : "Alt";
      }
      if (upper === "SHIFT") {
        return isMac ? "⇧" : "Shift";
      }
      if (upper === "ARROWUP" || upper === "UP") return "↑";
      if (upper === "ARROWDOWN" || upper === "DOWN") return "↓";
      if (upper === "ARROWLEFT" || upper === "LEFT") return "←";
      if (upper === "ARROWRIGHT" || upper === "RIGHT") return "→";
      if (upper === "SPACE") return "Space";
      if (/^KEY[A-Z]$/.test(upper)) return upper.slice(3);
      if (/^DIGIT[0-9]$/.test(upper)) return upper.slice(5);
      if (/^NUMPAD[0-9]$/.test(upper)) return `Num ${upper.slice(6)}`;
      if (upper === "NUMPADADD") return "Num +";
      if (upper === "NUMPADSUBTRACT") return "Num -";
      if (upper === "NUMPADMULTIPLY") return "Num *";
      if (upper === "NUMPADDIVIDE") return "Num /";
      if (upper === "NUMPADDECIMAL") return "Num .";
      if (upper === "NUMPADENTER") return "Num Enter";
      if (upper === "NUMPADEQUAL") return "Num =";
      return token.length === 1 ? token.toUpperCase() : token;
    });
}

export function formatShortcutReadable(
  shortcut: string | null | undefined,
  isMac = isMacOsClient()
): string {
  const parts = formatShortcutParts(shortcut, isMac);
  return isMac ? parts.join(" ") : parts.join(" + ");
}
