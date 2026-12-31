import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { setTrayLanguage } from "../api";
import { enUS } from "./locales/en-US";
import { zhCN, type Messages } from "./locales/zh-CN";

export type { Messages };
export type Locale = "zh-CN" | "en-US";
export type LocalePreference = "system" | Locale;

export const MESSAGES: Record<Locale, Messages> = {
  "zh-CN": zhCN,
  "en-US": enUS,
};

const STORAGE_KEY = "t3-am-locale";

export function detectSystemLocale(): Locale {
  if (typeof window === "undefined") return "en-US";
  const langs = window.navigator.languages?.length
    ? window.navigator.languages
    : [window.navigator.language];
  const match = langs.find((lang) => /^(zh|en)(-|$)/i.test(lang || ""));
  return /^zh(-|$)/i.test(match || "") ? "zh-CN" : "en-US";
}

export function getInitialLocalePreference(): LocalePreference {
  if (typeof window === "undefined") return "system";
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (saved === "system" || saved === "zh-CN" || saved === "en-US") return saved;
  } catch {
    // ignore storage restriction
  }
  return "system";
}

export function resolveLocale(pref: LocalePreference): Locale {
  return pref === "system" ? detectSystemLocale() : pref;
}

export function interpolate(
  template: string,
  vars?: Record<string, string | number>
): string {
  if (!vars) return template;
  return template.replace(/\{(\w+)\}/g, (_, key: string) =>
    key in vars ? String(vars[key]) : `{${key}}`
  );
}

interface I18nContextValue {
  preference: LocalePreference;
  locale: Locale;
  t: Messages;
  setPreference: (pref: LocalePreference) => void;
  cyclePreference: () => void;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function I18nProvider({ children }: { children: ReactNode }) {
  const [preference, setPreferenceState] = useState<LocalePreference>(getInitialLocalePreference);
  const [locale, setLocale] = useState<Locale>(() => resolveLocale(preference));

  const setPreference = (next: LocalePreference) => {
    setPreferenceState(next);
    try {
      window.localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // ignore storage restriction
    }
    const resolved = resolveLocale(next);
    setLocale(resolved);
    document.documentElement.lang = resolved;
    void setTrayLanguage(resolved).catch(() => {});
  };

  const cyclePreference = () => {
    const order: LocalePreference[] = ["system", "zh-CN", "en-US"];
    const next = order[(order.indexOf(preference) + 1) % order.length] ?? "system";
    setPreference(next);
  };

  useEffect(() => {
    const resolved = resolveLocale(preference);
    setLocale(resolved);
    document.documentElement.lang = resolved;
    void setTrayLanguage(resolved).catch(() => {});
    if (preference !== "system") return;
    const onLangChange = () => {
      const next = detectSystemLocale();
      setLocale(next);
      document.documentElement.lang = next;
      void setTrayLanguage(next).catch(() => {});
    };
    window.addEventListener("languagechange", onLangChange);
    return () => window.removeEventListener("languagechange", onLangChange);
  }, [preference]);

  const t = MESSAGES[locale];

  return (
    <I18nContext.Provider value={{ preference, locale, t, setPreference, cyclePreference }}>
      {children}
    </I18nContext.Provider>
  );
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error("useI18n must be used inside I18nProvider");
  return ctx;
}
