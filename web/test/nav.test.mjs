import test from "node:test";
import assert from "node:assert/strict";

const {
  DRAWER_MAX_WIDTH,
  isDrawerWidth,
  isSidebarToggleKey,
  readSidebarCollapsed,
  SIDEBAR_STORAGE_KEY,
  viewScope,
  writeSidebarCollapsed,
} = await import(new URL("../src/lib/nav.js", import.meta.url));
const { groupPlaceholder } = await import(new URL("../src/lib/ldap.js", import.meta.url));

function memoryStorage(initial = {}) {
  const data = { ...initial };
  return {
    data,
    getItem: (k) => (k in data ? data[k] : null),
    setItem: (k, v) => {
      data[k] = String(v);
    },
  };
}

test("sidebar collapsed state persists in storage", () => {
  const s = memoryStorage();
  assert.equal(readSidebarCollapsed(s), false);
  writeSidebarCollapsed(s, true);
  assert.equal(s.data[SIDEBAR_STORAGE_KEY], "1");
  assert.equal(readSidebarCollapsed(s), true);
  writeSidebarCollapsed(s, false);
  assert.equal(readSidebarCollapsed(s), false);
});

test("sidebar storage failures never throw", () => {
  const broken = {
    getItem() {
      throw new Error("denied");
    },
    setItem() {
      throw new Error("denied");
    },
  };
  assert.equal(readSidebarCollapsed(broken), false);
  assert.doesNotThrow(() => writeSidebarCollapsed(broken, true));
  assert.equal(readSidebarCollapsed(undefined), false);
});

test("Ctrl+B / Cmd+B toggle the sidebar, other combos do not", () => {
  assert.equal(isSidebarToggleKey({ key: "b", ctrlKey: true }), true);
  assert.equal(isSidebarToggleKey({ key: "B", metaKey: true }), true);
  assert.equal(isSidebarToggleKey({ key: "b" }), false);
  assert.equal(isSidebarToggleKey({ key: "b", ctrlKey: true, shiftKey: true }), false);
  assert.equal(isSidebarToggleKey({ key: "b", ctrlKey: true, altKey: true }), false);
  assert.equal(isSidebarToggleKey({ key: "k", ctrlKey: true }), false);
});

test("drawer applies at 860px and below", () => {
  assert.equal(DRAWER_MAX_WIDTH, 860);
  assert.equal(isDrawerWidth(360), true);
  assert.equal(isDrawerWidth(860), true);
  assert.equal(isDrawerWidth(861), false);
  assert.equal(isDrawerWidth(1886), false);
});

test("view scope is the instance/database for audit and global otherwise", () => {
  assert.equal(viewScope("audit", { instance: "", database: "" }), "global");
  assert.equal(viewScope("audit", { instance: "sql1", database: "" }), "sql1");
  assert.equal(viewScope("audit", { instance: "sql1", database: "db" }), "sql1/db");
  assert.equal(viewScope("alarms", { instance: "sql1", database: "db" }), "global");
});

test("LDAP group placeholders name the right group", () => {
  assert.match(groupPlaceholder("admin"), /^CN=SQLAudit-Admins,/);
  assert.match(groupPlaceholder("viewer"), /^CN=SQLAudit-Viewers,/);
});
