import { AGENT_ONLINE_WINDOW_MS } from "./constants.js";
import { getLocale, localeTag } from "./i18n.svelte.js";

function pad2(value) {
  return String(value).padStart(2, "0");
}

function intlLocale() {
  return localeTag();
}

function utcDay(d) {
  return new Intl.DateTimeFormat(intlLocale(), {
    timeZone: "UTC",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).format(d);
}

export function fmtNumber(value) {
  if (typeof value !== "number" || Number.isNaN(value)) return "0";
  return value.toLocaleString("en-US");
}

export function fmtBytes(value) {
  const bytes = typeof value === "number" && Number.isFinite(value) ? Math.max(0, value) : 0;
  if (bytes < 1024) return bytes.toLocaleString(intlLocale()) + " B";
  const units = ["KB", "MB", "GB", "TB"];
  let amount = bytes;
  let unit = -1;
  do {
    amount /= 1024;
    unit++;
  } while (amount >= 1024 && unit < units.length - 1);
  const digits = amount >= 100 ? 0 : amount >= 10 ? 1 : 2;
  const number = amount.toLocaleString(intlLocale(), {
    minimumFractionDigits: 0,
    maximumFractionDigits: digits,
  });
  return number + " " + units[unit];
}

// The instant moved by the offset written in the value, so that UTC getters and
// formatters read the clock of the zone that produced it, not the browser's.
function wallClock(value) {
  const d = new Date(value);
  const offset = /([+-])(\d{2}):(\d{2})$/.exec(String(value));
  if (!offset) return d;
  const minutes = Number(offset[2]) * 60 + Number(offset[3]);
  return new Date(d.getTime() + (offset[1] === "-" ? -minutes : minutes) * 60000);
}

function offsetName(value) {
  const offset = /[+-]\d{2}:\d{2}$/.exec(String(value));
  return offset ? "UTC" + offset[0] : "UTC";
}

export function bucketTickLabel(value, bucketSeconds, bucketCount = 1) {
  const d = wallClock(value);
  if (Number.isNaN(d.getTime())) return "";
  if (bucketSeconds >= 86400) {
    return new Intl.DateTimeFormat(intlLocale(), {
      timeZone: "UTC",
      day: "numeric",
      month: "short",
    }).format(d);
  }
  if (bucketCount * bucketSeconds > 2 * 86400) {
    const day = new Intl.DateTimeFormat(intlLocale(), {
      timeZone: "UTC",
      month: "2-digit",
      day: "2-digit",
    }).format(d);
    return day + " " + pad2(d.getUTCHours()) + "h";
  }
  return pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes());
}

// `endValue` is the bucket's own end when the server sends one.
export function bucketFullLabel(value, bucketSeconds, endValue) {
  const d = wallClock(value);
  if (Number.isNaN(d.getTime())) return String(value);
  const day = utcDay(d);
  if (bucketSeconds >= 86400) {
    if (bucketSeconds > 86400) {
      const end = new Date(d.getTime() + bucketSeconds * 1000 - 1000);
      const endDay = utcDay(end);
      if (endDay !== day) return day + " – " + endDay;
    }
    return day;
  }
  const end = endValue ? wallClock(endValue) : new Date(d.getTime() + bucketSeconds * 1000);
  const hm = (x) => pad2(x.getUTCHours()) + ":" + pad2(x.getUTCMinutes());
  return day + " " + hm(d) + "–" + hm(end) + " " + offsetName(value);
}

// Date and time of an instant in an IANA zone; the zone name is shown apart.
export function fmtZoned(value, zone) {
  if (!value) return "—";
  try {
    return new Intl.DateTimeFormat(intlLocale(), {
      timeZone: zone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    }).format(new Date(value));
  } catch {
    return String(value);
  }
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
    new Intl.DateTimeFormat(intlLocale(), {
      timeZone: "UTC",
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    }).format(d) + " UTC"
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
  const spanish = getLocale() === "es";
  if (diff < 5000) return spanish ? "ahora mismo" : "just now";
  if (diff < 60000) {
    const s = Math.floor(diff / 1000);
    return spanish ? "hace " + s + " s" : s + "s ago";
  }
  if (diff < 3600000) {
    const m = Math.floor(diff / 60000);
    return spanish ? "hace " + m + " min" : m + "m ago";
  }
  if (diff < 86400000) {
    const h = Math.floor(diff / 3600000);
    return spanish ? "hace " + h + " h" : h + "h ago";
  }
  const days = Math.floor(diff / 86400000);
  if (days < 30) {
    if (spanish) return days === 1 ? "ayer" : "hace " + days + " d";
    return days + "d ago";
  }
  return new Intl.DateTimeFormat(intlLocale(), {
    month: "short",
    day: "numeric",
    year: "numeric",
  }).format(new Date(t));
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

// The report views read and show times in the report zone. A zone the browser
// does not know falls back to UTC; the server rejects it.
export function knownZone(zone) {
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: zone });
    return zone;
  } catch {
    return "UTC";
  }
}

// Clock of a zone at an instant, written as if it were UTC (to the second).
function zoneClock(ms, zone) {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: knownZone(zone),
    year: "numeric",
    month: "numeric",
    day: "numeric",
    hour: "numeric",
    minute: "numeric",
    second: "numeric",
    hourCycle: "h23",
  }).formatToParts(ms);
  const part = (type) => Number(parts.find((item) => item.type === type).value);
  return Date.UTC(part("year"), part("month") - 1, part("day"), part("hour"), part("minute"), part("second"));
}

// datetime-local value of an instant in a zone.
export function isoToZoneInput(value, zone) {
  const ms = Date.parse(value || "");
  if (Number.isNaN(ms)) return "";
  return new Date(zoneClock(ms, zone)).toISOString().slice(0, 16);
}

// Instant of a datetime-local value typed in a zone. A time repeated by a DST
// change means the first of the two; a skipped one moves forward by the gap.
export function zoneInputToISO(value, zone) {
  const wall = Date.parse((value || "") + "Z");
  if (Number.isNaN(wall)) return "";
  const day = 24 * 60 * 60 * 1000;
  // Offsets on both sides of any change near that time.
  const [before, after] = [wall - day, wall + day].map((ms) => zoneClock(ms, zone) - ms);
  const matches = [wall - before, wall - after].filter((ms) => zoneClock(ms, zone) === wall);
  const instant = matches.length ? Math.min(...matches) : wall - before;
  return new Date(instant).toISOString().replace(/\.\d+Z$/, "Z");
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
