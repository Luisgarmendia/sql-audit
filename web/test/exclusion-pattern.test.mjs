import test from "node:test";
import assert from "node:assert/strict";

const { exactPattern } = await import(new URL("../src/lib/exclusionPattern.js", import.meta.url));

test("exactPattern leaves plain values unchanged", () => {
  assert.equal(exactPattern("sa"), "sa");
  assert.equal(exactPattern("CONTOSO\\jdoe"), "CONTOSO\\jdoe");
  assert.equal(exactPattern("100%_x]"), "100%_x]");
  assert.equal(exactPattern(""), "");
});

test("exactPattern escapes *, ? and [ as the agent's literal tokens", () => {
  assert.equal(exactPattern("svc_*"), "svc_[*]");
  assert.equal(exactPattern("who?"), "who[?]");
  assert.equal(exactPattern("[x"), "[[]x");
  assert.equal(exactPattern("a[*]b"), "a[[][*]]b");
  assert.equal(exactPattern("*?["), "[*][?][[]");
});
