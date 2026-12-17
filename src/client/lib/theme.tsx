import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { isTauriRuntime } from "../api";
import { applyTheme, resolveTheme, type ThemeMode } from "../kit/settings";

export type { ThemeMode };
export type ResolvedTheme = "light" | "dark";

const STORAGE_KEY = "t3-am-theme";

export function getInitialThemeMode(): ThemeMode {
  if (typeof window === "undefined") return "system";
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (saved === "light" || saved === "dark" || saved === "system") {
      return saved;
    }
  } catch {
    // ignore storage restriction
  }
  return "system";
}

export function applyThemeToDocument(mode: ThemeMode): ResolvedTheme {
  if (typeof document !== "undefined") {
    applyTheme(mode);
  }
  return resolveTheme(mode);
}

function syncNativeWindowTheme(mode: ThemeMode) {
  if (!isTauriRuntime()) return;
  void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => {
    void getCurrentWindow()
      .setTheme(mode === "system" ? null : mode)
      .catch(() => {});
  });
}

export interface ThemeContextValue {
  mode: ThemeMode;
  resolved: ResolvedTheme;
  setMode: (mode: ThemeMode) => void;
  cycleMode: () => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [mode, setModeState] = useState<ThemeMode>(getInitialThemeMode);
  const [resolved, setResolved] = useState<ResolvedTheme>(() => applyThemeToDocument(mode));

  const setMode = (next: ThemeMode) => {
    setModeState(next);
    try {
      window.localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // ignore storage restriction
    }
    setResolved(applyThemeToDocument(next));
    syncNativeWindowTheme(next);
  };

  const cycleMode = () => {
    const order: ThemeMode[] = ["light", "dark", "system"];
    const next = order[(order.indexOf(mode) + 1) % order.length] ?? "system";
    setMode(next);
  };

  useEffect(() => {
    setResolved(applyThemeToDocument(mode));
    syncNativeWindowTheme(mode);
    if (mode !== "system") return;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => {
      setResolved(applyThemeToDocument("system"));
      syncNativeWindowTheme("system");
    };
    media.addEventListener("change", onChange);
    return () => media.removeEventListener("change", onChange);
  }, [mode]);

  return (
    <ThemeContext.Provider value={{ mode, resolved, setMode, cycleMode }}>
      {children}
    </ThemeContext.Provider>
  );
}

export function useOptionalTheme(): ThemeContextValue | null {
  return useContext(ThemeContext);
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) throw new Error("useTheme must be used inside ThemeProvider");
  return ctx;
}