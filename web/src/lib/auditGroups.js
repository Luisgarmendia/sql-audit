// Pure helpers for the grouped audit list: request mode, child counts, link
// warnings, child lookup and the detail group view.

import { buildEventsPath } from "./eventsQuery.js";

const GROUPED_PARAM = "grouped";

// withGroupedMode adds the explicit grouped mode to an events URL. The API
// keeps grouped=0/flat when absent, so both modes are sent explicitly. The
// path is split manually so relative paths and hashes are preserved without
// introducing a base URL literal.
export function withGroupedMode(path, grouped = true) {
  const value = grouped === false ? "0" : "1";
  const input = typeof path === "string" ? path : "";
  const hashAt = input.indexOf("#");
  const hash = hashAt >= 0 ? input.slice(hashAt) : "";
  const withoutHash = hashAt >= 0 ? input.slice(0, hashAt) : input;
  const queryAt = withoutHash.indexOf("?");
  const base = queryAt >= 0 ? withoutHash.slice(0, queryAt) : withoutHash;
  const query = queryAt >= 0 ? withoutHash.slice(queryAt + 1) : "";
  const params = new URLSearchParams(query);
  params.set(GROUPED_PARAM, value);
  return base + "?" + params.toString() + hash;
}

// buildAuditEventsPath builds the audit log URL with the same filters, range
// and paging as the flat list, plus grouped=1 (default) or grouped=0.
export function buildAuditEventsPath(
  basePath,
  filters,
  { from = "", to = "", limit, offset } = {},
  grouped = true
) {
  return withGroupedMode(buildEventsPath(basePath, filters, { from, to, limit, offset }), grouped);
}

// parseScanCapped reads the additive top-level grouped-scan flag. Older
// servers omit it; any value other than true means the result is exact.
export function parseScanCapped(data) {
  return data?.scan_capped === true;
}

export function childrenOf(item) {
  return Array.isArray(item?.children) ? item.children : [];
}

export function childCount(item) {
  const total = item?.children_total === null || item?.children_total === undefined ? NaN : Number(item.children_total);
  const count = item?.group_count === null || item?.group_count === undefined ? NaN : Number(item.group_count);
  const declared = Math.max(Number.isFinite(total) ? total : 0, Number.isFinite(count) ? count : 0);
  if (declared > 0) return Math.floor(declared);
  return childrenOf(item).length;
}

export function hasGroupChildren(item) {
  return childCount(item) > 0 || childrenOf(item).length > 0;
}

// groupLinkWarning surfaces only links that indicate doubt or a missing batch
// group. Ordinary standalone events also carry link "missing" (no batch); they
// stay unchanged and get no warning.
export function groupLinkWarning(item) {
  if (!item || typeof item !== "object") return "";
  if (item.group_link === "ambiguous") return "ambiguous";
  if (item.group_link !== "missing") return "";
  if (item.group_role === "parent" || item.group_role === "child") return "missing";
  if (childCount(item) > 0) return "missing";
  return "";
}

export function findEventWithParent(items, id) {
  const list = Array.isArray(items) ? items : [];
  if (!id) return null;
  for (let topIndex = 0; topIndex < list.length; topIndex++) {
    const item = list[topIndex];
    if (item?.id === id) return { event: item, parent: null, top: item, topIndex };
    for (const child of childrenOf(item)) {
      if (child?.id === id) return { event: child, parent: item, top: item, topIndex };
    }
  }
  return null;
}

export function findEventById(items, id) {
  return findEventWithParent(items, id)?.event ?? null;
}

export function statementPreview(text, max = 120) {
  if (typeof text !== "string") return "";
  const flat = text.replace(/\s+/g, " ").trim();
  if (flat === "") return "";
  const limit = Number.isFinite(max) && max > 0 ? Math.floor(max) : 120;
  if (flat.length <= limit) return flat;
  return flat.slice(0, Math.max(1, limit - 1)).trimEnd() + "…";
}

function groupStatement(group) {
  const joined = typeof group?.joined_statement === "string" ? group.joined_statement : "";
  if (joined !== "") return joined;
  return typeof group?.statement === "string" ? group.statement : "";
}

// groupDetailInfo explains the detail group object. Standalone events without
// children and without a link warning are left alone (no duplicate group box).
export function groupDetailInfo(event) {
  const group = event?.group;
  if (!group || typeof group !== "object" || Array.isArray(group)) return null;
  const children = childrenOf(group);
  const total = Math.max(childCount(group), children.length);
  const linkWarning = groupLinkWarning(group);
  const role = typeof group.group_role === "string" ? group.group_role : "";
  if (role === "standalone" && total === 0 && !linkWarning) return null;
  return {
    role,
    groupId: typeof group.group_id === "string" ? group.group_id : "",
    parentId: typeof group.group_parent_id === "string" ? group.group_parent_id : "",
    link: typeof group.group_link === "string" ? group.group_link : "",
    linkWarning,
    total,
    truncated: group.children_truncated === true || children.length < total,
    statement: groupStatement(group),
    incomplete: group.statement_incomplete === true,
    missingParts: Array.isArray(group.missing_parts) ? group.missing_parts : [],
    missingEnd: group.missing_end === true,
    children: children.map((child, index) => ({
      number: index + 1,
      event: child,
      preview: statementPreview(child?.statement || "", 160),
      split: child?.split_part === true,
    })),
  };
}
