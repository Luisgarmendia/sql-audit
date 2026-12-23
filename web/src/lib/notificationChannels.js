// Pure helpers for notification channels and the delivery history.

export const CHANNEL_TYPES = ["email", "webhook", "slack", "teams"];
export const DELIVERY_STATUSES = ["sent", "failed", "suppressed"];
export const DELIVERY_SOURCES = ["alarm", "health", "test"];

const EMAIL_RE = /^[^\s@,;]+@[^\s@,;]+\.[^\s@,;]+$/;
const MAX_NAME = 100;
const MAX_RECIPIENTS = 50;
const MAX_URL = 2048;

export function parseRecipients(value) {
  return String(value ?? "")
    .split(/[\s,;]+/)
    .map((item) => item.trim())
    .filter(Boolean);
}

function validHttpUrl(value) {
  if (!/^https?:\/\//i.test(value)) return false;
  try {
    return new URL(value).hostname !== "";
  } catch {
    return false;
  }
}

// Returns { field: i18nKey } for every invalid field; {} when valid. On edit,
// a blank URL keeps the stored one unless the type changed (`originalType`).
export function validateChannelForm(form, { urlSet = false, originalType = "" } = {}) {
  const errors = {};
  const name = String(form?.name ?? "").trim();
  if (!name) errors.name = "channels.err.nameRequired";
  else if ([...name].length > MAX_NAME) errors.name = "channels.err.nameLong";
  const type = form?.type;
  if (type === "email") {
    const list = parseRecipients(form.recipients);
    if (list.length === 0) errors.recipients = "channels.err.recipientsRequired";
    else if (list.length > MAX_RECIPIENTS) errors.recipients = "channels.err.recipientsTooMany";
    else if (list.some((email) => !EMAIL_RE.test(email))) errors.recipients = "channels.err.recipientsInvalid";
  } else if (CHANNEL_TYPES.includes(type)) {
    const url = String(form.url ?? "").trim();
    if (!url) {
      if (!(urlSet && originalType === type)) errors.url = "channels.err.urlRequired";
    } else if (url.length > MAX_URL) errors.url = "channels.err.urlLong";
    else if (!validHttpUrl(url)) errors.url = "channels.err.urlInvalid";
  }
  return errors;
}

export function channelBody(form) {
  const body = { name: String(form?.name ?? "").trim(), type: form?.type };
  if (body.type === "email") {
    body.recipients = parseRecipients(form.recipients);
  } else {
    const url = String(form?.url ?? "").trim();
    if (url) body.url = url;
  }
  return body;
}

// What the list shows in the destination column: recipients or the URL host.
export function channelSummary(channel) {
  if (!channel) return { kind: "none" };
  if (channel.type === "email") {
    const list = Array.isArray(channel.recipients) ? channel.recipients : [];
    return list.length > 0 ? { kind: "recipients", text: list.join(", ") } : { kind: "none" };
  }
  if (channel.url_set) return { kind: "url", host: channel.url_host || "" };
  return { kind: "none" };
}

// "en uso por…" text from the 409 `used_by` list; `tr` is the translator.
export function usedByText(usedBy, tr) {
  if (!Array.isArray(usedBy)) return "";
  return usedBy
    .map((item) => {
      if (item?.kind === "health") return tr("channels.usedBy.health");
      if (item?.kind === "rule") return tr("channels.usedBy.rule", { name: item.name || item.id || "" });
      return "";
    })
    .filter(Boolean)
    .join(", ");
}

export function deliveriesQuery({ status = "", channelId = "", source = "", page = 0, pageSize = 25 } = {}) {
  const params = new URLSearchParams();
  if (status) params.set("status", status);
  if (channelId) params.set("channel_id", channelId);
  if (source) params.set("source", source);
  const limit = Math.min(500, Math.max(1, Math.trunc(Number(pageSize)) || 25));
  const index = Math.max(0, Math.trunc(Number(page)) || 0);
  params.set("limit", String(limit));
  params.set("offset", String(index * limit));
  return "?" + params.toString();
}

// Items come newest first; the first row seen per channel is its last delivery.
export function lastDeliveryByChannel(items) {
  const map = {};
  for (const item of Array.isArray(items) ? items : []) {
    if (item?.channel_id && !(item.channel_id in map)) map[item.channel_id] = item;
  }
  return map;
}
