import { describe, expect, it } from "vitest";
import {
  DEFAULT_TOGGLE_SHORTCUT,
  formatShortcutParts,
  formatShortcutReadable,
  keyboardEventToTauriShortcut,
} from "../src/client/lib/shortcut";

describe("shortcut formatter and recorder parser", () => {
  it("records macOS modifier combos canonically and ignores standalone modifiers", () => {
    expect(
      keyboardEventToTauriShortcut(
        { code: "MetaLeft", metaKey: true, ctrlKey: false, altKey: false, shiftKey: false },
        true
      )
    ).toEqual({ shortcut: null });

    expect(
      keyboardEventToTauriShortcut(
        { code: "KeyA", metaKey: true, ctrlKey: false, altKey: true, shiftKey: false },
        true
      )
    ).toEqual({ shortcut: DEFAULT_TOGGLE_SHORTCUT });

    expect(
      keyboardEventToTauriShortcut(
        { code: "Space", metaKey: false, ctrlKey: true, altKey: true, shiftKey: false },
        true
      )
    ).toEqual({ shortcut: "Control+Option+Space" });

    expect(
      keyboardEventToTauriShortcut(
        { code: "KeyH", metaKey: false, ctrlKey: true, altKey: true, shiftKey: false },
        false
      )
    ).toEqual({ shortcut: "CommandOrControl+Alt+H" });
  });

  it("cancels on plain Escape and allows bare keys, Shift combos, function keys, and numpad", () => {
    expect(
      keyboardEventToTauriShortcut(
        { code: "Escape", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false },
        true
      )
    ).toEqual({ shortcut: null, cancelled: true });

    expect(
      keyboardEventToTauriShortcut(
        { code: "Escape", metaKey: true, ctrlKey: false, altKey: false, shiftKey: false },
        true
      )
    ).toEqual({ shortcut: null, errorCode: "escape" });

    expect(
      keyboardEventToTauriShortcut(
        { code: "KeyJ", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false },
        true
      )
    ).toEqual({ shortcut: "J" });

    expect(
      keyboardEventToTauriShortcut(
        { code: "KeyA", metaKey: false, ctrlKey: false, altKey: false, shiftKey: true },
        true
      )
    ).toEqual({ shortcut: "Shift+A" });

    expect(
      keyboardEventToTauriShortcut(
        { code: "F10", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false },
        true
      )
    ).toEqual({ shortcut: "F10" });

    expect(
      keyboardEventToTauriShortcut(
        { code: "Numpad0", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false },
        false
      )
    ).toEqual({ shortcut: "Numpad0" });

    expect(formatShortcutParts("NumpadAdd", false)).toEqual(["Num +"]);
  });

  it("formats OS-appropriate keycaps and readable labels", () => {
    expect(formatShortcutParts(DEFAULT_TOGGLE_SHORTCUT, true)).toEqual(["⌘", "⌥", "A"]);
    expect(formatShortcutReadable(DEFAULT_TOGGLE_SHORTCUT, true)).toBe("⌘ ⌥ A");
    expect(formatShortcutParts("CommandOrControl+Alt+Space", false)).toEqual(["Ctrl", "Alt", "Space"]);
    expect(formatShortcutReadable("CommandOrControl+Alt+Space", false)).toBe("Ctrl + Alt + Space");
  });
});
