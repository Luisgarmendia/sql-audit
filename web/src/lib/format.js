import { AGENT_ONLINE_WINDOW_MS } from "./constants.js";

function pad2(value) {
  return String(value).padStart(2, "0");
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function fmtNumber(value) {
  if (typeof value !== "number" || Number.isNaN(value)) return "0";
  return value.toLocaleString("en-US");
}

export function bucketTickLabel(value, bucketSeconds, bucketCount = 1) {
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return "";
  if (bucketSeconds >= 86400) return d.getUTCDate() + " " + MONTHS[d.getUTCMonth()];
  if (bucketCount * bucketSeconds > 2 * 86400) {
    return pad2(d.getUTCMonth() + 1) + "-" + pad2(d.getUTCDate()) + " " + pad2(d.getUTCHours()) + "h";
  }
  return pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes());
}

export function bucketFullLabel(value, bucketSeconds) {
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return String(value);
  const day = d.getUTCFullYear() + "-" + pad2(d.getUTCMonth() + 1) + "-" + pad2(d.getUTCDate());
  if (bucketSeconds >= 86400) {
    if (bucketSeconds > 86400) {
      const end = new Date(d.getTime() + bucketSeconds * 1000 - 1000);
      const endDay =
        end.getUTCFullYear() + "-" + pad2(end.getUTCMonth() + 1) + "-" + pad2(end.getUTCDate());
      if (endDay !== day) return day + " – " + endDay;
    }
    return day;
  }
  const end = new Date(d.getTime() + bucketSeconds * 1000);
  const hm = (x) => pad2(x.getUTCHours()) + ":" + pad2(x.getUTCMinutes());
  return day + " " + hm(d) + "–" + hm(end) + " UTC";
}

export function fmtExact(value) {
  if (!value) return "—";
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return String(value);
  return d.toISOString();
}

export function fmtUtc(value) {
  if (!value) return "—";
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return String(value);
  return (
    d.getUTCFullYear() +
    "-" +
    pad2(d.getUTCMonth() + 1) +
    "-" +
    pad2(d.getUTCDate()) +
    " " +
    pad2(d.getUTCHours()) +
    ":" +
    pad2(d.getUTCMinutes()) +
    ":" +
    pad2(d.getUTCSeconds()) +
    " UTC"
  );
}

export function timeOf(value) {
  if (!value) return "—";
  if (typeof value === "string") {
    const t = value.indexOf("T");
    if (t !== -1 && value.length >= t + 9) return value.slice(t + 1, t + 9);
  }
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return String(value);
  return pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes()) + ":" + pad2(d.getUTCSeconds());
}

export function fmtRelative(value, now = Date.now()) {
  if (!value) return "—";
  const t = new Date(value).getTime();
  if (Number.isNaN(t)) return String(value);
  const diff = Math.max(0, now - t);
  if (diff < 5000) return "just now";
  if (diff < 60000) return Math.floor(diff / 1000) + "s ago";
  if (diff < 3600000) return Math.floor(diff / 60000) + "m ago";
  if (diff < 86400000) return Math.floor(diff / 3600000) + "h ago";
  if (diff < 30 * 86400000) return Math.floor(diff / 86400000) + "d ago";
  const d = new Date(t);
  return d.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
}

export function rangeFrom(range, now = Date.now()) {
  const durations = {
    "15m": 15 * 60 * 1000,
    "1h": 60 * 60 * 1000,
    "24h": 24 * 60 * 60 * 1000,
    "7d": 7 * 24 * 60 * 60 * 1000,
    "30d": 30 * 24 * 60 * 60 * 1000,
  };
  const ms = durations[range];
  if (!ms) return "";
  return new Date(now - ms).toISOString().replace(/\.\d+Z$/, "Z");
}

export function rangeBounds(filters, now = Date.now()) {
  if (!filters) return { from: "", to: "" };
  if (filters.range === "custom") {
    return { from: filters.from || "", to: filters.to || "" };
  }
  if (filters.range && filters.range !== "all") {
    return { from: rangeFrom(filters.range, now), to: "" };
  }
  return { from: "", to: "" };
}

export function isoToLocalInput(value) {
  if (!value) return "";
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return "";
  return (
    d.getFullYear() +
    "-" +
    pad2(d.getMonth() + 1) +
    "-" +
    pad2(d.getDate()) +
    "T" +
    pad2(d.getHours()) +
    ":" +
    pad2(d.getMinutes())
  );
}

export function localInputToISO(value) {
  if (!value) return "";
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return "";
  return d.toISOString().replace(/\.\d+Z$/, "Z");
}

export function isOnline(lastSeenAt, now = Date.now()) {
  if (!lastSeenAt) return false;
  const t = new Date(lastSeenAt).getTime();
  if (Number.isNaN(t)) return false;
  return now - t <= AGENT_ONLINE_WINDOW_MS;
}

export function prettyJSON(raw) {
  if (raw == null || raw === "") return "";
  if (typeof raw !== "string") {
    try {
      return JSON.stringify(raw, null, 2);
    } catch {
      return String(raw);
    }
  }
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}
