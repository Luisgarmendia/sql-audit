// Helpers for the captured SQL statement shown in the event detail.
// The API truncates the text to a byte budget and appends this exact marker.

export const STATEMENT_TRUNCATION_MARKER = " [truncated]";

// statementInfo returns null when there is nothing to show, otherwise the text
// unchanged plus whether the API cut it. The marker stays in text so the view
// never hides part of what the server sent.
export function statementInfo(value) {
  if (typeof value !== "string" || value === "") return null;
  return { text: value, truncated: value.endsWith(STATEMENT_TRUNCATION_MARKER) };
}

// normalizeSqlText flattens whitespace for duplicate comparison only; the
// displayed text is never rewritten.
export function normalizeSqlText(text) {
  return typeof text === "string" ? text.replace(/\s+/g, " ").trim() : "";
}

// sameSqlText reports whether two SQL strings show the same text once
// whitespace differences are ignored.
export function sameSqlText(a, b) {
  const left = normalizeSqlText(a);
  return left !== "" && left === normalizeSqlText(b);
}

// partTextVisible reports whether a part's stored text may be rendered as its
// own block. The primary SQL is already shown, so a part body is hidden when it
// was reconstructed into the joined SQL or already appears in the primary text.
export function partTextVisible(partText, fullSql) {
  if (typeof partText !== "string" || partText === "") return false;
  if (!fullSql || typeof fullSql.text !== "string" || fullSql.text === "") return true;
  if (fullSql.fromJoined) return false;
  const part = normalizeSqlText(partText);
  if (part === "") return false;
  return !normalizeSqlText(fullSql.text).includes(part);
}

// fullSqlInfo is the primary SQL block of an event detail: joined_statement
// when the API reconstructed it (even if parts are missing, with the warning
// kept), otherwise the stored statement. Truncation is flagged from the marker
// the API appends to the text shown.
export function fullSqlInfo(event) {
  if (!event || typeof event !== "object") return null;
  const joined = typeof event.joined_statement === "string" ? event.joined_statement : "";
  const stored = typeof event.statement === "string" ? event.statement : "";
  const text = joined !== "" ? joined : stored;
  if (text === "") return null;
  return {
    text,
    fromJoined: joined !== "",
    truncated: text.endsWith(STATEMENT_TRUNCATION_MARKER),
    incomplete: event.statement_incomplete === true,
  };
}

function utf8Slice(text, offset, length) {
  if (typeof text !== "string" || text === "") return "";
  if (!Number.isFinite(offset) || !Number.isFinite(length) || offset < 0 || length <= 0) return "";
  try {
    const bytes = new TextEncoder().encode(text);
    const start = Math.floor(offset);
    if (start >= bytes.length) return "";
    const end = Math.min(bytes.length, start + Math.floor(length));
    return new TextDecoder().decode(bytes.slice(start, end));
  } catch {
    return "";
  }
}

// partsInfo numbers the API parts (Parte 1/N) with their UTF-8 byte spans in
// joined_statement. A part without stored text is decoded from its span.
export function partsInfo(event) {
  const rawParts = Array.isArray(event?.parts) ? event.parts : [];
  if (rawParts.length === 0) return null;
  const joined = typeof event?.joined_statement === "string" ? event.joined_statement : "";
  const total = rawParts.length;
  return {
    count: total,
    joined,
    items: rawParts.map((part, index) => {
      const offsetRaw = part?.offset === null || part?.offset === undefined ? NaN : Number(part.offset);
      const lengthRaw = part?.length === null || part?.length === undefined ? NaN : Number(part.length);
      const offset = Number.isFinite(offsetRaw) && offsetRaw >= 0 ? Math.floor(offsetRaw) : null;
      const length = Number.isFinite(lengthRaw) && lengthRaw >= 0 ? Math.floor(lengthRaw) : null;
      const end = offset !== null && length !== null ? offset + length : null;
      let text = typeof part?.statement === "string" ? part.statement : "";
      if (text === "" && joined !== "" && offset !== null && length !== null && length > 0) {
        text = utf8Slice(joined, offset, length);
      }
      return {
        number: index + 1,
        total,
        id: typeof part?.id === "string" ? part.id : "",
        sequenceNo: part?.sequence_no ?? null,
        isThis: part?.is_this === true,
        offset,
        length,
        end,
        text,
        empty: text === "",
      };
    }),
  };
}
