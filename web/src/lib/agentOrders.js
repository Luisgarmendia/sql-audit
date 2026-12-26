// Remote agent actions (GET/POST /api/agents/{id}/orders): pure decisions, so the
// component and the tests share them. `fetchJSON` is apiJSON.
export const ORDER_ACTIONS = ["restart", "read_inventory"];

const BLOCK_CODES = [
  "agent_revoked",
  "agent_offline",
  "agent_unsupported",
  "restart_not_supported",
  "inventory_not_supported",
  "order_pending",
  "restart_too_soon",
];

const path = (agentId) => "/api/agents/" + encodeURIComponent(agentId) + "/orders";

// null means the server has no remote actions (older server, 404).
export async function loadAgentOrders(fetchJSON, agentId) {
  try {
    return await fetchJSON(path(agentId));
  } catch (err) {
    if (err?.status === 404) return null;
    throw err;
  }
}

export function requestOrder(fetchJSON, agentId, action) {
  return fetchJSON(path(agentId), { method: "POST", body: { action } });
}

// restart_not_supported covers several reasons. Newer servers send the
// structured `restart_blocker`; older ones only tell them apart in the English
// message, which is parsed as a legacy fallback. Known ones are translated;
// another is shown as sent.
const RESTART_BLOCKERS = {
  not_a_service: "restart_not_supported",
  recovery_not_configured: "recovery_not_configured",
  recovery_unverified: "recovery_unverified",
};
const RESTART_REASONS = [
  ["does not run as a service", "restart_not_supported"],
  ["recovery settings missing", "recovery_not_configured"],
  ["could not verify", "recovery_unverified"],
];

export function blockReason(code, message = "", restartBlocker = "") {
  const knownBlocker = Object.hasOwn(RESTART_BLOCKERS, restartBlocker) ? RESTART_BLOCKERS[restartBlocker] : "";
  if (knownBlocker) return { reasonKey: "orders.block." + knownBlocker, reasonText: "" };
  if (code === "restart_not_supported" && message) {
    const known = RESTART_REASONS.find(([words]) => message.includes(words));
    return known ? { reasonKey: "orders.block." + known[1], reasonText: "" } : { reasonKey: "", reasonText: message };
  }
  return BLOCK_CODES.includes(code)
    ? { reasonKey: "orders.block." + code, reasonText: "" }
    : { reasonKey: "", reasonText: message || code || "" };
}

const isPending = (order) => order.state === "requested" || order.state === "received";

const UPDATE_BLOCKERS = ["not_a_service", "recovery_not_configured", "recovery_unverified"];

// The words for `update_blocked` of an agent: why its update waits.
export function updateBlockedKey(reason) {
  return "orders.update." + (UPDATE_BLOCKERS.includes(reason) ? reason : "unknown");
}

// What a user sees of the answer: viewers get the history only.
export function actionsView(data, viewer) {
  if (!data) return null;
  const buttons = viewer
    ? []
    : ORDER_ACTIONS.map((action) => {
        const state = data.actions?.[action] ?? {};
        const available = state.available === true;
        const reason = available
          ? { reasonKey: "", reasonText: "" }
          : blockReason(state.code, state.message, state.restart_blocker);
        return { action, available, ...reason };
      });
  const blocked = buttons.some((button) => !button.available);
  return {
    buttons,
    commands: blocked ? data.manual_commands ?? [] : [],
    history: data.orders ?? [],
    replacesRead: (data.orders ?? []).some((order) => order.action === "read_inventory" && isPending(order)),
  };
}

// The words for an order. Only the server's state says it is done.
export function orderText(order) {
  if (order.state === "done") {
    const at = order.action === "restart" ? order.agent_started_at : order.completed_at;
    return { key: "orders.state.done." + order.action, at: at || "", tone: "ok" };
  }
  if (order.state === "expired") {
    return { key: "orders.state." + (order.received_at ? "expiredReceived" : "expired"), at: "", tone: "expired" };
  }
  if (order.state === "not_possible") return { key: "orders.state.not_possible", at: "", tone: "expired" };
  if (order.state === "cancelled") return { key: "orders.state.cancelled", at: "", tone: "neutral" };
  if (isPending(order)) return { key: "orders.state." + order.state, at: "", tone: "pending" };
  return { key: "orders.state.unknown", at: "", tone: "neutral", state: order.state };
}

// Milliseconds until the answer is worth reading again; 0 = not on its own.
export function pollDelay(data) {
  if (!data) return 0;
  if ((data.orders ?? []).some(isPending)) return 5000;
  return data.actions?.restart?.code === "restart_too_soon" ? 15000 : 0;
}
