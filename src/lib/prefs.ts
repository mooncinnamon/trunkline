import { useSyncExternalStore } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

/** Display preferences kept in localStorage (svn path lives in the backend). */
export type Prefs = {
  theme: "system" | "light" | "dark";
  diffMode: "unified" | "split";
  /** Merge tool id from `listMergeTools`, or "" for the first one found. */
  mergeTool: string;
  /** Check for a new Trunkline version after launch and once a day. */
  checkUpdates: boolean;
};

const DEFAULTS: Prefs = { theme: "system", diffMode: "unified", mergeTool: "", checkUpdates: true };
const KEY = "prefs";
const listeners = new Set<() => void>();
let current: Prefs = load();

function load(): Prefs {
  try {
    return { ...DEFAULTS, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
  } catch {
    return DEFAULTS;
  }
}

export function getPrefs(): Prefs {
  return current;
}

export function setPref<K extends keyof Prefs>(key: K, value: Prefs[K]) {
  current = { ...current, [key]: value };
  localStorage.setItem(KEY, JSON.stringify(current));
  if (key === "theme") applyTheme();
  listeners.forEach((l) => l());
}

export function usePrefs(): Prefs {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => current,
  );
}

const dark = window.matchMedia("(prefers-color-scheme: dark)");

/** Sets `data-theme` on <html> (public/theme-init.js does the same before first paint). */
export function applyTheme() {
  const t = current.theme === "system" ? (dark.matches ? "dark" : "light") : current.theme;
  document.documentElement.dataset.theme = t;
  // The native title bar and menus follow too (null: follow the system).
  void getCurrentWindow()
    .setTheme(current.theme === "system" ? null : current.theme)
    .catch(() => {});
}

dark.addEventListener("change", applyTheme);
