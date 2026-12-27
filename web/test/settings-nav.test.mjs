import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// i18n holds reactive state; outside the compiler the rune is identity.
globalThis.$state = (value) => value;

const S = await import(new URL("../src/lib/settingsNav.js", import.meta.url));
const { dictionaries } = await import(new URL("../src/lib/i18n.svelte.js", import.meta.url));

test("settings navigation covers every web section in its group", () => {
  const groups = S.settingsGroups();
  assert.deepEqual(
    groups.map((group) => [group.id, group.tabs.map((tab) => tab.id)]),
    [
      ["general", ["server", "portal-tls"]],
      ["data", ["storage", "zone", "archive"]],
      ["backups", ["manual-backup", "backup"]],
      ["security", ["ldap", "mfa", "tokens", "sessions", "audit"]],
      ["alerts", ["smtp", "channels", "deliveries", "health"]],
    ],
  );
  assert.equal(S.DEFAULT_SETTINGS_TAB, "server");
  assert.equal(S.settingsTabIds()[0], "server");
  assert.equal(new Set(S.settingsTabIds()).size, S.settingsTabIds().length);
});

test("settings navigation group and tab labels exist in ES and EN with the required headings", () => {
  assert.deepEqual(Object.keys(dictionaries.en).sort(), Object.keys(dictionaries.es).sort());
  for (const group of S.settingsGroups()) {
    for (const locale of ["es", "en"]) {
      assert.equal(typeof dictionaries[locale][group.labelKey], "string", locale + " " + group.labelKey);
      assert.ok(dictionaries[locale][group.labelKey].length > 0);
      for (const tab of group.tabs) {
        assert.equal(typeof dictionaries[locale][tab.labelKey], "string", locale + " " + tab.labelKey);
        assert.ok(dictionaries[locale][tab.labelKey].length > 0);
      }
    }
  }
  assert.equal(dictionaries.es["settings.group.general"], "General");
  assert.equal(dictionaries.en["settings.group.general"], "General");
  assert.equal(dictionaries.es["settings.group.data"], "Datos");
  assert.equal(dictionaries.en["settings.group.data"], "Data");
  assert.equal(dictionaries.es["settings.group.backups"], "Copias de seguridad");
  assert.equal(dictionaries.en["settings.group.backups"], "Backups");
  assert.equal(dictionaries.es["settings.group.security"], "Acceso y seguridad");
  assert.equal(dictionaries.en["settings.group.security"], "Access & security");
  assert.equal(dictionaries.es["settings.group.alerts"], "Avisos y canales");
  assert.equal(dictionaries.en["settings.group.alerts"], "Alerts & channels");
  assert.equal(dictionaries.es["settings.group.system"], "Sistema");
  assert.equal(dictionaries.en["settings.group.system"], "System");
  assert.equal(dictionaries.es["settings.nav.server"], "Servidor");
  assert.equal(dictionaries.en["settings.nav.server"], "Server");
  assert.equal(dictionaries.es["hint.settings"], "Configuración del plano de control");
  assert.equal(dictionaries.en["hint.settings"], "Control plane settings");
  assert.equal(dictionaries.es["settings.shortcuts"], "Atajos");
  assert.equal(dictionaries.en["settings.shortcuts"], "Shortcuts");
});

const EXPECTED_ICONS = {
  server: "server",
  storage: "database",
  zone: "clock",
  archive: "archive",
  "manual-backup": "download",
  backup: "calendar-clock",
  ldap: "users",
  mfa: "shield-check",
  tokens: "key-round",
  sessions: "monitor",
  audit: "scroll-text",
  smtp: "mail",
  channels: "webhook",
  deliveries: "send",
  health: "activity",
  "portal-tls": "lock",
};

test("every settings tab declares a distinct Lucide icon and groups carry it", () => {
  for (const tab of S.SETTINGS_TABS) {
    assert.equal(typeof tab.icon, "string", tab.id + " missing icon");
    assert.match(tab.icon, /^[a-z0-9-]+$/, tab.id + " invalid icon name");
  }
  assert.deepEqual(
    Object.fromEntries(S.SETTINGS_TABS.map((tab) => [tab.id, tab.icon])),
    EXPECTED_ICONS,
  );
  assert.equal(new Set(S.SETTINGS_TABS.map((tab) => tab.icon)).size, S.SETTINGS_TABS.length);
  for (const group of S.settingsGroups()) {
    for (const tab of group.tabs) {
      assert.equal(tab.icon, EXPECTED_ICONS[tab.id], group.id + "/" + tab.id);
    }
  }
});

