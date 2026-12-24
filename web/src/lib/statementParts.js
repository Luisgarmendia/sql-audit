// Pure helpers for split statements: one SQL statement that SQL Server wrote
// as several audit events, and for the incident counters built on top of them.

// partsSummary describes the parts of an event detail, or null when the
// statement was a single audit event. joined is the API's joined_statement
// (empty when it sent none).
export function partsSummary(event) {
  const parts = Array.isArray(event?.parts) ? event.parts : [];
  if (parts.length <= 1) return null;
  const joined = typeof event?.joined_statement === "string" ? event.joined_statement : "";
  return { count: parts.length, joined, canShowJoined: joined !== "" };
}

// missingPartsNotice is the warning of a statement whose text is not known to
// be whole, or null. parts lists the missing sequence numbers ("1–2, 4"); with
// none, only the end may be missing.
export function missingPartsNotice(event) {
  if (event?.statement_incomplete !== true) return null;
  const ranges = Array.isArray(event.missing_parts) ? event.missing_parts : [];
  const parts = ranges.map(({ from, to }) => (from === to ? String(from) : `${from}–${to}`)).join(", ");
  return { key: parts ? "event.partsMissing" : "event.partsMissingEnd", parts, end: event.missing_end === true };
}

// isSplitPart is the list-row marker predicate: the API sets split_part when
// more than one event shares this event's occurred_at and session_id.
export function isSplitPart(item) {
  return item?.split_part === true;
}

// incidentCounts reads the counts the API provides: the stored event_count and
// the distinct statements (incident detail, falling back to the breakdown).
export function incidentCounts(detail, breakdown) {
  const events = Number(detail?.event_count) || 0;
  const raw = detail?.distinct_statements ?? breakdown?.distinct_statements;
  const statements = Number(raw) || 0;
  return { events, statements };
}

// eventsSince counts loaded related events strictly after timestamp. It
// returns null when there is no usable timestamp.
export function eventsSince(items, timestamp) {
  const at = Date.parse(timestamp || "");
  if (Number.isNaN(at)) return null;
  const list = Array.isArray(items) ? items : [];
  return list.filter((item) => {
    const t = Date.parse(item?.occurred_at || "");
    return !Number.isNaN(t) && t > at;
  }).length;
}

// sinceActionCounts returns the counts after acknowledgement and resolution
// from the loaded related events. exact is true when the loaded pages must
// contain every event after the action: all related events are loaded, or the
// oldest loaded event is already at or before the action time (the list is
// newest first, so nothing after the action can be on a later page).
export function sinceActionCounts(detail, items, total) {
  const list = Array.isArray(items) ? items : [];
  const allLoaded = list.length >= (Number(total) || 0);
  const oldest = list.reduce((min, item) => {
    const t = Date.parse(item?.occurred_at || "");
    return Number.isNaN(t) ? min : Math.min(min, t);
  }, Infinity);
  const out = {};
  for (const [key, field] of [
    ["ack", "acknowledged_at"],
    ["resolved", "resolved_at"],
  ]) {
    const count = eventsSince(list, detail?.[field]);
    if (count === null) continue;
    const at = Date.parse(detail[field]);
    out[key] = { count, exact: allLoaded || oldest <= at };
  }
  return out;
}
