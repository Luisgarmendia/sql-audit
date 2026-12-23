// Release notes as published by /api/update. No DOM here: the panel builds text
// elements from these parts, so note content never becomes markup.

const MARK = /`([^`]+)`|\*\*(.+?)\*\*/g;

// Splits an item into plain, `code` and **bold** segments.
export function parseMarks(text) {
  const value = String(text);
  const parts = [];
  let end = 0;
  for (const match of value.matchAll(MARK)) {
    if (match.index > end) parts.push({ type: "text", text: value.slice(end, match.index) });
    parts.push(match[1] !== undefined ? { type: "code", text: match[1] } : { type: "strong", text: match[2] });
    end = match.index + match[0].length;
  }
  if (end < value.length) parts.push({ type: "text", text: value.slice(end) });
  return parts;
}

export const WARNING_TITLE = "Antes de actualizar";

// Pulls the warnings of every version out of its groups, so they can be shown
// first: skipping versions must not hide one.
export function splitWarnings(releases) {
  const warnings = [];
  const rest = releases.map((release) => {
    const groups = [];
    for (const group of release.groups) {
      if (group.title === WARNING_TITLE) warnings.push({ version: release.version, items: group.items });
      else groups.push(group);
    }
    return { ...release, groups };
  });
  return { warnings, releases: rest };
}
