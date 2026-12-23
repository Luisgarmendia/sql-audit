import test from "node:test";
import assert from "node:assert/strict";

const {
  parseRecipients,
  validateChannelForm,
  channelBody,
  channelSummary,
  usedByText,
  deliveriesQuery,
  lastDeliveryByChannel,
} = await import(new URL("../src/lib/notificationChannels.js", import.meta.url));

test("recipients split on commas, semicolons and whitespace and drop blanks", () => {
  assert.deepEqual(parseRecipients(" a@x.io, b@x.io;\n c@x.io ,, "), ["a@x.io", "b@x.io", "c@x.io"]);
  assert.deepEqual(parseRecipients(""), []);
});

test("email channel validation needs a name and valid recipients", () => {
  assert.deepEqual(validateChannelForm({ name: "Ops", type: "email", recipients: "a@x.io", url: "" }), {});
  assert.equal(validateChannelForm({ name: " ", type: "email", recipients: "a@x.io" }).name, "channels.err.nameRequired");
  assert.equal(validateChannelForm({ name: "x".repeat(101), type: "email", recipients: "a@x.io" }).name, "channels.err.nameLong");
  assert.equal(validateChannelForm({ name: "Ops", type: "email", recipients: "" }).recipients, "channels.err.recipientsRequired");
  assert.equal(validateChannelForm({ name: "Ops", type: "email", recipients: "a@x.io, nope" }).recipients, "channels.err.recipientsInvalid");
  const many = Array.from({ length: 51 }, (_, i) => `u${i}@x.io`).join(",");
  assert.equal(validateChannelForm({ name: "Ops", type: "email", recipients: many }).recipients, "channels.err.recipientsTooMany");
});

test("url channels need an http(s) URL with a host; edits may keep the stored URL", () => {
  for (const type of ["webhook", "slack", "teams"]) {
    assert.deepEqual(validateChannelForm({ name: "N", type, url: "https://h.example/x" }), {});
    assert.equal(validateChannelForm({ name: "N", type, url: "" }).url, "channels.err.urlRequired");
    assert.equal(validateChannelForm({ name: "N", type, url: "ftp://h/x" }).url, "channels.err.urlInvalid");
    assert.equal(validateChannelForm({ name: "N", type, url: "https://" }).url, "channels.err.urlInvalid");
    assert.equal(validateChannelForm({ name: "N", type, url: "https://h/" + "a".repeat(2050) }).url, "channels.err.urlLong");
  }
  const keep = { urlSet: true, originalType: "slack" };
  assert.deepEqual(validateChannelForm({ name: "N", type: "slack", url: "" }, keep), {});
  assert.equal(validateChannelForm({ name: "N", type: "teams", url: "" }, keep).url, "channels.err.urlRequired");
});

test("channel body matches the type and never sends an empty url on edit", () => {
  assert.deepEqual(channelBody({ name: " Ops ", type: "email", recipients: "a@x.io; b@x.io", url: "ignored" }), {
    name: "Ops",
    type: "email",
    recipients: ["a@x.io", "b@x.io"],
  });
  assert.deepEqual(channelBody({ name: "S", type: "slack", url: " https://h/x ", recipients: "a@x.io" }), {
    name: "S",
    type: "slack",
    url: "https://h/x",
  });
  assert.deepEqual(channelBody({ name: "S", type: "slack", url: "  " }), { name: "S", type: "slack" });
});

test("channel summary shows recipients or the URL host, never a URL", () => {
  assert.deepEqual(channelSummary({ type: "email", recipients: ["a@x.io", "b@x.io"] }), { kind: "recipients", text: "a@x.io, b@x.io" });
  assert.deepEqual(channelSummary({ type: "slack", url_set: true, url_host: "hooks.slack.com" }), { kind: "url", host: "hooks.slack.com" });
  assert.deepEqual(channelSummary({ type: "teams", url_set: false }), { kind: "none" });
  assert.deepEqual(channelSummary(null), { kind: "none" });
});

test("409 used_by message lists rules by name and health", () => {
  const tr = (key, vars) => key + (vars ? ":" + vars.name : "");
  assert.equal(
    usedByText([{ kind: "rule", id: "1", name: "Brute" }, { kind: "rule", id: "2", name: "DDL" }, { kind: "health" }], tr),
    "channels.usedBy.rule:Brute, channels.usedBy.rule:DDL, channels.usedBy.health"
  );
  assert.equal(usedByText([], tr), "");
  assert.equal(usedByText(undefined, tr), "");
  assert.equal(usedByText([{ kind: "rule", id: "9" }], tr), "channels.usedBy.rule:9");
});

test("deliveries query includes only set filters and the page window", () => {
  assert.equal(deliveriesQuery({ status: "", channelId: "", source: "", page: 0, pageSize: 25 }), "?limit=25&offset=0");
  assert.equal(
    deliveriesQuery({ status: "failed", channelId: "c 1", source: "health", page: 2, pageSize: 25 }),
    "?status=failed&channel_id=c+1&source=health&limit=25&offset=50"
  );
  assert.equal(deliveriesQuery({ page: -1, pageSize: 9999 }), "?limit=500&offset=0");
});

test("last delivery per channel keeps the newest (first) row", () => {
  const map = lastDeliveryByChannel([
    { channel_id: "a", status: "failed" },
    { channel_id: "a", status: "sent" },
    { channel_id: null, status: "sent" },
    { channel_id: "b", status: "sent" },
  ]);
  assert.equal(map.a.status, "failed");
  assert.equal(map.b.status, "sent");
  assert.equal(Object.keys(map).length, 2);
  assert.deepEqual(lastDeliveryByChannel(null), {});
});
