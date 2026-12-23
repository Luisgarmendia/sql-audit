import { AGENT_ONLINE_WINDOW_MS } from "./constants.js";
import { getLocale, localeTag } from "./i18n.svelte.js";
import { platformZone } from "./platformZone.svelte.js";

const DAY_MS = 24 * 60 * 60 * 1000;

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

function hourMinute(d) {
  return pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes());
}

// `zone` is for buckets sent as UTC instants (dashboard). Without it a bucket is
// read with the offset written in it (reports).
export function bucketTickLabel(value, bucketSeconds, bucketCount = 1, zone = "") {
  let d = wallClock(value);
  if (Number.isNaN(d.getTime())) return "";
  // A UTC day is named after the local day that holds most of it.
  if (zone) d = new Date(zoneClock(d.getTime() + (bucketSeconds >= 86400 ? DAY_MS / 2 : 0), zone));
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
  return hourMinute(d);
}

// Whether an instant is the first of its day in a zone (not always 00:00).
function startsDay(ms, zone) {
  const day = (at) => Math.floor(zoneClock(at, zone) / DAY_MS);
  return day(ms) !== day(ms - 1000);
}

// `endValue` is the bucket's own end when the server sends one.
export function bucketFullLabel(value, bucketSeconds, endValue, zone = "") {
  let d = wallClock(value);
  if (Number.isNaN(d.getTime())) return String(value);
  let zonedEnd = null;
  if (zone) {
    const start = d.getTime();
    const end = endValue ? Date.parse(endValue) : start + bucketSeconds * 1000;
    d = new Date(zoneClock(start, zone));
    zonedEnd = new Date(zoneClock(end, zone));
    if (bucketSeconds >= 86400) {
      const first = utcDay(d);
      // Local bounds of a UTC bucket of days, which does not cover local days.
      if (!startsDay(start, zone) || !startsDay(end, zone)) {
        return first + " " + hourMinute(d) + " – " + utcDay(zonedEnd) + " " + hourMinute(zonedEnd);
      }
      const last = utcDay(new Date(zoneClock(end - 1000, zone)));
      return last === first ? first : first + " – " + last;
    }
  }
  const day = utcDay(d);
  if (bucketSeconds >= 86400) {
    if (bucketSeconds > 86400) {
      const end = new Date(d.getTime() + bucketSeconds * 1000 - 1000);
      const endDay = utcDay(end);
      if (endDay !== day) return day + " – " + endDay;
    }
    return day;
  }
  const end = zonedEnd || (endValue ? wallClock(endValue) : new Date(d.getTime() + bucketSeconds * 1000));
  const span = day + " " + hourMinute(d) + "–" + hourMinute(end);
  return zone ? span : span + " " + offsetName(value);
}

// Audit window of one dashboard bucket.
export function bucketBounds(bucket, bucketSeconds) {
  const start = new Date(bucket.t).getTime();
  // Older servers send no end; their buckets are all of the same width.
  const end = bucket.end ? Date.parse(bucket.end) : start + (bucketSeconds || 0) * 1000;
  const iso = (ms) => new Date(ms).toISOString().replace(/\.\d+Z$/, "Z");
  return { from: iso(start), to: iso(end) };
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

// The zone times are shown in. UTC while the setting could not be read; "" when
// the server has none, and then every function below answers as the console did
// before it.
export function displayZone() {
  if (platformZone.zone) return knownZone(platformZone.zone);
  return platformZone.status === "unknown" ? "UTC" : "";
}

// A date and time in a row or a fact. The zone is named once per view, not here.
export function fmtDateTime(value, legacy = fmtUtc) {
  const zone = displayZone();
  return zone ? fmtZoned(value, zone) : legacy(value);
}

// Tooltip of an instant: the zoned date and time with the zone.
export function fmtExact(value) {
  const zone = displayZone();
  if (!zone || !value || Number.isNaN(Date.parse(value))) return fmtIso(value);
  return fmtZoned(value, zone) + " (" + zone + ")";
}

// The exact UTC value.
export function fmtIso(value) {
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

// Time of day of an instant.
export function fmtClock(value) {
  if (!value) return "—";
  const zone = displayZone();
  if (zone) {
    const ms = new Date(value).getTime();
    return Number.isNaN(ms) ? String(value) : new Date(zoneClock(ms, zone)).toISOString().slice(11, 19);
  }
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
    timeZone: displayZone() || undefined,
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

// datetime-local value of an instant, and the instant of a typed one, in the
// platform zone (the browser's when there is no setting).
export function isoToInput(value) {
  const zone = displayZone();
  return zone ? isoToZoneInput(value, zone) : isoToLocalInput(value);
}

export function inputToISO(value) {
  const zone = displayZone();
  return zone ? zoneInputToISO(value, zone) : localInputToISO(value);
}

function isoToLocalInput(value) {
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

function localInputToISO(value) {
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
  // Offsets on both sides of any change near that time.
  const [before, after] = [wall - DAY_MS, wall + DAY_MS].map((ms) => zoneClock(ms, zone) - ms);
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
