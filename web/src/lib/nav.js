// Pure helpers for the sidebar navigation.

export const SIDEBAR_STORAGE_KEY = "sqlaudit.sidebar.collapsed";
export const DRAWER_MAX_WIDTH = 860;

export function readSidebarCollapsed(storage) {
  try {
    return storage?.getItem(SIDEBAR_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

export function writeSidebarCollapsed(storage, collapsed) {
  try {
    storage?.setItem(SIDEBAR_STORAGE_KEY, collapsed ? "1" : "0");
  } catch {
    // Storage may be unavailable (private mode); the state just is not persisted.
  }
}

export function isSidebarToggleKey(event) {
  const mod = Boolean(event.ctrlKey || event.metaKey);
  return mod && !event.shiftKey && !event.altKey && (event.key === "b" || event.key === "B");
}

export function isDrawerWidth(width) {
  return width <= DRAWER_MAX_WIDTH;
}

// Scope shown next to the view title: instance[/database] for the audit log, global elsewhere.
export function viewScope(view, filters) {
  if (view !== "audit" || !filters?.instance) return "global";
  return filters.instance + (filters.database ? "/" + filters.database : "");
}
