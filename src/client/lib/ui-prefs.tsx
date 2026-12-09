import { createContext, useContext, useState, type ReactNode } from "react";
import {
  DEFAULT_SORT_BY,
  DEFAULT_SORT_DIRECTION,
  isAccountSortKey,
  isSortDirection,
  type AccountSortKey,
  type SortDirection,
} from "./account-sort";

export type AccountViewMode = "table" | "grid";

const VIEW_STORAGE_KEY = "ah-view-mode";
const SORT_BY_STORAGE_KEY = "ah-sort-by";
const SORT_DIR_STORAGE_KEY = "ah-sort-dir";

export function getInitialViewMode(): AccountViewMode {
  if (typeof window === "undefined") return "grid";
  try {
    const saved = window.localStorage.getItem(VIEW_STORAGE_KEY);
    if (saved === "table" || saved === "grid") return saved;
  } catch {
    // ignore storage restriction
  }
  return "grid";
}

export function getInitialSortPrefs(): { sortBy: AccountSortKey; sortDir: SortDirection } {
  if (typeof window === "undefined") {
    return { sortBy: DEFAULT_SORT_BY, sortDir: DEFAULT_SORT_DIRECTION[DEFAULT_SORT_BY] };
  }
  try {
    const savedKey = window.localStorage.getItem(SORT_BY_STORAGE_KEY);
    const sortBy = isAccountSortKey(savedKey) ? savedKey : DEFAULT_SORT_BY;
    const savedDir = window.localStorage.getItem(SORT_DIR_STORAGE_KEY);
    const sortDir =
      sortBy === "smart"
        ? DEFAULT_SORT_DIRECTION.smart
        : isSortDirection(savedDir)
          ? savedDir
          : DEFAULT_SORT_DIRECTION[sortBy];
    return { sortBy, sortDir };
  } catch {
    return { sortBy: DEFAULT_SORT_BY, sortDir: DEFAULT_SORT_DIRECTION[DEFAULT_SORT_BY] };
  }
}

interface UiPrefsContextValue {
  viewMode: AccountViewMode;
  setViewMode: (mode: AccountViewMode) => void;
  sortBy: AccountSortKey;
  sortDir: SortDirection;
  setSort: (key: AccountSortKey, dir?: SortDirection) => void;
}

const UiPrefsContext = createContext<UiPrefsContextValue | null>(null);

export function UiPrefsProvider({ children }: { children: ReactNode }) {
  const [viewMode, setViewModeState] = useState<AccountViewMode>(getInitialViewMode);
  const [sortPrefs, setSortPrefsState] = useState<{
    sortBy: AccountSortKey;
    sortDir: SortDirection;
  }>(getInitialSortPrefs);

  const setViewMode = (next: AccountViewMode) => {
    setViewModeState(next);
    try {
      window.localStorage.setItem(VIEW_STORAGE_KEY, next);
    } catch {
      // ignore storage restriction
    }
  };

  const setSort = (key: AccountSortKey, dir?: SortDirection) => {
    const nextDir = key === "smart" ? DEFAULT_SORT_DIRECTION.smart : (dir ?? DEFAULT_SORT_DIRECTION[key]);
    setSortPrefsState({ sortBy: key, sortDir: nextDir });
    try {
      window.localStorage.setItem(SORT_BY_STORAGE_KEY, key);
      window.localStorage.setItem(SORT_DIR_STORAGE_KEY, nextDir);
    } catch {
      // ignore storage restriction
    }
  };

  return (
    <UiPrefsContext.Provider
      value={{
        viewMode,
        setViewMode,
        sortBy: sortPrefs.sortBy,
        sortDir: sortPrefs.sortDir,
        setSort,
      }}
    >
      {children}
    </UiPrefsContext.Provider>
  );
}

export function useUiPrefs(): UiPrefsContextValue {
  const ctx = useContext(UiPrefsContext);
  if (!ctx) throw new Error("useUiPrefs must be used inside UiPrefsProvider");
  return ctx;
}