function iconPaths() {
  const source = readFileSync(new URL("../src/lib/icons/Icon.svelte", import.meta.url), "utf8");
  const start = source.indexOf("const PATHS = {");
  const end = source.indexOf("  };", start);
  assert.ok(start >= 0 && end > start, "Icon.svelte PATHS block missing");
  const paths = new Map();
  let current = null;
  for (const line of source.slice(start, end).split("\n").slice(1)) {
    const key = line.match(/^    (?:"([^"]+)"|([a-zA-Z0-9-]+)):(.*)$/);
    if (key) {
      current = key[1] || key[2];
      paths.set(current, key[3]);
    } else if (current && line.trim()) {
      paths.set(current, paths.get(current) + "\n" + line);
    }
  }
  return paths;
}

test("every settings icon name has path markup in Icon.svelte", () => {
  const paths = iconPaths();
  for (const tab of S.SETTINGS_TABS) {
    const markup = paths.get(tab.icon);
    assert.ok(markup !== undefined, "Icon.svelte missing path for " + tab.icon);
    assert.match(markup, /<(path|rect|circle|polyline|line)\b/, tab.icon + " has no SVG markup");
  }
});

test("settings hash deep links parse and unknown ids fall back to the default tab", () => {
  assert.equal(S.parseSettingsHash("#settings/tokens"), "tokens");
  assert.equal(S.parseSettingsHash("#settings/manual-backup"), "manual-backup");
  assert.equal(S.parseSettingsHash("#other/tokens"), null);
  assert.equal(S.parseSettingsHash(""), null);
  assert.equal(S.parseSettingsHash("#settings/"), null);
  assert.equal(S.resolveSettingsTab("tokens"), "tokens");
  assert.equal(S.resolveSettingsTab("not-a-tab"), "server");
  assert.equal(S.resolveSettingsTab(null), "server");
  assert.equal(S.initialSettingsTab({ location: { hash: "#settings/audit" } }), "audit");
  assert.equal(S.initialSettingsTab({ location: { hash: "#settings/unknown" } }), "server");
  assert.equal(S.initialSettingsTab({ location: {} }), "server");
  assert.equal(S.initialSettingsTab(null), "server");
});

test("writing the settings hash uses replaceState and preserves the view=settings query", () => {
  const calls = [];
  const win = {
    location: { pathname: "/console", search: "?view=settings&range=24h", hash: "" },
    history: {
      replaceState: (...args) => calls.push(args),
      pushState: () => {
        throw new Error("pushState must not be used for settings tabs");
      },
    },
  };
  assert.equal(S.writeSettingsHash("backup", win), true);
  assert.deepEqual(calls, [[null, "", "/console?view=settings&range=24h#settings/backup"]]);
  win.location.hash = "#settings/backup";
  assert.equal(S.writeSettingsHash("backup", win), false);
  assert.equal(calls.length, 1);
  assert.equal(S.writeSettingsHash("tokens", null), false);
  assert.equal(S.writeSettingsHash("tokens", { location: {}, history: null }), false);
});

test("hashchange subscription restores the requested tab and can be removed", () => {
  const listeners = new Map();
  const win = {
    location: { hash: "#settings/server" },
    addEventListener: (type, fn) => listeners.set(type, fn),
    removeEventListener: (type, fn) => {
      if (listeners.get(type) === fn) listeners.delete(type);
    },
  };
  const seen = [];
  const stop = S.subscribeSettingsHash((raw) => seen.push(raw), win);
  assert.equal(typeof listeners.get("hashchange"), "function");
  win.location.hash = "#settings/tokens";
  listeners.get("hashchange")();
  win.location.hash = "#settings/unknown";
  listeners.get("hashchange")();
  assert.deepEqual(seen, ["tokens", "unknown"]);
  stop();
  assert.equal(listeners.has("hashchange"), false);
  assert.doesNotThrow(() => S.subscribeSettingsHash(() => {}, null)());
});
