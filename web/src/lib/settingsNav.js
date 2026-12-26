// Settings navigation model and URL hash helpers (web).
// Groups and tabs are the source of truth for the left rail and the mobile
// selector; the hash stores the active tab as #settings/<tab-id>.

export const DEFAULT_SETTINGS_TAB = "server";

export const SETTINGS_GROUPS = [
  { id: "general", labelKey: "settings.group.general", tabIds: ["server"] },
  { id: "data", labelKey: "settings.group.data", tabIds: ["storage", "zone", "archive"] },
  { id: "backups", labelKey: "settings.group.backups", tabIds: ["manual-backup", "backup"] },
  { id: "security", labelKey: "settings.group.security", tabIds: ["ldap", "mfa", "tokens", "sessions", "audit"] },
  {
    id: "alerts",
    labelKey: "settings.group.alerts",
    tabIds: ["smtp", "channels", "deliveries", "health"],
  },
  { id: "system", labelKey: "settings.group.system", tabIds: [] },
];

export const SETTINGS_TABS = [
  { id: "server", group: "general", labelKey: "settings.nav.server" },
  { id: "storage", group: "data", labelKey: "settings.storageTitle" },
  { id: "zone", group: "data", labelKey: "zone.title" },
  { id: "archive", group: "data", labelKey: "archive.title" },
  { id: "manual-backup", group: "backups", labelKey: "settings.nav.manualBackup" },
  { id: "backup", group: "backups", labelKey: "settings.nav.scheduledBackups" },
  { id: "ldap", group: "security", labelKey: "ldap.title" },
  { id: "mfa", group: "security", labelKey: "settings.nav.mfa" },
  { id: "tokens", group: "security", labelKey: "security.tokens.title" },
  { id: "sessions", group: "security", labelKey: "security.sessions.title" },
  { id: "audit", group: "security", labelKey: "settings.nav.audit" },
  { id: "smtp", group: "alerts", labelKey: "smtp.title" },
  { id: "channels", group: "alerts", labelKey: "channels.title" },
  { id: "deliveries", group: "alerts", labelKey: "deliveries.title" },
  { id: "health", group: "alerts", labelKey: "healthSettings.title" },
];

const TAB_IDS = new Set(SETTINGS_TABS.map((tab) => tab.id));

export function settingsTabIds() {
  return SETTINGS_TABS.map((tab) => tab.id);
}

export function isValidSettingsTab(id) {
  return TAB_IDS.has(id);
}

export function resolveSettingsTab(id) {
  return isValidSettingsTab(id) ? id : DEFAULT_SETTINGS_TAB;
}

export function settingsGroups() {
  return SETTINGS_GROUPS.map((group) => ({
    id: group.id,
    labelKey: group.labelKey,
    tabs: group.tabIds
      .map((id) => SETTINGS_TABS.find((tab) => tab.id === id))
      .filter(Boolean),
  })).filter((group) => group.tabs.length > 0);
}

export function parseSettingsHash(hash) {
  if (typeof hash !== "string" || !hash.startsWith("#settings/")) return null;
  const raw = hash.slice("#settings/".length);
  if (!raw) return null;
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

export function settingsHash(id) {
  return "#settings/" + id;
}

function defaultWindow() {
  return typeof window !== "undefined" ? window : null;
}

export function readSettingsHash(target = defaultWindow()) {
  if (!target || !target.location) return null;
  return parseSettingsHash(target.location.hash);
}

export function initialSettingsTab(target = defaultWindow()) {
  return resolveSettingsTab(readSettingsHash(target));
}

export function writeSettingsHash(id, target = defaultWindow()) {
  if (!target || !target.location || !target.history || typeof target.history.replaceState !== "function") {
    return false;
  }
  const location = target.location;
  const next = (location.pathname || "") + (location.search || "") + settingsHash(id);
  const current = (location.pathname || "") + (location.search || "") + (location.hash || "");
  if (next === current) return false;
  target.history.replaceState(null, "", next);
  return true;
}

export function subscribeSettingsHash(onHash, target = defaultWindow()) {
  if (!target || typeof target.addEventListener !== "function") return () => {};
  const handler = () => onHash(readSettingsHash(target));
  target.addEventListener("hashchange", handler);
  return () => target.removeEventListener?.("hashchange", handler);
}
