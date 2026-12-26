import test from "node:test";
import assert from "node:assert/strict";

const { actionsView, loadAgentOrders, orderText, pollDelay, requestOrder } = await import(
  new URL("../src/lib/agentOrders.js", import.meta.url)
);

const fail = (status) => Object.assign(new Error("x"), { status });
const commands = [{ os: "windows", command: "Restart-Service -Name 'SqlAuditAgent$a'" }];
const order = (extra) => ({
  id: "1", action: "restart", state: "requested", requested_by: "ana", requested_at: "2026-05-01T10:00:00Z",
  received_at: null, completed_at: null, agent_started_at: null, ...extra,
});
const data = (restart = "", read = "", orders = []) => ({
  actions: {
    restart: { available: !restart, code: restart, message: restart && "server says " + restart },
    read_inventory: { available: !read, code: read, message: read && "server says " + read },
  },
  manual_commands: commands,
  orders,
});

test("orders are read and requested through the agent's path", async () => {
  const calls = [];
  const fetchJSON = async (path, init) => (calls.push([path, init]), data());
  await loadAgentOrders(fetchJSON, "a/1");
  await requestOrder(fetchJSON, "a/1", "read_inventory");
  assert.deepEqual(calls, [
    ["/api/agents/a%2F1/orders", undefined],
    ["/api/agents/a%2F1/orders", { method: "POST", body: { action: "read_inventory" } }],
  ]);
});

test("an older server hides everything; other failures are reported", async () => {
  assert.equal(await loadAgentOrders(async () => { throw fail(404); }, "a"), null);
  await assert.rejects(loadAgentOrders(async () => { throw fail(500); }, "a"));
  assert.equal(actionsView(null, false), null);
});

test("available actions show buttons and no manual command", () => {
  const view = actionsView(data(), false);
  assert.deepEqual(view.buttons.map((b) => [b.action, b.available, b.reasonKey]), [
    ["restart", true, ""], ["read_inventory", true, ""],
  ]);
  assert.deepEqual(view.commands, []);
});

test("a blocked action says why and offers the manual command", () => {
  for (const code of ["agent_offline", "agent_unsupported", "order_pending", "restart_too_soon", "agent_revoked", "inventory_not_supported"]) {
    const view = actionsView(data(code), false);
    assert.equal(view.buttons[0].available, false);
    assert.equal(view.buttons[0].reasonKey, "orders.block." + code);
    assert.deepEqual(view.commands, commands);
  }
  const unknown = actionsView(data("new_code"), false).buttons[0];
  assert.deepEqual([unknown.reasonKey, unknown.reasonText], ["", "server says new_code"]);
});

test("viewers get the history, no buttons and no commands", () => {
  const view = actionsView(data("agent_offline", "agent_offline", [order()]), true);
  assert.deepEqual([view.buttons, view.commands, view.history.length], [[], [], 1]);
});

test("progress follows the server's state only", () => {
  const at = "2026-05-01T10:01:00Z";
  assert.deepEqual(orderText(order()), { key: "orders.state.requested", at: "", tone: "pending" });
  // A start time without the server saying done is not a finished order.
  assert.deepEqual(orderText(order({ state: "received", agent_started_at: at })), { key: "orders.state.received", at: "", tone: "pending" });
  assert.deepEqual(orderText(order({ state: "done", agent_started_at: at, completed_at: "2026-05-01T10:02:00Z" })), { key: "orders.state.done.restart", at, tone: "ok" });
  assert.deepEqual(orderText(order({ state: "done", action: "read_inventory", completed_at: at, agent_started_at: "2026-01-01T00:00:00Z" })), { key: "orders.state.done.read_inventory", at, tone: "ok" });
  assert.equal(orderText(order({ state: "expired" })).key, "orders.state.expired");
  assert.equal(orderText(order({ state: "expired", received_at: at })).key, "orders.state.expiredReceived");
});

test("the newer final states and an unknown one are told apart from progress", () => {
  const at = "2026-05-01T10:01:00Z";
  assert.deepEqual(orderText(order({ state: "not_possible", completed_at: at })), { key: "orders.state.not_possible", at: "", tone: "expired" });
  assert.deepEqual(orderText(order({ state: "cancelled", action: "read_inventory", completed_at: at })), { key: "orders.state.cancelled", at: "", tone: "neutral" });
  assert.deepEqual(orderText(order({ state: "paused" })), { key: "orders.state.unknown", at: "", tone: "neutral", state: "paused" });
  for (const state of ["not_possible", "cancelled", "paused"]) assert.equal(pollDelay(data("", "", [order({ state })])), 0, state);
});

test("a restart says when it replaces a pending database read", () => {
  const read = (state) => actionsView(data("", "order_pending", [order({ action: "read_inventory", state })]), false).replacesRead;
  assert.deepEqual(["requested", "received", "done", "cancelled"].map(read), [true, true, false, false]);
  assert.equal(actionsView(data("", "", [order()]), false).replacesRead, false);
});

test("restart_not_supported shows the server's reason, translated when known", () => {
  const reason = (message) => {
    const answer = data("restart_not_supported");
    answer.actions.restart.message = message;
    const button = actionsView(answer, false).buttons[0];
    assert.deepEqual(actionsView(answer, false).commands, commands);
    return [button.reasonKey, button.reasonText];
  };
  assert.deepEqual(reason("the agent does not run as a service: restart it on its server"), ["orders.block.restart_not_supported", ""]);
  assert.deepEqual(reason("the service manager would not start the agent again (recovery settings missing or incomplete): fix them or restart it on its server"), ["orders.block.recovery_not_configured", ""]);
  assert.deepEqual(reason("the agent could not verify that its service manager would start it again: restart it on its server"), ["orders.block.recovery_unverified", ""]);
  assert.deepEqual(reason("another reason"), ["", "another reason"]);
  assert.deepEqual(reason(""), ["orders.block.restart_not_supported", ""]);
});

test("the console keeps asking only while something can change", () => {
  assert.equal(pollDelay(data("", "", [order()])), 5000);
  assert.equal(pollDelay(data("", "", [order({ state: "received" })])), 5000);
  assert.equal(pollDelay(data("restart_too_soon", "", [order({ state: "done" })])), 15000);
  assert.equal(pollDelay(data("", "", [order({ state: "expired" })])), 0);
  assert.equal(pollDelay(null), 0);
});

test("a structured restart_blocker is used without reading the English message", () => {
  const structured = (restart_blocker, message = "") => {
    const answer = data("restart_not_supported");
    answer.actions.restart.restart_blocker = restart_blocker;
    answer.actions.restart.message = message;
    const button = actionsView(answer, false).buttons[0];
    assert.deepEqual(actionsView(answer, false).commands, commands);
    return [button.reasonKey, button.reasonText];
  };
  assert.deepEqual(structured("not_a_service"), ["orders.block.restart_not_supported", ""]);
  assert.deepEqual(structured("recovery_not_configured", "server words do not matter"), ["orders.block.recovery_not_configured", ""]);
  assert.deepEqual(structured("recovery_unverified"), ["orders.block.recovery_unverified", ""]);
  // A blocker this console does not know keeps the legacy fallback.
  assert.deepEqual(
    structured("future_blocker", "the service manager would not start the agent again (recovery settings missing or incomplete): fix them"),
    ["orders.block.recovery_not_configured", ""]
  );
});
