// Lightweight offline theme state for the Deck console.
// Default is dark unless a saved choice exists or the browser prefers light.

const STORAGE_KEY = "sqlaudit.theme";

function detectTheme() {
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored === "dark" || stored === "light") return stored;
  } catch {
    /* localStorage unavailable: fall back to prefers-color-scheme */
  }
  try {
    if (
      typeof window !== "undefined" &&
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-color-scheme: light)").matches
    ) {
      return "light";
    }
  } catch {
    /* matchMedia unavailable: keep the dark default */
  }
  return "dark";
}

export const theme = $state({ current: detectTheme() });

function syncDocument() {
  if (typeof document !== "undefined") {
    document.documentElement.dataset.theme = theme.current;
  }
}

export function setTheme(next) {
  const value = next === "light" ? "light" : "dark";
  theme.current = value;
  try {
    window.localStorage.setItem(STORAGE_KEY, value);
  } catch {
    /* localStorage unavailable: keep theme in memory */
  }
  syncDocument();
}

export function toggleTheme() {
  setTheme(theme.current === "dark" ? "light" : "dark");
}

syncDocument();
