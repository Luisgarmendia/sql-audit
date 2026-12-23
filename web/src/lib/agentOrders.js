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

export function blockReasonKey(code) {
  return BLOCK_CODES.includes(code) ? "orders.block." + code : "";
}

// What a user sees of the answer: viewers get the history only.
export function actionsView(data, viewer) {
  if (!data) return null;
  const buttons = viewer
    ? []
    : ORDER_ACTIONS.map((action) => {
        const state = data.actions?.[action] ?? {};
        const reasonKey = state.available ? "" : blockReasonKey(state.code);
        return {
          action,
          available: state.available === true,
          reasonKey,
          reasonText: state.available || reasonKey ? "" : state.message || state.code || "",
        };
      });
  const blocked = buttons.some((button) => !button.available);
  return {
    buttons,
    commands: blocked ? data.manual_commands ?? [] : [],
    history: data.orders ?? [],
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
  return { key: "orders.state." + order.state, at: "", tone: "pending" };
}

// Milliseconds until the answer is worth reading again; 0 = not on its own.
export function pollDelay(data) {
  if (!data) return 0;
  if ((data.orders ?? []).some((o) => o.state === "requested" || o.state === "received")) return 5000;
  return data.actions?.restart?.code === "restart_too_soon" ? 15000 : 0;
}
