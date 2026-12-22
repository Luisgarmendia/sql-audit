import test from "node:test";
import assert from "node:assert/strict";
import { advancedNonDefault, baseDnFromDomain, buildUrl, codeKey, decomposeUrl, queryTooLong, DEFAULT_FILTER } from "./ldap.js";

test("buildUrl per security mode and custom port", () => {
  assert.deepEqual(buildUrl("example.local", "ldaps"), { url: "ldaps://example.local:636", start_tls: false });
  assert.deepEqual(buildUrl("dc01", "starttls"), { url: "ldap://dc01:389", start_tls: true });
  assert.deepEqual(buildUrl(" ldaps://dc01:3269/ ", "ldaps"), { url: "ldaps://dc01:3269", start_tls: false });
  assert.deepEqual(buildUrl("  ", "ldaps"), { url: "", start_tls: false });
});

test("decomposeUrl round trips and flags undecomposable", () => {
  assert.deepEqual(decomposeUrl("ldaps://dc.x.local:636", false), { host: "dc.x.local", security: "ldaps" });
  assert.deepEqual(decomposeUrl("ldaps://dc.x.local:3269", false), { host: "dc.x.local:3269", security: "ldaps" });
  assert.deepEqual(decomposeUrl("ldap://dc:389", true), { host: "dc", security: "starttls" });
  assert.equal(decomposeUrl("ldap://dc:389", false), null); // legacy plain ldap://
  assert.deepEqual(decomposeUrl("ldaps://dc", false), { host: "dc", security: "ldaps" });
  assert.deepEqual(decomposeUrl("", false), { host: "", security: "ldaps" });
  assert.equal(decomposeUrl("ldaps://dc/path", false), null);
  assert.equal(decomposeUrl("http://dc", false), null);
  assert.equal(decomposeUrl("ldaps://dc:636", true), null);
});

test("baseDnFromDomain", () => {
  assert.equal(baseDnFromDomain("example.local"), "DC=example,DC=local");
  assert.equal(baseDnFromDomain("dc01.Example.local:3269"), "DC=example,DC=local");
  assert.equal(baseDnFromDomain("dc01.example.local"), "DC=example,DC=local");
  assert.equal(baseDnFromDomain("DCmain.corp.example.com"), "DC=corp,DC=example,DC=com");
  assert.equal(baseDnFromDomain("srv2.example.local"), "DC=example,DC=local");
  assert.equal(baseDnFromDomain("corp.example.local"), "DC=corp,DC=example,DC=local");
  assert.equal(baseDnFromDomain("dc01.local"), "DC=dc01,DC=local");
  assert.equal(baseDnFromDomain("10.0.0.5"), "");
  assert.equal(baseDnFromDomain("dc01"), "");
  assert.equal(baseDnFromDomain(""), "");
});

test("codeKey maps every API code, unknown to empty", () => {
  for (const c of [
    "not_configured", "credentials_required", "ambiguous_user", "invalid_credentials", "not_in_group",
    "unreachable", "tls", "bind_failed", "directory_error", "query_too_short", "query_too_long", "unavailable",
  ]) {
    assert.equal(codeKey(c), `ldap.code.${c}`);
  }
  assert.equal(codeKey("nope"), "");
  assert.equal(codeKey(undefined), "");
});

test("queryTooLong counts characters against the 128 cap", () => {
  assert.equal(queryTooLong("a".repeat(128)), false);
  assert.equal(queryTooLong("a".repeat(129)), true);
  assert.equal(queryTooLong("ñ".repeat(128)), false);
  assert.equal(queryTooLong("😀".repeat(128)), false); // 256 UTF-16 units, 128 characters
  assert.equal(queryTooLong("😀".repeat(129)), true);
});

test("advancedNonDefault", () => {
  const base = { userFilter: DEFAULT_FILTER, caPem: "", skipVerify: false, sessionHours: 8, rawUrl: "" };
  assert.equal(advancedNonDefault(base), false);
  assert.equal(advancedNonDefault({ ...base, userFilter: "(cn={username})" }), true);
  assert.equal(advancedNonDefault({ ...base, caPem: "-----BEGIN" }), true);
  assert.equal(advancedNonDefault({ ...base, skipVerify: true }), true);
  assert.equal(advancedNonDefault({ ...base, sessionHours: 12 }), true);
  assert.equal(advancedNonDefault({ ...base, rawUrl: "ldap://x/y" }), true);
});

import { downgradeEnabled, passwordRequired, certHostHint } from "./ldap.js";

test("downgradeEnabled: enabled without any group saves disabled", () => {
  assert.deepEqual(downgradeEnabled(true, "", " "), { enabled: false, downgraded: true });
  assert.deepEqual(downgradeEnabled(true, "CN=a", ""), { enabled: true, downgraded: false });
  assert.deepEqual(downgradeEnabled(true, "", "CN=v"), { enabled: true, downgraded: false });
  assert.deepEqual(downgradeEnabled(false, "", ""), { enabled: false, downgraded: false });
});

test("passwordRequired: url or account changed and password empty", () => {
  const base = { url: "ldaps://dc:636", bindDn: "svc", savedUrl: "ldaps://dc:636", savedBindDn: "svc", password: "" };
  assert.equal(passwordRequired(base), false);
  assert.equal(passwordRequired({ ...base, url: "ldaps://other:636" }), true);
  assert.equal(passwordRequired({ ...base, bindDn: " svc2 " }), true);
  assert.equal(passwordRequired({ ...base, bindDn: " svc " }), false);
  assert.equal(passwordRequired({ ...base, url: "ldaps://other:636", password: "x" }), false);
});

test("certHostHint: first certificate host that differs from the server", () => {
  const err = { code: "tls", cert_hosts: ["dc01.example.edu", "b.example"] };
  assert.equal(certHostHint(err, "example.edu"), "dc01.example.edu");
  assert.equal(certHostHint(err, "dc01.example.edu:636"), "b.example");
  assert.equal(certHostHint({ code: "tls", cert_hosts: ["a"] }, "A"), "");
  assert.equal(certHostHint({ code: "tls" }, "x"), "");
  assert.equal(certHostHint({ code: "unreachable", cert_hosts: ["a"] }, "x"), "");
  assert.equal(certHostHint(null, "x"), "");
});
